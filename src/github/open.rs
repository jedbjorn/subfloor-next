//! A run's pull request: the host pushes the candidate tree to an `sf/`
//! branch and opens a draft PR. The first round is one commit on the approved
//! base; a repair round is one more commit on top, on the same branch and PR,
//! never a force push. `draft` calls this when a round goes to review, and
//! "Open pull request" when an approved run has none yet. The agent that
//! wrote the change never sees a credential, and nothing here can reach the
//! default branch. Calling it again changes nothing that is already there.
use super::{
    boundary::{self, Checker, Finding},
    broker::{Read, Reply, Repository, Write},
    credential, push, watch,
};
use crate::{
    Api, App,
    attribution::{self, Credits},
    auth::Operator,
    changes::{About, What},
    conflict, missing,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::Path as FsPath,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub(crate) const NOT_CONNECTED: &str =
    "Connect this project to its GitHub repository under Settings → GitHub to open a pull request.";
pub(crate) const NOT_GITHUB: &str = "This repository isn't on GitHub. Use the bundle below.";
const UNREACHABLE: &str = "Couldn't reach the GitHub repository. Check Settings → GitHub and the server's GitHub sign-in.";
const NOT_OPENED: &str =
    "The branch is on GitHub, but GitHub didn't open the pull request. Try again shortly.";
const NOT_DESCRIBED: &str =
    "The branch is on GitHub, but the pull request's text wasn't updated. Try again shortly.";
const NOW_PUBLIC: &str = "This repository was private and is public now. Try again to check everything for private details.";
const NOT_BACK: &str =
    "Couldn't put this chat's files back. Check the server's disk space and try again shortly.";
const NOT_SAVED: &str = "Couldn't save the pull request here. Try again shortly.";

static OPENING: Semaphore = Semaphore::const_new(2);
static RUNS: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

/// The latest round of a reviewed run, as it would go to GitHub.
#[derive(sqlx::FromRow)]
pub(super) struct Work {
    pub run: Uuid,
    pub project: Uuid,
    pub owner: String,
    pub path: String,
    pub worktree: String,
    pub kind: String,
    pub base: String,
    pub tree: String,
    pub diff: String,
    /// The review round the tree belongs to, from 1.
    pub round: i32,
    /// REV approved exactly this tree and the run ended with it.
    pub approved: bool,
    /// The work goes on, and this round is with REV or was.
    pub in_review: bool,
    /// Approved work that waits for its merge before it ends.
    pub merging: bool,
    /// The project opens pull requests before review.
    pub early: bool,
    pub revision: Option<i64>,
    pub repository: Option<String>,
    pub title: Option<String>,
    pub prompt: String,
    pub answer: String,
}

pub(super) async fn load(app: &App, run: Uuid) -> sqlx::Result<Option<Work>> {
    sqlx::query_as(
        "SELECT r.id AS run,p.id AS project,c.owner_login AS owner,p.path,r.worktree,r.kind,
                r.delivery#>>'{rounds,-1,base}' AS base,r.delivery#>>'{rounds,-1,tree}' AS tree,
                r.diff,jsonb_array_length(r.delivery->'rounds') AS round,
                git_handoff(r,p.id,true) AS approved,
                r.status IN ('queued','running') AND NOT r.cancel_requested
                  AND r.delivery#>>'{rounds,-1,check}' IN ('passed','failed','unavailable') AS in_review,
                r.delivery->>'stage'='merging' AS merging,
                draft_prs_on(p.draft_prs) AND r.delivery->>'maintenance_base' IS NULL AS early,
                g.revision,g.repository,
                (SELECT w.work_ref->>'title' FROM work_references w
                  WHERE w.run_id=o.id AND w.conversation_id=c.id LIMIT 1) AS title,
                o.prompt,CASE WHEN o.id=r.id THEN r.answer
                  ELSE concat_ws(E'\\n\\n',o.answer,r.answer) END AS answer
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN projects p ON p.id=c.project_id
         JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
         LEFT JOIN github_projects g ON g.project_id=p.id AND g.repository<>''
         -- What the work was: a secret repair speaks for what it repairs.
         JOIN LATERAL (SELECT x.id,x.prompt,x.answer FROM runs x
             WHERE x.conversation_id=c.id AND (x.id=r.id OR (starts_with(r.prompt,$2)
                 AND x.kind=r.kind AND x.created_at<r.created_at AND NOT starts_with(x.prompt,$2)))
             ORDER BY starts_with(x.prompt,$2),x.created_at DESC LIMIT 1) o ON true
         WHERE r.id=$1 AND jsonb_array_length(r.delivery->'rounds')>0
           AND r.diff<>''",
    )
    .bind(run)
    .bind(boundary::RECEIPT)
    .fetch_optional(&app.db)
    .await
}

// The same approval the bundle exports, for the run's own operator.
async fn approved(app: &App, login: &str, run: Uuid) -> Api<Work> {
    load(app, run)
        .await?
        .filter(|w| w.approved && w.owner == login)
        .ok_or_else(missing)
}

async fn stored(app: &App, run: Uuid) -> Api<Option<Value>> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('repository',repository,'number',number,'branch',branch,
                'url','https://github.com/'||repository||'/pull/'||number,
                'head',head_sha,'base',base_sha,'tree',pushed_tree,'draft',draft,'state',state,
                'opened_at',created_at)
                ||CASE WHEN squashed THEN '{\"squashed\":true}'::jsonb ELSE '{}'::jsonb END
         FROM pull_requests WHERE run_id=$1",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?)
}

/// Why this run can't open a PR from here, in one line, or nothing.
async fn blocked(work: &Work) -> Option<&'static str> {
    if work.repository.is_some() {
        return None;
    }
    let origin = crate::runner::origin(FsPath::new(&work.path)).await;
    let on_github = origin
        .as_deref()
        .and_then(crate::api::repository::browser_url)
        .is_some_and(|url| url.starts_with("https://github.com/"));
    Some(if on_github { NOT_CONNECTED } else { NOT_GITHUB })
}

pub(crate) async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let work = approved(&app, &login, run).await?;
    let pull = stored(&app, run).await?;
    let blocked = if pull.is_some() {
        None
    } else {
        blocked(&work).await
    };
    let mut view = json!({
        "pull_request": pull,
        "repository": work.repository,
        "blocked": blocked,
        "watch": watch::view(&app.db, run, &login).await?,
    });
    // Named only when the secret check refused, so the usual answer keeps
    // its shape.
    let refused = boundary::view(&app.db, &login, run).await?;
    if view["pull_request"].is_null() && !refused.is_null() {
        view["refused"] = refused;
    }
    with_replaced(&app, &login, run, view).await
}

/// The answer, with the private details the host replaced, if any.
async fn with_replaced(app: &App, login: &str, run: Uuid, mut view: Value) -> Api {
    let replaced = boundary::shown(&app.db, login, run).await?;
    if !replaced.is_null() {
        view["replaced"] = replaced;
    }
    Ok(Json(view))
}

/// One publication of a run at a time, whoever asks.
pub(super) struct Claim(Uuid);
impl Claim {
    pub(super) fn take(run: Uuid) -> Option<Self> {
        RUNS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(run)
            .then(|| Self(run))
    }

    /// The host may be publishing this round right now: wait for it.
    async fn soon(run: Uuid) -> Option<Self> {
        for _ in 0..240 {
            if let Some(claim) = Self::take(run) {
                return Some(claim);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        None
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        RUNS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub(crate) async fn open(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let access = app.permissions.subscribe();
    let start = approved(&app, &login, run).await?;
    if stored(&app, run).await?.is_none() {
        if let Some(reason) = blocked(&start).await {
            return Err(conflict(reason));
        }
        let _claim = Claim::soon(run)
            .await
            .ok_or_else(|| conflict("This pull request is already being opened."))?;
        let _slot = OPENING.try_acquire().map_err(|_| {
            conflict("GitHub is busy with another pull request. Try again shortly.")
        })?;
        if let Err(error) = crate::worktrees::put_back(&app, run).await {
            eprintln!("No pull request for run {run} yet: {error:#}");
            return Err(conflict(NOT_BACK));
        }
        match publish(&app, &start).await {
            Ok(()) => super::draft::settled(&app.db, run).await?,
            Err(Stop::Failed { message, .. }) => return Err(conflict(&message)),
            Err(Stop::Refused(findings)) => {
                refuse(&app, &start, findings).await?;
                let view = json!({
                    "pull_request": null, "repository": start.repository, "blocked": null,
                    "watch": null, "refused": boundary::view(&app.db, &login, run).await?,
                });
                return with_replaced(&app, &login, run, view).await;
            }
        }
        app.private_changed_in(&login, What::of(run).on(About::Github));
    } else {
        // It is there already. If it does not have this tree or its approval
        // yet, the host was about to bring it up to date: do that now.
        super::draft::again(&app.db, run).await?;
    }
    let still = approved(&app, &login, run)
        .await
        .is_ok_and(|w| w.tree == start.tree);
    if !still || access.has_changed().unwrap_or(true) {
        return Err(missing());
    }
    let pull = stored(&app, run).await?.ok_or_else(missing)?;
    let watch = watch::view(&app.db, run, &login).await?;
    let view = json!({"pull_request": pull, "repository": start.repository, "blocked": null, "watch": watch});
    with_replaced(&app, &login, run, view).await
}

/// Keep what the secret check found for a person to decide.
pub(super) async fn refuse(app: &App, work: &Work, mut findings: Vec<Finding>) -> sqlx::Result<()> {
    let repository = work.repository.as_deref().unwrap_or_default();
    boundary::name(&app.db, work.run, &mut findings).await?;
    boundary::store(&app.db, work.run, work.project, repository, &findings).await?;
    app.changed_in(What::of(work.run).on(About::Github));
    Ok(())
}

/// Why GitHub does not have this round. The work itself goes on.
pub(super) enum Stop {
    /// The secret check found something: nothing was sent.
    Refused(Vec<Finding>),
    /// What to tell the person who asked, and the few words the run shows.
    Failed { message: String, note: &'static str },
}

impl Stop {
    fn failed(message: &str, note: &'static str) -> Self {
        Self::Failed {
            message: message.to_owned(),
            note,
        }
    }

    fn unreachable(message: &str) -> Self {
        Self::failed(message, "GitHub didn't answer")
    }
}

impl From<sqlx::Error> for Stop {
    fn from(e: sqlx::Error) -> Self {
        eprintln!("Pull request: {e}");
        Self::failed(NOT_SAVED, "couldn't save it here")
    }
}

/// A commit the host made for this run's branch (`branch_commits`).
#[derive(sqlx::FromRow)]
struct Commit {
    repository: String,
    branch: String,
    base_sha: String,
    parent_sha: String,
    second_parent: Option<String>,
    tree: String,
    head_sha: String,
    made_at: i64,
    message: String,
    /// None for a commit from before shells signed theirs.
    author: Option<String>,
    pushed: bool,
}

impl Commit {
    /// Whether it holds this round: the same tree on the same base.
    fn is(&self, work: &Work) -> bool {
        self.tree == work.tree && self.base_sha == work.base
    }
}

#[derive(sqlx::FromRow)]
struct Pull {
    id: Uuid,
    number: i32,
    repository: String,
    state: String,
    head_sha: String,
    pushed_tree: String,
    approved_tree: Option<String>,
    described: Option<String>,
}

async fn pull(app: &App, run: Uuid) -> sqlx::Result<Option<Pull>> {
    sqlx::query_as(
        "SELECT id,number,repository,state,head_sha,pushed_tree,approved_tree,described
         FROM pull_requests WHERE run_id=$1",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await
}

/// Record REV's approval on the pull request when the run's approval stands
/// for exactly the tree at its head. Only this lets a merge go ahead.
async fn mark(app: &App, run: Uuid) -> sqlx::Result<()> {
    let marked = sqlx::query(
        "UPDATE pull_requests p SET approved_tree=p.pushed_tree,merge_next_at=now(),updated_at=now()
         FROM runs r WHERE p.run_id=$1 AND r.id=p.run_id
           AND p.approved_tree IS DISTINCT FROM p.pushed_tree
           AND r.delivery#>>'{rounds,-1,tree}'=p.pushed_tree AND git_handoff(r,p.project_id,true)",
    )
    .bind(run)
    .execute(&app.db)
    .await?
    .rows_affected()
        > 0;
    if marked {
        super::merge::wake();
    }
    Ok(())
}

/// Bring GitHub to this round: its commit on the branch, a draft PR, and
/// text that says whether REV approved it. Each step is recorded, and only
/// what is missing is done. The caller holds the run's `Claim`.
pub(super) async fn publish(app: &App, work: &Work) -> Result<(), Stop> {
    let (Some(repository), Some(revision)) = (work.repository.as_deref(), work.revision) else {
        return Err(Stop::failed(NOT_CONNECTED, "GitHub isn't connected"));
    };
    let current = pull(app, work.run).await?;
    let commits: Vec<Commit> = sqlx::query_as(
        "SELECT repository,branch,base_sha,parent_sha,second_parent,tree,head_sha,made_at,message,author,pushed_at IS NOT NULL AS pushed
         FROM branch_commits WHERE run_id=$1 ORDER BY position",
    )
    .bind(work.run)
    .fetch_all(&app.db)
    .await?;
    let same = |name: &str| name.eq_ignore_ascii_case(repository);
    if let Some(pull) = &current
        && (pull.state != "open" || !same(&pull.repository) || commits.is_empty())
    {
        // Closed, merged, of an earlier connection, or from before branches
        // of several commits: it stays as it is.
        return Ok(mark(app, work.run).await?);
    }
    let last = commits.last().filter(|c| same(&c.repository));
    // Without a PR here the push is made again: it changes nothing when
    // GitHub still has the branch, and restores one that is gone.
    let sent = last.filter(|c| current.is_some() && c.pushed && c.is(work));
    let pushed_now = current
        .as_ref()
        .is_some_and(|p| sent.is_some_and(|c| c.head_sha == p.head_sha));
    let reviewed = work.approved
        || current.as_ref().is_some_and(|p| {
            p.pushed_tree == work.tree && p.approved_tree.as_deref() == Some(&work.tree)
        });
    let describes = format!(
        "{} {}",
        if reviewed { "reviewed" } else { "draft" },
        work.tree
    );
    if pushed_now
        && current
            .as_ref()
            .is_some_and(|p| p.described.as_deref() == Some(&describes))
    {
        return Ok(mark(app, work.run).await?);
    }

    let repo = Repository {
        db: &app.db,
        project: work.project,
        revision,
        name: repository,
    };
    let there = match sent {
        Some(c) => Ok(Sent {
            branch: c.branch.clone(),
            head: c.head_sha.clone(),
            squashed: false,
            default: String::new(),
        }),
        // Signed out: said before GitHub is asked anything.
        None => Err(credential::token(work.project)
            .await
            .map_err(|e| Stop::failed(e, "GitHub isn't signed in on the server"))?),
    };
    let checker = Checker::load(&repo).await.map_err(|reason| Stop::Failed {
        message: reason,
        note: "the secret check can't run",
    })?;
    let credits = credits(app, work.run, &checker).await?;
    let title = title(work, &checker);
    let summary = summary(&work.answer, &checker);
    let sent = match there {
        Ok(sent) => sent,
        Err(token) => {
            send(
                app,
                work,
                &repo,
                &checker,
                &commits,
                last,
                &title,
                &summary,
                credits.as_ref(),
                token,
            )
            .await?
        }
    };
    let texts = [
        ("pull request title", heading(work)),
        ("pull request text", work.answer.as_str()),
    ];
    boundary::sent(&app.db, work.run, &checker, &texts).await?;
    let text = section(&summary, work, reviewed, credits.as_ref());
    let (number, described) = match current {
        Some(p) => {
            if p.head_sha != sent.head {
                watch::pushed(&app.db, p.id, &sent.head, &work.tree, &work.base).await?;
                app.private_changed_in(&work.owner, What::of(work.run).on(About::Github));
            }
            (p.number, p.described)
        }
        None => create(app, work, &repo, &sent, &title, &text, &describes).await?,
    };
    let told = if described.as_deref() == Some(&describes) {
        Ok(())
    } else {
        describe(app, work, &repo, &checker, number, &sent, &text, &describes).await
    };
    // The approval holds whatever the text on GitHub says by now.
    mark(app, work.run).await?;
    if work.approved {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            crate::worktrees::published(app, work.run, FsPath::new(&work.worktree), &work.tree),
        )
        .await;
    }
    // The project's admins can merge it too.
    app.changed_in(What::of(work.run).on(About::Github));
    told
}

/// Whose work this run carries, under addresses that may be posted. None
/// when no address may: the commits then name the server alone.
async fn credits(app: &App, run: Uuid, checker: &Checker) -> sqlx::Result<Option<Credits>> {
    let held = |who: &str| !checker.text("commit author", who).is_empty();
    let credits = attribution::of(&app.db, run).await?;
    Ok(credits.and_then(|c| c.fitting(held)))
}

/// The commit on the default branch: the merging account is its author, so
/// its message names who made the work.
pub(super) async fn squashed(app: &App, run: Uuid, checker: &Checker) -> sqlx::Result<String> {
    let summary = match load(app, run).await? {
        Some(work) => summary(&work.answer, checker),
        None => String::new(),
    };
    Ok(match credits(app, run, checker).await? {
        Some(credits) => credits.sign(&summary),
        None => summary,
    })
}

struct Sent {
    branch: String,
    head: String,
    squashed: bool,
    /// The repository's default branch, for a new PR.
    default: String,
}

/// Make this round's commit, check everything the push would send for
/// secrets, record it, and push it.
#[allow(clippy::too_many_arguments)]
async fn send(
    app: &App,
    work: &Work,
    repo: &Repository<'_>,
    checker: &Checker,
    commits: &[Commit],
    last: Option<&Commit>,
    title: &str,
    summary: &str,
    credits: Option<&Credits>,
    token: credential::Token,
) -> Result<Sent, Stop> {
    // The repository answers and is the bound one before anything is pushed.
    let described = repo
        .describe()
        .await
        .map_err(|_| Stop::unreachable(UNREACHABLE))?;
    let Some(checker) = &checker.fitting(&described) else {
        // It was private a moment ago. The next try checks all of it.
        return Err(Stop::failed(NOW_PUBLIC, "the repository is public now"));
    };
    let default = described["default_branch"].as_str().unwrap_or_default();
    let earlier: Vec<String> = commits
        .iter()
        .map(|c| {
            push::raw_commit(
                &c.tree,
                &c.parent_sha,
                c.second_parent.as_deref(),
                c.made_at,
                &c.message,
                c.author.as_deref(),
            )
        })
        .collect();
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_secs() as i64);
    let branch = last.map_or_else(
        || {
            let named = push::branch(&work.kind, work.run, title);
            // Joined up, the title's words can spell one nobody may post.
            match checker.text("branch name", &named).is_empty() {
                true => named,
                false => push::branch(&work.kind, work.run, ""),
            }
        },
        |c| c.branch.clone(),
    );
    // The work was synced with a later default branch: the commit brings
    // that in, and the branch only grows.
    let second = last.and_then(|c| match c.is(work) {
        true => c.second_parent.as_deref(),
        false => (c.base_sha != work.base).then_some(work.base.as_str()),
    });
    let signed = |title: &str, body: &str| {
        let body = credits.map_or_else(|| body.to_owned(), |c| c.sign(body));
        format!("{title}\n\n{body}")
    };
    let author = credits.map_or_else(
        || format!("{} <{}>", attribution::NAME, attribution::EMAIL),
        Credits::author,
    );
    let may_go = |c: &Commit| {
        checker.redact(&c.message) == c.message
            && (c.author.iter()).all(|who| checker.text("commit author", who).is_empty())
    };
    let (parent, when, message, author) = match last {
        // The same commit again: a push that failed, or a restart after it.
        Some(c) if c.is(work) && (c.pushed || may_go(c)) => (
            c.parent_sha.clone(),
            c.made_at,
            c.message.clone(),
            c.author.clone(),
        ),
        // Never sent, and a word nobody may post came since: made anew.
        Some(c) if c.is(work) => {
            let (title, body) = c.message.split_once("\n\n").unwrap_or((&c.message, ""));
            let message = signed(&checker.redact(title), &checker.redact(body));
            (c.parent_sha.clone(), c.made_at, message, Some(author))
        }
        Some(c) => (
            c.head_sha.clone(),
            now,
            if second.is_some() {
                signed(title, "Synced with the default branch.")
            } else {
                signed(title, &format!("Review round {}.", work.round))
            },
            Some(author),
        ),
        None => (work.base.clone(), now, signed(title, summary), Some(author)),
    };
    let mut send = push::Send {
        approved: push::Approved {
            path: FsPath::new(&work.path),
            base: &work.base,
            tree: &work.tree,
            diff: &work.diff,
            when,
        },
        repository: repo.name,
        branch: &branch,
        message: &message,
        author: author.as_deref(),
        parent: &parent,
        second,
        earlier: &earlier,
    };
    let failed = |failure: push::Failure| Stop::Failed {
        message: failure.message(&branch),
        note: failure.note(),
    };
    let mut checked = send.check(&token.value, checker).await.map_err(failed)?;
    // A value in an earlier unsent commit: leave those commits out and send
    // the tree as one commit on what GitHub has. The pull request merges as
    // one commit anyway, and the person's own branch stays as it is.
    let known = checked.known.take();
    // Not after a sync: what GitHub has may then be the default branch alone.
    let held = second.is_none()
        && commits.iter().all(|c| c.second_parent.is_none())
        && checked.findings.iter().any(|f| f.commit.is_some());
    if let Some(known) = known.as_deref().filter(|id| held && *id != parent) {
        send.parent = known;
        checked = send.check(&token.value, checker).await.map_err(failed)?;
    }
    if !checked.findings.is_empty() {
        token.used().await;
        return Err(Stop::Refused(checked.findings));
    }
    // Recorded before it is sent: a restart in between sends this same
    // commit again, and GitHub then says it has it.
    let head = checked.commit;
    sqlx::query(
        "INSERT INTO branch_commits(run_id,position,project_id,repository,branch,base_sha,parent_sha,
            tree,head_sha,made_at,message,second_parent,author)
         SELECT $1,(SELECT coalesce(max(position),0)+1 FROM branch_commits WHERE run_id=$1),
            $2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12
         WHERE NOT EXISTS(SELECT FROM branch_commits WHERE run_id=$1 AND head_sha=$8)",
    )
    .bind(work.run)
    .bind(work.project)
    .bind(repo.name)
    .bind(&branch)
    .bind(&work.base)
    .bind(send.parent)
    .bind(&work.tree)
    .bind(&head)
    .bind(when)
    .bind(&message)
    .bind(second)
    .bind(&author)
    .execute(&app.db)
    .await?;
    let pushed = send.push(&head, &token.value).await;
    let squashed = send.parent != parent;
    token.used().await;
    pushed.map_err(failed)?;
    sqlx::query("UPDATE branch_commits SET pushed_at=now() WHERE run_id=$1 AND head_sha=$2")
        .bind(work.run)
        .bind(&head)
        .execute(&app.db)
        .await?;
    boundary::clear(&app.db, work.run).await?;
    Ok(Sent {
        branch,
        head,
        squashed,
        default: default.to_owned(),
    })
}

/// The PR for a branch that has none here yet: the one GitHub already has
/// for this head, after a restart, or a new draft.
async fn create(
    app: &App,
    work: &Work,
    repo: &Repository<'_>,
    sent: &Sent,
    title: &str,
    text: &str,
    describes: &str,
) -> Result<(i32, Option<String>), Stop> {
    let (branch, head) = (sent.branch.as_str(), sent.head.as_str());
    let not_opened = || Stop::failed(NOT_OPENED, "GitHub didn't open the PR");
    let found = repo
        .get(Read::PullByHead(branch))
        .await
        .map_err(|_| not_opened())?;
    let mine = |pr: &Value| own_pull(pr, repo.name, branch, head);
    let (pull, described) = match found
        .as_array()
        .and_then(|list| list.iter().find(|pr| mine(pr)))
    {
        // Its text may be from an earlier round: then it is said again.
        Some(pr) => {
            let current = pr["body"].as_str().is_some_and(|b| b.contains(text));
            let described = if current { describes } else { "" };
            (pr.clone(), described.to_owned())
        }
        None => {
            let ordinary = no_drafts(app, repo).await?;
            let new = |draft| {
                repo.send(Write::CreatePull {
                    title,
                    head: branch,
                    base: &sent.default,
                    body: text,
                    draft,
                })
            };
            let mut reply = new(!ordinary).await.map_err(|_| not_opened())?;
            if !ordinary && refuses_drafts(&reply, branch) {
                // CI starts on an ordinary PR just as well. Its text and our
                // record say "not reviewed" either way; no rule of ours goes
                // by GitHub's draft state.
                reply = new(false).await.map_err(|_| not_opened())?;
                if reply.status == 201 {
                    remember_no_drafts(app, repo).await?;
                }
            }
            if reply.status != 201 {
                return Err(not_opened());
            }
            let created = reply.body;
            if !mine(&created) {
                return Err(not_opened());
            }
            (created, describes.to_owned())
        }
    };
    let number = pull["number"]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or_else(not_opened)?;
    sqlx::query(
        "INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,
            pushed_tree,draft,opened_by,squashed,described)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT (run_id) DO NOTHING",
    )
    .bind(work.project)
    .bind(work.run)
    .bind(repo.name)
    .bind(number)
    .bind(branch)
    .bind(&work.base)
    .bind(head)
    .bind(&work.tree)
    .bind(pull["draft"].as_bool().unwrap_or(true))
    .bind(&work.owner)
    .bind(sent.squashed)
    .bind(&described)
    .execute(&app.db)
    .await?;
    watch::wake();
    Ok((number, Some(described)))
}

/// GitHub has no draft PRs in some repositories (private ones on some plans)
/// and answers 422 with a message about drafts. The branch name can hold any
/// word, so it does not count. Every other refusal stays one.
fn refuses_drafts(reply: &Reply, branch: &str) -> bool {
    let errors = reply.body["errors"].as_array();
    reply.status == 422
        && std::iter::once(&reply.body["message"])
            .chain(errors.into_iter().flatten().map(|e| &e["message"]))
            .filter_map(Value::as_str)
            .any(|m| m.replace(branch, "").to_lowercase().contains("draft"))
}

/// Whether GitHub refused a draft here since the connection last changed.
async fn no_drafts(app: &App, repo: &Repository<'_>) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM github_projects WHERE project_id=$1 AND no_drafts_revision=$2)",
    )
    .bind(repo.project)
    .bind(repo.revision)
    .fetch_one(&app.db)
    .await
}

async fn remember_no_drafts(app: &App, repo: &Repository<'_>) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE github_projects SET no_drafts_revision=revision WHERE project_id=$1 AND revision=$2",
    )
    .bind(repo.project)
    .bind(repo.revision)
    .execute(&app.db)
    .await?;
    Ok(())
}

const OPENS: &str = "<!-- subfloor -->";
const CLOSES: &str = "<!-- /subfloor -->";

/// The host's part of a PR's text. What people write around it stays.
fn section(summary: &str, work: &Work, reviewed: bool, credits: Option<&Credits>) -> String {
    let summary = summary.replace(OPENS, "").replace(CLOSES, "");
    let (tree, base) = (&work.tree[..12], &work.base[..12]);
    let (note, what) = if reviewed {
        ("", "Approved tree")
    } else {
        (
            "> **Not reviewed yet.** Checks and review run at the same time. Don't merge this yet.\n\n",
            "Unreviewed tree",
        )
    };
    let made = credits.map_or_else(
        || format!("Opened by {}.", attribution::NAME),
        |c| c.line(reviewed),
    );
    format!("{OPENS}\n{note}{summary}\n\n---\n{made} {what} `{tree}` on base `{base}`.\n{CLOSES}")
}

/// The PR's text with the host's part replaced. None when a person took that
/// part out and there is nothing to warn about.
fn spliced(body: &str, text: &str, reviewed: bool) -> Option<String> {
    let found = body.find(OPENS).and_then(|start| {
        let end = body[start..].find(CLOSES)? + start + CLOSES.len();
        Some((start, end))
    });
    match found {
        Some((start, end)) => Some(format!("{}{text}{}", &body[..start], &body[end..])),
        None if reviewed => None,
        None if body.trim().is_empty() => Some(text.to_owned()),
        None => Some(format!("{text}\n\n{body}")),
    }
}

#[allow(clippy::too_many_arguments)]
async fn describe(
    app: &App,
    work: &Work,
    repo: &Repository<'_>,
    checker: &Checker,
    number: i32,
    sent: &Sent,
    text: &str,
    describes: &str,
) -> Result<(), Stop> {
    let not_described = || Stop::failed(NOT_DESCRIBED, "GitHub didn't update the PR text");
    let pr = repo
        .get(Read::Pull(number))
        .await
        .map_err(|_| not_described())?;
    if pr["number"] != number || pr["head"]["ref"] != sent.branch.as_str() {
        return Err(not_described());
    }
    let reviewed = describes.starts_with("reviewed ");
    let current = pr["body"].as_str().unwrap_or_default();
    if let Some(body) = spliced(current, text, reviewed) {
        // What people wrote on GitHub is there already.
        let kept = spliced(current, "", true).unwrap_or_else(|| current.to_owned());
        repo.write(Write::UpdatePull {
            number,
            body: &checker.beside(&kept).redact(&body),
            kept: &kept,
        })
        .await
        .map_err(|_| not_described())?;
    }
    sqlx::query("UPDATE pull_requests SET described=$2,updated_at=now() WHERE run_id=$1")
        .bind(work.run)
        .bind(describes)
        .execute(&app.db)
        .await?;
    Ok(())
}

/// An open PR in the bound repository whose head is exactly the pushed branch
/// and commit. Anything else is someone else's PR.
fn own_pull(pr: &Value, repository: &str, branch: &str, head: &str) -> bool {
    let same = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repository))
    };
    pr["head"]["ref"] == branch
        && pr["head"]["sha"] == head
        && same(&pr["head"]["repo"]["full_name"])
        && same(&pr["base"]["repo"]["full_name"])
        && pr["state"] == "open"
        && pr["number"].as_i64().is_some_and(|n| n > 0)
}

/// The work's title, else the first line of the request.
fn heading(work: &Work) -> &str {
    work.title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            work.prompt
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
        })
}

/// The heading as a title: scrubbed, one line.
fn title(work: &Work, checker: &Checker) -> String {
    let source = heading(work);
    crate::vault::detect::seen(
        crate::vault::detect::At::new("GitHub post", crate::vault::detect::Direction::Model),
        source,
    );
    let line: String = checker
        .redact(source)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title = line[..line.floor_char_boundary(72)].trim().to_owned();
    if line.len() > title.len() {
        title.push('…');
    }
    if title.is_empty() {
        "Changes".into()
    } else {
        title
    }
}

/// The developer's summary, scrubbed and bounded for a commit and a PR body,
/// without what a harness says of itself.
fn summary(answer: &str, checker: &Checker) -> String {
    crate::vault::detect::seen(
        crate::vault::detect::At::new("GitHub post", crate::vault::detect::Direction::Model),
        answer,
    );
    let text = attribution::clean(&checker.redact(answer.trim())).replace('\0', "");
    let mut out = text[..text.floor_char_boundary(16 * 1024)].to_owned();
    if text.len() > out.len() {
        out.push_str("\n\n[Summary shortened]");
    }
    if out.is_empty() {
        "No summary was recorded.".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(title: Option<&str>, prompt: &str) -> Work {
        Work {
            run: Uuid::nil(),
            project: Uuid::nil(),
            owner: String::new(),
            path: String::new(),
            worktree: String::new(),
            kind: "build".into(),
            base: "a".repeat(40),
            tree: "b".repeat(40),
            diff: String::new(),
            round: 1,
            approved: false,
            in_review: true,
            early: true,
            merging: false,
            revision: None,
            repository: None,
            title: title.map(str::to_owned),
            prompt: prompt.into(),
            answer: String::new(),
        }
    }

    #[test]
    fn titles_are_one_bounded_line() {
        let checker = Checker::sample(&[]);
        let title = |a: &Work| title(a, &checker);
        assert_eq!(title(&work(Some("Fix\tadd\n"), "x")), "Fix add");
        assert_eq!(
            title(&work(None, "\n  Correct addition\nmore")),
            "Correct addition"
        );
        assert_eq!(title(&work(Some(" "), "")), "Changes");
        let long = title(&work(Some(&"é".repeat(100)), ""));
        assert!(long.ends_with('…') && long.len() <= 75);
    }

    #[test]
    fn only_the_exact_head_in_this_repository_counts() {
        let head = "c".repeat(40);
        let pr = json!({"number":3,"state":"open",
            "head":{"ref":"sf/b1-x","sha":head,"repo":{"full_name":"Example/Calculator"}},
            "base":{"repo":{"full_name":"example/calculator"}}});
        assert!(own_pull(&pr, "example/calculator", "sf/b1-x", &head));
        assert!(!own_pull(&pr, "example/calculator", "sf/b1-y", &head));
        assert!(!own_pull(
            &pr,
            "example/calculator",
            "sf/b1-x",
            &"d".repeat(40)
        ));
        let mut fork = pr.clone();
        fork["head"]["repo"]["full_name"] = json!("fork/calculator");
        assert!(!own_pull(&fork, "example/calculator", "sf/b1-x", &head));
        let mut closed = pr;
        closed["state"] = json!("closed");
        assert!(!own_pull(&closed, "example/calculator", "sf/b1-x", &head));
    }

    #[test]
    fn only_a_refusal_of_drafts_opens_an_ordinary_pr() {
        let reply = |status, body| Reply { status, body };
        let refuses = |r: &Reply| refuses_drafts(r, "sf/b1-support-draft-prs");
        let said = "Draft pull requests are not supported in this repository.";
        assert!(refuses(&reply(422, json!({"message": said}))));
        let nested = json!({"message":"Validation Failed","errors":[{"message": said}]});
        assert!(refuses(&reply(422, nested)));
        // The branch's own words, another reason, another status.
        let exists = json!({"message":"Validation Failed","errors":[{"message":
            "A pull request already exists for example:sf/b1-support-draft-prs."}]});
        assert!(!refuses(&reply(422, exists)));
        assert!(!refuses(&reply(
            422,
            json!({"message":"Validation Failed","errors":[{"field":"head","code":"invalid"}]})
        )));
        assert!(!refuses(&reply(404, json!({"message": said}))));
        assert!(!refuses(&reply(422, Value::Null)));
    }

    #[test]
    fn the_text_says_not_reviewed_until_it_is_and_keeps_what_people_wrote() {
        let work = work(None, "x");
        let draft = section("Adds two numbers.", &work, false, None);
        assert!(draft.contains("Not reviewed yet") && draft.contains("Unreviewed tree `bbbb"));
        let done = section("Adds two numbers.", &work, true, None);
        assert!(!done.contains("Not reviewed") && done.contains("Approved tree `bbbb"));
        let edited = format!("Fixes #3\n{draft}\ncc the team");
        let after = spliced(&edited, &done, true).unwrap();
        assert_eq!(after, format!("Fixes #3\n{done}\ncc the team"));
        assert_eq!(
            spliced(&after, &draft, false).unwrap(),
            format!("Fixes #3\n{draft}\ncc the team")
        );
        // Someone replaced the text: nothing to add, unless it needs the warning.
        assert!(spliced("Mine", &done, true).is_none());
        assert!(
            spliced("Mine", &draft, false)
                .unwrap()
                .ends_with("\n\nMine")
        );
        // An agent's summary cannot end the host's part early.
        let sly = section(&format!("a {CLOSES} b {OPENS}"), &work, false, None);
        assert_eq!(sly.matches(CLOSES).count(), 1);
        assert_eq!(sly.matches(OPENS).count(), 1);
    }
}
