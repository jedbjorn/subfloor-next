//! Open pull request: on an approved run, the host pushes the approved tree
//! as one commit on a new `sf/` branch and opens a draft PR. The agent that
//! wrote the change never sees a credential, and nothing here can reach the
//! default branch. Calling it again returns the stored PR without a call.
use super::{
    boundary::{self, Checker},
    broker::{Read, Repository, Write},
    credential, push,
};
use crate::{Api, App, auth::Operator, conflict, missing};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::Path as FsPath,
    sync::{LazyLock, Mutex},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub(crate) const NOT_CONNECTED: &str =
    "Connect this project to its GitHub repository under Settings → GitHub to open a pull request.";
pub(crate) const NOT_GITHUB: &str = "This repository isn't on GitHub. Use the bundle below.";
const UNREACHABLE: &str = "Couldn't reach the GitHub repository. Check Settings → GitHub and the server's GitHub sign-in.";
const NOT_OPENED: &str =
    "The branch is on GitHub, but GitHub didn't open the pull request. Try again shortly.";

static OPENING: Semaphore = Semaphore::const_new(2);
static RUNS: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

#[derive(sqlx::FromRow, PartialEq)]
struct Approved {
    project: Uuid,
    path: String,
    kind: String,
    base: String,
    tree: String,
    diff: String,
    completed: i64,
    fingerprint: Vec<u8>,
    revision: Option<i64>,
    repository: Option<String>,
    title: Option<String>,
    prompt: String,
    answer: String,
}

// The same approval the bundle exports, for the run's own operator.
async fn approved(app: &App, login: &str, run: Uuid) -> Api<Approved> {
    Ok(sqlx::query_as(
        "SELECT p.id AS project,p.path,r.kind,r.delivery#>>'{rounds,-1,base}' AS base,
                r.delivery#>>'{rounds,-1,tree}' AS tree,r.diff,
                floor(extract(epoch FROM r.finished_at))::bigint AS completed,
                r.review_fingerprint AS fingerprint,g.revision,g.repository,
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
             WHERE x.conversation_id=c.id AND (x.id=r.id OR (starts_with(r.prompt,$3)
                 AND x.kind=r.kind AND x.created_at<r.created_at AND NOT starts_with(x.prompt,$3)))
             ORDER BY starts_with(x.prompt,$3),x.created_at DESC LIMIT 1) o ON true
         WHERE r.id=$1 AND c.owner_login=$2 AND git_handoff(r,p.id,true)",
    )
    .bind(run)
    .bind(login)
    .bind(boundary::RECEIPT)
    .fetch_one(&app.db)
    .await?)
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
async fn blocked(approved: &Approved) -> Option<&'static str> {
    if approved.repository.is_some() {
        return None;
    }
    let origin = crate::runner::origin(FsPath::new(&approved.path)).await;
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
    let approved = approved(&app, &login, run).await?;
    let pull = stored(&app, run).await?;
    let blocked = if pull.is_some() {
        None
    } else {
        blocked(&approved).await
    };
    let mut view = json!({
        "pull_request": pull,
        "repository": approved.repository,
        "blocked": blocked,
        "watch": super::watch::view(&app.db, run).await?,
    });
    // Named only when the secret check refused, so the usual answer keeps
    // its shape.
    let refused = boundary::view(&app.db, &login, run).await?;
    if view["pull_request"].is_null() && !refused.is_null() {
        view["refused"] = refused;
    }
    Ok(Json(view))
}

struct Claim(Uuid);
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
    if let Some(pull) = stored(&app, run).await? {
        let watch = super::watch::view(&app.db, run).await?;
        return Ok(Json(
            json!({"pull_request": pull, "repository": start.repository, "blocked": null, "watch": watch}),
        ));
    }
    if let Some(reason) = blocked(&start).await {
        return Err(conflict(reason));
    }
    let (Some(repository), Some(revision)) = (start.repository.as_deref(), start.revision) else {
        return Err(conflict(NOT_CONNECTED));
    };
    let _slot = OPENING
        .try_acquire()
        .map_err(|_| conflict("GitHub is busy with another pull request. Try again shortly."))?;
    if !RUNS.lock().unwrap_or_else(|e| e.into_inner()).insert(run) {
        return Err(conflict("This pull request is already being opened."));
    }
    let _claim = Claim(run);
    let token = credential::token(start.project).await.map_err(conflict)?;
    let repo = Repository {
        db: &app.db,
        project: start.project,
        revision,
        name: repository,
    };
    let default = repo.describe().await.map_err(|_| conflict(UNREACHABLE))?;
    let default = default["default_branch"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    let checker = Checker::load(&app.db, repository)
        .await
        .map_err(|reason| conflict(&reason))?;
    let title = title(&start, &checker);
    let summary = summary(&start.answer, &checker);
    let branch = push::branch(&start.kind, run, &title);
    let message = format!("{title}\n\n{summary}");
    let mut send = push::Send {
        approved: push::Approved {
            path: FsPath::new(&start.path),
            base: &start.base,
            tree: &start.tree,
            diff: &start.diff,
            when: start.completed,
        },
        repository,
        branch: &branch,
        message: &message,
        parent: &start.base,
    };
    let failed = |failure: push::Failure| conflict(&failure.message(&branch));
    let mut checked = send.check(&token.value, &checker).await.map_err(failed)?;
    // A value in an earlier unsent commit: leave those commits out and send
    // the approved tree as one commit on what GitHub has. The pull request
    // merges as one commit anyway, and the person's own branch stays as it is.
    let known = checked.known.take();
    let earlier = checked.findings.iter().any(|f| f.commit.is_some());
    if let Some(known) = known.as_deref().filter(|id| earlier && *id != start.base) {
        send.parent = known;
        checked = send.check(&token.value, &checker).await.map_err(failed)?;
    }
    if !checked.findings.is_empty() {
        token.used().await;
        boundary::name(&app.db, &mut checked.findings).await?;
        boundary::store(&app.db, run, start.project, repository, &checked.findings).await?;
        app.changed();
        app.private_changed(&login);
        return Ok(Json(json!({
            "pull_request": null, "repository": repository, "blocked": null, "watch": null,
            "refused": boundary::view(&app.db, &login, run).await?,
        })));
    }
    let pushed = send.push(&checked.commit, &token.value).await;
    token.used().await;
    pushed.map_err(failed)?;
    boundary::clear(&app.db, run).await?;
    let squashed = send.parent != start.base;
    let head = checked.commit;

    // A retry or restart finds the PR GitHub already has for this head.
    let found = repo
        .get(Read::PullByHead(&branch))
        .await
        .map_err(|_| conflict(NOT_OPENED))?;
    let mine = |pr: &Value| own_pull(pr, repository, &branch, &head);
    let pull = match found
        .as_array()
        .and_then(|list| list.iter().find(|pr| mine(pr)))
    {
        Some(pr) => pr.clone(),
        None => {
            let body = format!(
                "{summary}\n\n---\nApproved tree `{}` on base `{}`. Opened by Subfloor Next.",
                &start.tree[..12],
                &start.base[..12]
            );
            let created = repo
                .write(Write::CreatePull {
                    title: &title,
                    head: &branch,
                    base: &default,
                    body: &body,
                })
                .await
                .map_err(|_| conflict(NOT_OPENED))?;
            if !mine(&created) {
                return Err(conflict(NOT_OPENED));
            }
            created
        }
    };
    let number = pull["number"].as_i64().and_then(|n| i32::try_from(n).ok());
    let Some(number) = number.filter(|n| *n > 0) else {
        return Err(conflict(NOT_OPENED));
    };

    // The approval must be the one that was pushed. The PR exists either
    // way, so record it whenever that holds; a retry then changes nothing.
    let finish = approved(&app, &login, run).await;
    if finish
        .as_ref()
        .is_ok_and(|f| f.fingerprint == start.fingerprint && f.tree == start.tree)
    {
        sqlx::query(
            "INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,
                pushed_tree,approved_tree,draft,opened_by,squashed)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$8,$9,$10,$11) ON CONFLICT (run_id) DO NOTHING",
        )
        .bind(start.project)
        .bind(run)
        .bind(repository)
        .bind(number)
        .bind(&branch)
        .bind(&start.base)
        .bind(&head)
        .bind(&start.tree)
        .bind(pull["draft"].as_bool().unwrap_or(true))
        .bind(&login)
        .bind(squashed)
        .execute(&app.db)
        .await?;
        app.private_changed(&login);
    }
    if finish.is_err() || access.has_changed().unwrap_or(true) {
        return Err(missing());
    }
    let pull = stored(&app, run).await?.ok_or_else(missing)?;
    let watch = super::watch::view(&app.db, run).await?;
    Ok(Json(
        json!({"pull_request": pull, "repository": repository, "blocked": null, "watch": watch}),
    ))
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

/// The work's title, else the first line of the request. Scrubbed, one line.
fn title(approved: &Approved, checker: &Checker) -> String {
    let source = approved
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            approved
                .prompt
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
        });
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
        "Approved changes".into()
    } else {
        title
    }
}

/// The developer's summary, scrubbed and bounded for a commit and a PR body.
fn summary(answer: &str, checker: &Checker) -> String {
    crate::vault::detect::seen(
        crate::vault::detect::At::new("GitHub post", crate::vault::detect::Direction::Model),
        answer,
    );
    let text = checker.redact(answer.trim()).replace('\0', "");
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

    fn approved(title: Option<&str>, prompt: &str) -> Approved {
        Approved {
            project: Uuid::nil(),
            path: String::new(),
            kind: "build".into(),
            base: "a".repeat(40),
            tree: "b".repeat(40),
            diff: String::new(),
            completed: 0,
            fingerprint: Vec::new(),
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
        let title = |a: &Approved| title(a, &checker);
        assert_eq!(title(&approved(Some("Fix\tadd\n"), "x")), "Fix add");
        assert_eq!(
            title(&approved(None, "\n  Correct addition\nmore")),
            "Correct addition"
        );
        assert_eq!(title(&approved(Some(" "), "")), "Approved changes");
        let long = title(&approved(Some(&"é".repeat(100)), ""));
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
}
