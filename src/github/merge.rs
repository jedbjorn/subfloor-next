//! Merge authority and the host's merge. A pull request the host opened
//! merges only on the operator's word (naming it, or launching its sprint
//! or mini-sprint, unless they said to leave its pull requests) and only when the reviewed tree is exactly
//! what GitHub would merge. The host merges through the fixed merge endpoint
//! with the expected head; no agent holds a credential or decides to merge.
//! Waiting is never failure: each pass records the one condition it waits on
//! and runs again when the watcher reports a change.
use super::{
    broker::{Read, Reply, Repository, Write},
    compare, sync, watch,
};
use crate::{
    Api, App,
    auth::Operator,
    bad,
    changes::{About, What},
    conflict,
    delivery::sync::Follow as Stands,
    denied,
    loops::{On, run_loop},
    missing,
    vault::scrub,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    path::Path as FsPath,
    sync::{Arc, LazyLock, Mutex},
};
use tokio::sync::Notify;
use uuid::Uuid;

/// GitHub is computing mergeability, unreachable, or the outcome of a merge
/// call is unknown: look again after this long (seconds, before the scale).
const RETRY: f64 = 120.0;
/// A follow-up step that could not finish (fetch, busy dev machine).
const FOLLOW_RETRY: f64 = 60.0;
/// Follow-up attempts before a step gives up with its note.
const FOLLOW_TRIES: i32 = 8;
/// The longest the loop sleeps without looking at the table.
const TICK: f64 = 30.0;

static WAKE: Notify = Notify::const_new();
/// A pull request's approval was recorded: look at its grants now.
pub(crate) fn wake() {
    WAKE.notify_one();
}

static PASSES: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Mutex::default);

fn slot(id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    PASSES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id)
        .or_default()
        .clone()
}

/// Who may give, keep or take back merge authority over a piece of work: a
/// project member who owns that work, or a project admin.
pub(crate) fn may_merge(role: Option<&str>, login: &str, owner: &str) -> bool {
    match role {
        Some("admin") => true,
        Some(_) => login == owner,
        None => false,
    }
}

/// What a granted pull request waits on, as the screens say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    ChecksRunning,
    ChecksFailed,
    Approval,
    Blocked,
    Rule,
    Behind,
    Conflicted,
    HeadMoved,
    Github,
    Closed,
    Binding,
    Authority,
    ApprovalChanged,
    Refused,
    /// REV has not approved what is at the head.
    Review,
    /// The default branch changed the same files, and the work cannot follow.
    Overlaps,
    /// The person answered one of its questions after REV approved.
    Answered,
    /// The work, one of its units or its sprint is paused (`on_hold`).
    Paused,
}

impl Wait {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Wait::ChecksRunning => "checks_running",
            Wait::ChecksFailed => "checks_failed",
            Wait::Approval => "approval",
            Wait::Blocked => "blocked",
            Wait::Rule => "rule",
            Wait::Behind => "behind",
            Wait::Conflicted => "conflicted",
            Wait::HeadMoved => "head_moved",
            Wait::Github => "github",
            Wait::Closed => "closed",
            Wait::Binding => "binding",
            Wait::Authority => "authority",
            Wait::ApprovalChanged => "approval_changed",
            Wait::Refused => "refused",
            Wait::Review => "review",
            Wait::Overlaps => "overlaps",
            Wait::Answered => "answered",
            Wait::Paused => "paused",
        }
    }

    /// Waits that only GitHub's own progress ends, with no change the
    /// watcher would report: look again on a timer.
    fn retries(self) -> bool {
        matches!(self, Wait::Github | Wait::Behind | Wait::Conflicted)
    }
}

/// Whether CI lets the merge go at this head, under the project's policy.
/// Off: not required. Advisory: wait for a result, then record it, never
/// blocking. Required: the selected checks green. Settled: Off, for a merge
/// nobody asked for one by one (`Row::policy`): whatever GitHub runs has
/// finished, and nothing is red.
fn ci_gate(policy: &str, state: Option<&str>) -> Result<&'static str, Wait> {
    match (policy, state) {
        ("off", Some("green")) => Ok("green"),
        ("off", _) => Ok("off"),
        ("advisory", Some("green")) => Ok("green"),
        ("advisory", Some("none")) => Ok("none"),
        ("advisory", Some("red")) => Ok("advisory_red"),
        ("advisory", _) => Err(Wait::ChecksRunning),
        ("settled", Some("none")) => Ok("none"),
        ("required" | "settled", Some("green")) => Ok("green"),
        ("required" | "settled", Some("red")) => Err(Wait::ChecksFailed),
        _ => Err(Wait::ChecksRunning),
    }
}

/// GitHub's mergeable state: go, or what it waits on. Unknown means GitHub
/// is still computing it. Blocked is never tried: a token that may bypass
/// a required review or rule would merge past it, and the host never
/// approves anything.
fn mergeable_gate(state: Option<&str>) -> Result<(), Wait> {
    match state {
        Some("clean" | "unstable" | "has_hooks" | "draft") => Ok(()),
        Some("blocked") => Err(Wait::Blocked),
        Some("dirty") => Err(Wait::Conflicted),
        Some("behind") => Err(Wait::Behind),
        _ => Err(Wait::Github),
    }
}

/// One line of GitHub's text, without control characters or secrets.
fn line(text: &str, limit: usize) -> String {
    crate::vault::detect::seen(
        crate::vault::detect::At::new("GitHub", crate::vault::detect::Direction::Host),
        text,
    );
    let flat: String = scrub::scrub(text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = flat[..flat.floor_char_boundary(limit)].trim().to_owned();
    if flat.len() > out.len() {
        out.push('…');
    }
    out
}

/// What a refused merge call waits on, with GitHub's reason when it gives
/// one. 405 is a rule or a missing approval, 409 a moved head.
fn refusal(status: u16, message: &str) -> (Wait, Option<String>) {
    let lower = message.to_ascii_lowercase();
    match status {
        409 => (Wait::HeadMoved, None),
        405 if lower.contains("approv") || lower.contains("review") => (Wait::Approval, None),
        405 if lower.contains("rule")
            || lower.contains("protected")
            || lower.contains("required status") =>
        {
            // "Repository rule violations found\n\n<the rule>": name the rule.
            let named = message
                .split_once("found")
                .map(|(_, rest)| rest)
                .and_then(|rest| rest.lines().map(str::trim).find(|l| !l.is_empty()))
                .unwrap_or(message);
            let named = line(named, 120);
            (Wait::Rule, (!named.is_empty()).then_some(named))
        }
        _ => {
            let reason = line(message, 160);
            (Wait::Refused, (!reason.is_empty()).then_some(reason))
        }
    }
}

/// The squash commit's subject: the PR title as GitHub has it, one line.
fn subject(title: &str, number: i32) -> String {
    let title = line(title, 200);
    if title.is_empty() {
        format!("Merge pull request #{number}")
    } else {
        format!("{title} (#{number})")
    }
}

// ---------------------------------------------------------------- grants

/// The merge state of one pull request, as the screens show it.
pub(super) const DISPLAY: &str = "merge_view(p.id) || CASE
    WHEN $1::text IS NOT NULL AND p.state='open' AND (
        EXISTS(SELECT FROM merges m WHERE m.pull_request=p.id AND m.state='merging')
        OR (p.merge_next_at IS NOT NULL AND EXISTS(SELECT FROM merge_word(p))))
    THEN jsonb_build_object('held',$1) ELSE '{}'::jsonb END";

async fn view(db: &PgPool, pr: Uuid, login: &str) -> sqlx::Result<Value> {
    sqlx::query_scalar(&format!(
        "SELECT {DISPLAY} FROM pull_requests p WHERE p.id=$2"
    ))
    .bind(
        crate::vault::closed()
            .await
            .then(|| crate::vault::wait_line(login)),
    )
    .bind(pr)
    .fetch_one(db)
    .await
}

#[derive(sqlx::FromRow)]
struct Target {
    id: Uuid,
    state: String,
    owner: String,
    repository: String,
    bound: Option<String>,
    merged: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GrantRequest {
    request_id: Option<Uuid>,
    via: Option<String>,
}

/// Give merge authority over PR `number` of this project. The caller must
/// be a member who owns the work or a project admin. Repeating it is safe.
async fn give(
    app: &App,
    login: &str,
    project: Uuid,
    number: i32,
    via: &str,
    request: Option<Uuid>,
) -> Api<Value> {
    let mut tx = app.db.begin().await?;
    let role: Option<String> =
        sqlx::query_scalar("SELECT role FROM members WHERE project_id=$1 AND login=$2 FOR SHARE")
            .bind(project)
            .bind(login)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(role) = role else {
        return Err(missing());
    };
    let target = sqlx::query_as::<_, Target>(
        "SELECT p.id,p.state,c.owner_login AS owner,p.repository,g.repository AS bound,
                EXISTS(SELECT FROM merges m WHERE m.pull_request=p.id) AS merged
         FROM pull_requests p JOIN runs r ON r.id=p.run_id
         JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN github_projects g ON g.project_id=p.project_id
         WHERE p.project_id=$1 AND p.number=$2 AND p.branch IS NOT NULL
         ORDER BY lower(p.repository)=lower(coalesce(g.repository,'')) DESC,p.created_at DESC
         LIMIT 1 FOR UPDATE OF p",
    )
    .bind(project)
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        conflict(&format!(
            "Subfloor didn't open pull request #{number} in this project."
        ))
    })?;
    if !may_merge(Some(&role), login, &target.owner) {
        return Err(denied());
    }
    if target.merged || target.state == "merged" {
        return Err(conflict(&format!(
            "Pull request #{number} is already merged."
        )));
    }
    if target.state == "closed" {
        return Err(conflict(&format!("Pull request #{number} is closed.")));
    }
    if !target
        .bound
        .as_deref()
        .is_some_and(|b| b.eq_ignore_ascii_case(&target.repository))
    {
        return Err(conflict(
            "This project's GitHub connection changed since the pull request was opened.",
        ));
    }
    let live: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM merge_grants WHERE revoked_at IS NULL AND kind='pr' AND pr_id=$1",
    )
    .bind(target.id)
    .fetch_optional(&mut *tx)
    .await?;
    if live.is_none() {
        sqlx::query(
            "INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via,request_id)
             VALUES ($1,'pr',$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
        )
        .bind(project)
        .bind(target.id)
        .bind(&target.repository)
        .bind(login)
        .bind(via)
        .bind(request)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE pull_requests SET merge_next_at=now() WHERE id=$1")
        .bind(target.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    WAKE.notify_one();
    changed(app, project);
    Ok(json!({"number": number, "merge": view(&app.db, target.id, login).await?}))
}

/// Tell every member's screens that merge state changed in this project.
fn changed(app: &App, project: Uuid) {
    crate::conductor::parallel::wake();
    app.changed_in(What::project(project).on(About::Github));
}

/// "Merge when ready" and `sf merge PROJECT PR`.
pub(crate) async fn grant(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path((project, number)): Path<(Uuid, i32)>,
    Json(input): Json<GrantRequest>,
) -> Api {
    let via = match input.via.as_deref() {
        None | Some("button") => "button",
        Some("cli") => "cli",
        _ => return Err(bad("Use Merge when ready or sf merge.")),
    };
    if number < 1 {
        return Err(bad("Use a positive pull request number."));
    }
    give(&app, &login, project, number, via, input.request_id)
        .await
        .map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    text: String,
    request_id: Option<Uuid>,
}

/// `merge #N` or `/merge N` typed in this project's chat. The host parses
/// the operator's own text exactly; anything else is not a grant.
pub(crate) async fn command(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(input): Json<Command>,
) -> Api {
    let number = crate::api::merge::parse(&input.text)
        .ok_or_else(|| bad("Type merge #N to merge a pull request Subfloor opened."))?;
    give(&app, &login, project, number, "chat", input.request_id)
        .await
        .map(Json)
}

/// Take back merge authority over PR `number`, until the merge starts.
pub(crate) async fn revoke(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path((project, number)): Path<(Uuid, i32)>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let role: Option<String> =
        sqlx::query_scalar("SELECT role FROM members WHERE project_id=$1 AND login=$2 FOR SHARE")
            .bind(project)
            .bind(&login)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(role) = role else {
        return Err(missing());
    };
    let (id, owner): (Uuid, String) = sqlx::query_as(
        "SELECT p.id,c.owner_login FROM pull_requests p JOIN runs r ON r.id=p.run_id
         JOIN conversations c ON c.id=r.conversation_id
         WHERE p.project_id=$1 AND p.number=$2 ORDER BY p.created_at DESC LIMIT 1",
    )
    .bind(project)
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    if !may_merge(Some(&role), &login, &owner) {
        return Err(denied());
    }
    // The pass locks the grant while it records that the merge starts, so
    // either this sees that row or the pass sees the revocation.
    sqlx::query(
        "UPDATE merge_grants SET revoked_at=now(),revoked_by=$2
         WHERE pr_id=$1 AND kind='pr' AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(&login)
    .execute(&mut *tx)
    .await?;
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM merges WHERE pull_request=$1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(conflict("The merge has already started."));
    }
    sqlx::query("UPDATE pull_requests SET merge_wait=NULL,merge_reason=NULL WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    changed(&app, project);
    Ok(Json(
        json!({"number": number, "merge": view(&app.db, id, &login).await?}),
    ))
}

#[derive(sqlx::FromRow)]
struct Sprint {
    project: Uuid,
    owner: String,
    role: Option<String>,
    bound: Option<String>,
    /// Merging deploys to a server here: each pull request needs its own click.
    deploys: bool,
}

async fn sprint(db: &mut sqlx::PgConnection, run: Uuid, login: &str) -> Api<Sprint> {
    let found = sqlx::query_as::<_, Sprint>(
        "SELECT c.project_id AS project,c.owner_login AS owner,m.role,g.repository AS bound,
            coalesce(p.merge_deploys,false) AS deploys
         FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
         LEFT JOIN members m ON m.project_id=c.project_id AND m.login=$2
         LEFT JOIN github_projects g ON g.project_id=c.project_id AND g.repository<>''
         WHERE r.id=$1 AND (r.kind='sprint' OR r.delivery->>'agreed'='true') FOR SHARE OF r",
    )
    .bind(run)
    .bind(login)
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)?;
    if found.role.is_none() {
        return Err(missing());
    }
    Ok(found)
}

async fn sprint_view(db: &PgPool, run: Uuid, can: bool) -> sqlx::Result<Value> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('allowed',g.id IS NOT NULL,'can_change',$2 AND p.merge_deploys IS NOT TRUE,
            'grant',CASE WHEN g.id IS NOT NULL THEN jsonb_build_object('by',g.granted_by,
                'at',run_ms(g.granted_at),'via',g.via) END)
         FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
         LEFT JOIN merge_grants g ON g.sprint_run_id=r.id AND g.kind='sprint' AND g.revoked_at IS NULL
            AND p.merge_deploys IS NOT TRUE
         WHERE r.id=$1",
    )
    .bind(run)
    .bind(can)
    .fetch_one(db)
    .await
}

/// Whether this sprint's pull request merges without a click. Where merging
/// deploys it never does, and nobody can change that here.
pub(crate) async fn sprint_show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let mut db = app.db.acquire().await?;
    let s = sprint(&mut db, run, &login).await?;
    let can = may_merge(s.role.as_deref(), &login, &s.owner);
    Ok(Json(sprint_view(&app.db, run, can).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Allow {
    allow: bool,
}

/// "Pause merges" (allow false) and allowing them again on a sprint.
pub(crate) async fn sprint_set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(input): Json<Allow>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let s = sprint(&mut tx, run, &login).await?;
    if !may_merge(s.role.as_deref(), &login, &s.owner) {
        return Err(denied());
    }
    if input.allow {
        if s.deploys {
            return Err(conflict(
                "Merging deploys to a server here. Merge the pull request itself once it is ready.",
            ));
        }
        let bound = s.bound.ok_or_else(|| {
            conflict("Connect this project to GitHub under Settings → GitHub first.")
        })?;
        sqlx::query(
            "INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via)
             VALUES ($1,'sprint',$2,$3,$4,'button') ON CONFLICT DO NOTHING",
        )
        .bind(s.project)
        .bind(run)
        .bind(bound)
        .bind(&login)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE pull_requests SET merge_next_at=now() WHERE state='open' AND run_id=$1",
        )
        .bind(run)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE merge_grants SET revoked_at=now(),revoked_by=$2
             WHERE sprint_run_id=$1 AND kind='sprint' AND revoked_at IS NULL",
        )
        .bind(run)
        .bind(&login)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    WAKE.notify_one();
    changed(&app, s.project);
    Ok(Json(sprint_view(&app.db, run, true).await?))
}

/// Whether a finished pull request of project `p` waits for the person's
/// click: someone said that merging deploys to a server. Publishing a
/// release does not count. Without an answer the start of a sprint permits its
/// merge, as after a no.
pub(crate) const MERGE_WAITS: &str = "(p.merge_deploys IS TRUE)";

/// Record "Merge when verified" for a sprint or a mini-sprint being
/// launched, in the launch transaction. Only the operator's own launch
/// reaches this. Where merging deploys no launch grants it: the pull request
/// waits for their click. A no of their own (`wish`) stands. Without a
/// GitHub connection there is nothing to merge and nothing is recorded:
/// "Allow merges" on the sprint grants it after connecting.
pub(crate) async fn launch_grant(
    tx: &mut sqlx::PgConnection,
    project: Uuid,
    run: Uuid,
    login: &str,
    wish: Option<bool>,
) -> Api<()> {
    if wish == Some(false) {
        return Ok(());
    }
    let bound: Option<String> = sqlx::query_scalar(&format!(
        "SELECT g.repository FROM github_projects g JOIN projects p ON p.id=g.project_id
         WHERE g.project_id=$1 AND g.repository<>'' AND NOT {MERGE_WAITS} FOR SHARE OF p",
    ))
    .bind(project)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(bound) = bound else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via)
         VALUES ($1,'sprint',$2,$3,$4,'launch')",
    )
    .bind(project)
    .bind(run)
    .bind(bound)
    .bind(login)
    .execute(tx)
    .await?;
    Ok(())
}

/// Save whether merging deploys to a server. When it does, every pull request waits for
/// its own click, also under a word given before. Call `answered` once this is committed.
pub(crate) async fn save_deploys(
    tx: &mut sqlx::PgConnection,
    project: Uuid,
    deploys: bool,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE projects SET merge_deploys=$2 WHERE id=$1")
        .bind(project)
        .bind(deploys)
        .execute(&mut *tx)
        .await?;
    // Look again at what waits: the answer may change what counts.
    sqlx::query(
        "UPDATE pull_requests SET merge_next_at=now() WHERE project_id=$1 AND state='open'",
    )
    .bind(project)
    .execute(tx)
    .await?;
    Ok(())
}

pub(crate) async fn answered(app: &App, project: Uuid) {
    WAKE.notify_one();
    changed(app, project);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    follow_checkout: Option<bool>,
    /// Null goes back to the global default.
    #[serde(default, deserialize_with = "crate::server_defaults::given")]
    draft_prs: Option<Option<bool>>,
    merge_deploys: Option<bool>,
}

/// Whether a merge fast-forwards a clean checkout on the default branch,
/// whether a candidate's draft PR opens before review, and whether merging
/// deploys, so that a sprint merges only on the person's word. That one is
/// null until an admin answers it; `branch` names the default branch to ask.
pub(crate) async fn settings(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    let (mut settings, path): (Value, String) = sqlx::query_as(&format!(
        "SELECT jsonb_build_object('follow_checkout',p.follow_checkout,'draft_prs',draft_prs_on(p.draft_prs),
            'draft_prs_source',CASE WHEN p.draft_prs IS NOT NULL THEN 'project'
                WHEN (SELECT draft_prs FROM server_defaults) IS NOT NULL THEN 'global' ELSE 'suggested' END,
            'merge_deploys',p.merge_deploys,'merge_waits',{MERGE_WAITS},'can_edit',m.role='admin',
            'github',EXISTS(SELECT FROM github_projects g WHERE g.project_id=p.id AND g.repository<>'')),p.path
         FROM projects p JOIN members m ON m.project_id=p.id WHERE p.id=$1 AND m.login=$2",
    ))
    .bind(project)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    if settings["merge_deploys"].is_null() && settings["github"] == true {
        settings["branch"] = json!(crate::runner::follow::default_branch(FsPath::new(&path)).await);
    }
    Ok(Json(settings))
}

pub(crate) async fn configure(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(input): Json<Settings>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let done = sqlx::query(
        "UPDATE projects p SET follow_checkout=coalesce($3,p.follow_checkout),
            draft_prs=CASE WHEN $4 THEN $5 ELSE p.draft_prs END FROM members m
         WHERE p.id=$1 AND m.project_id=p.id AND m.login=$2 AND m.role='admin'",
    )
    .bind(project)
    .bind(&login)
    .bind(input.follow_checkout)
    .bind(input.draft_prs.is_some())
    .bind(input.draft_prs.flatten())
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(denied());
    }
    if let Some(deploys) = input.merge_deploys {
        save_deploys(&mut tx, project, deploys).await?;
    }
    tx.commit().await?;
    if input.merge_deploys.is_some() {
        answered(&app, project).await;
    }
    app.changed_in(What::project(project).on(crate::changes::About::Github));
    settings(State(app), Extension(Operator(login)), Path(project)).await
}

// ---------------------------------------------------------------- the pass

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    run: Uuid,
    project_id: Uuid,
    repository: String,
    number: i32,
    /// None for one the host didn't open: a person merges that on GitHub.
    branch: Option<String>,
    head_sha: String,
    approved_tree: Option<String>,
    ci_state: String,
    ci_head: Option<String>,
    bound: Option<String>,
    revision: Option<i64>,
    ci: String,
    /// REV approved with its red checks in view.
    judged: bool,
    owner: String,
    approved: bool,
    in_review: bool,
    on_hold: bool,
    merge_state: Option<String>,
    merge_grant: Option<Uuid>,
}

impl Row {
    /// The CI rule for a merge under this grant. A sprint's standing word
    /// says "once the checks pass", so it does not run ahead of them where
    /// CI is Off. The person's own Merge there does not wait.
    fn policy(&self, grant: &Grant) -> &str {
        match self.ci.as_str() {
            "off" if grant.standing && self.judged => "advisory",
            "off" if grant.standing => "settled",
            ci => ci,
        }
    }
}

async fn load(db: &PgPool, id: Uuid) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(
        "SELECT p.id,p.run_id AS run,p.project_id,p.repository,p.number,p.branch,p.head_sha,p.approved_tree,
            p.ci_state,p.ci_head,g.repository AS bound,g.revision,coalesce(g.ci,'off') AS ci,
            coalesce(r.delivery#>>'{rounds,-1,ci,judged}'='true',false) AS judged,
            c.owner_login AS owner,
            coalesce(git_handoff(r,p.project_id,true) AND r.delivery#>>'{rounds,-1,tree}'=p.approved_tree
                AND EXISTS(SELECT FROM members o WHERE o.project_id=p.project_id AND o.login=c.owner_login),
                false) AS approved,
            p.approved_tree IS NULL OR r.status IN ('queued','running') AS in_review,
            work_on_hold(r) AS on_hold,
            m.state AS merge_state,m.grant_id AS merge_grant
         FROM pull_requests p JOIN runs r ON r.id=p.run_id
         JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN github_projects g ON g.project_id=p.project_id
         LEFT JOIN merges m ON m.pull_request=p.id
         WHERE p.id=$1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

#[derive(sqlx::FromRow)]
struct Grant {
    id: Uuid,
    /// Given for a whole sprint, not for this pull request.
    standing: bool,
    repository: String,
    granted_by: String,
    role: Option<String>,
}

/// The live grants covering this pull request, with their givers' roles now.
async fn grants(db: &PgPool, row: &Row) -> sqlx::Result<Vec<Grant>> {
    sqlx::query_as(
        "SELECT g.id,g.pr_id IS NULL AS standing,g.repository,g.granted_by,m.role
         FROM pull_requests p CROSS JOIN LATERAL merge_word(p) g
         LEFT JOIN members m ON m.project_id=g.project_id AND m.login=g.granted_by
         WHERE p.id=$1 ORDER BY g.kind='pr' DESC,g.granted_at",
    )
    .bind(row.id)
    .fetch_all(db)
    .await
}

/// Whether the person answered a question of this work that no step read.
async fn unread(db: &PgPool, run: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT unread_answer($1)")
        .bind(run)
        .fetch_one(db)
        .await
}

/// Record what this pull request waits on. Waits GitHub alone ends are
/// looked at again on a timer; the rest wait for the watcher.
async fn wait(
    app: &App,
    row: &Row,
    wait: Option<Wait>,
    reason: Option<String>,
) -> sqlx::Result<()> {
    // A pass only ever brings the next one forward: a grant given while
    // this pass ran has already asked for another, and keeps it.
    let mut tx = app.db.begin().await?;
    let (prior, prior_reason, elapsed): (Option<String>, Option<String>, Option<f64>) =
        sqlx::query_as(
            "SELECT merge_wait,merge_reason,extract(epoch FROM now()-merge_wait_since)::float8
                       FROM pull_requests WHERE id=$1 FOR UPDATE",
        )
        .bind(row.id)
        .fetch_one(&mut *tx)
        .await?;
    let code = wait.map(Wait::code);
    let elapsed = if prior.as_deref() == code {
        elapsed.unwrap_or_default()
    } else {
        0.0
    };
    let next = wait.filter(|wait| wait.retries()).map(|_| {
        let delays = crate::loops::waits(watch::secs(RETRY), watch::secs(RETRY * 4.0));
        let mut spent = 0.0;
        delays
            .iter()
            .copied()
            .find(|delay| {
                spent += delay;
                elapsed < spent
            })
            .unwrap_or_else(|| *delays.last().unwrap())
    });
    sqlx::query(
        "UPDATE pull_requests SET merge_wait=$2,merge_reason=$3,merge_checked_at=now(),
            merge_wait_since=CASE WHEN $2 IS NULL THEN NULL
                WHEN merge_wait IS DISTINCT FROM $2 THEN now() ELSE coalesce(merge_wait_since,now()) END,
            merge_next_at=CASE WHEN $4::float8 IS NULL THEN merge_next_at
                ELSE least(merge_next_at,now()+$4*interval '1 second') END WHERE id=$1",
    )
    .bind(row.id)
    .bind(code)
    .bind(&reason)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if prior.as_deref() != code || prior_reason != reason {
        changed(app, row.project_id);
    }
    Ok(())
}

async fn wait_for_github(app: &App, row: &Row, reason: &str) -> sqlx::Result<()> {
    let reason = line(reason, 160);
    eprintln!("Merge: {}#{} waits: {reason}", row.repository, row.number);
    wait(app, row, Some(Wait::Github), Some(reason)).await
}

/// What the pass keeps from a fresh read of the pull request, if it is the
/// one the host opened.
struct Fresh {
    state: &'static str,
    head: String,
    draft: bool,
    mergeable: Option<String>,
    node: String,
    title: String,
    merge_sha: Option<String>,
}

fn fresh(pr: &Value, repository: &str, number: i32, branch: &str) -> Option<Fresh> {
    let same = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repository))
    };
    let plain =
        |s: &str| s.len() == 40 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    let head = pr["head"]["sha"].as_str().filter(|s| plain(s))?;
    if pr["number"].as_i64() != Some(number.into())
        || pr["head"]["ref"] != branch
        || !same(&pr["head"]["repo"]["full_name"])
        || !same(&pr["base"]["repo"]["full_name"])
    {
        return None;
    }
    let merged = pr["merged"] == true;
    let state = match pr["state"].as_str()? {
        "open" if !merged => "open",
        "closed" if merged => "merged",
        "closed" => "closed",
        _ => return None,
    };
    Some(Fresh {
        state,
        head: head.to_owned(),
        draft: pr["draft"] == true,
        mergeable: pr["mergeable_state"].as_str().map(str::to_owned),
        node: pr["node_id"].as_str().unwrap_or_default().to_owned(),
        title: pr["title"].as_str().unwrap_or_default().to_owned(),
        merge_sha: pr["merge_commit_sha"]
            .as_str()
            .filter(|s| plain(s))
            .map(str::to_owned),
    })
}

/// Write down a merge GitHub confirmed, once, with the word that allowed it
/// if there is one. Starts the follow-up. The pull request comes first here
/// and in the watcher, so the two never wait on each other.
pub(super) async fn settle(
    db: &mut sqlx::PgConnection,
    pull_request: Uuid,
    grant: Option<Uuid>,
    head: &str,
    sha: &str,
    by_host: bool,
) -> sqlx::Result<()> {
    // The watcher records the merged state on its next read: read now.
    sqlx::query(
        "UPDATE pull_requests SET merge_wait=NULL,merge_reason=NULL,merge_next_at=NULL,
            merge_checked_at=now(),next_poll_at=CASE WHEN state='open' THEN now() ELSE next_poll_at END
         WHERE id=$1",
    )
    .bind(pull_request)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO merges(pull_request,project_id,grant_id,head_sha,tree,ci,by_host,state,merge_sha,
            merged_at,next_follow_at)
         SELECT p.id,p.project_id,coalesce($2,(SELECT g.id FROM merge_word(p) g
                ORDER BY g.kind='pr' DESC,g.granted_at LIMIT 1)),
            $3,coalesce(p.approved_tree,$3),'unknown',$5,'merged',$4,now(),now()
         FROM pull_requests p WHERE p.id=$1
         ON CONFLICT (pull_request) DO UPDATE SET state='merged',merge_sha=$4,merged_at=now(),
            next_follow_at=now() WHERE merges.state='merging'",
    )
    .bind(pull_request)
    .bind(grant)
    .bind(head)
    .bind(sha)
    .bind(by_host)
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Record what this pass merged, or found merged.
async fn merged(
    app: &App,
    row: &Row,
    grant: Option<Uuid>,
    head: &str,
    sha: &str,
    by_host: bool,
) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    settle(&mut tx, row.id, grant, head, sha, by_host).await?;
    tx.commit().await?;
    watch::wake();
    WAKE.notify_one();
    eprintln!(
        "Merge: {}#{} merged as {}",
        row.repository,
        row.number,
        &sha[..12]
    );
    changed(app, row.project_id);
    Ok(())
}

async fn forget(db: &PgPool, row: &Row) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM merges WHERE pull_request=$1 AND state='merging'")
        .bind(row.id)
        .execute(db)
        .await?;
    Ok(())
}

/// One pass over one pull request. The caller holds its slot.
async fn pass(app: &App, id: Uuid) -> anyhow::Result<()> {
    let Some(row) = load(&app.db, id).await? else {
        return Ok(());
    };
    if row.merge_state.as_deref() == Some("merged") {
        return Ok(());
    }
    let Some(branch) = row.branch.as_deref() else {
        return Ok(());
    };
    let merging = row.merge_state.as_deref() == Some("merging");
    let live = grants(&app.db, &row).await?;
    // Nothing merges without a grant, however green.
    if live.is_empty() && !merging {
        return Ok(wait(app, &row, None, None).await?);
    }
    let grant = live
        .iter()
        .find(|g| may_merge(g.role.as_deref(), &g.granted_by, &row.owner));
    let bound = row
        .bound
        .as_deref()
        .filter(|b| b.eq_ignore_ascii_case(&row.repository));
    let Some(name) = bound else {
        forget(&app.db, &row).await?;
        return Ok(wait(app, &row, Some(Wait::Binding), None).await?);
    };
    let repo = Repository {
        db: &app.db,
        project: row.project_id,
        revision: row.revision.unwrap_or(0),
        name,
    };
    // Read the pull request first: a merge already done is success, also
    // after a restart between deciding and recording.
    let response = match repo.get(Read::Pull(row.number)).await {
        Ok(response) => response,
        Err(error) => {
            let reason = format!("Could not read the pull request: {error:#}");
            return Ok(wait_for_github(app, &row, &reason).await?);
        }
    };
    let Some(pr) = fresh(&response, name, row.number, branch) else {
        return Ok(
            wait_for_github(app, &row, "GitHub returned an unexpected pull request.").await?,
        );
    };
    if pr.state == "merged" {
        let sha = pr.merge_sha.as_deref().unwrap_or(&pr.head);
        let by = row.merge_grant.or(grant.map(|g| g.id));
        return Ok(merged(app, &row, by, &pr.head, sha, merging).await?);
    }
    if pr.state == "closed" {
        forget(&app.db, &row).await?;
        return Ok(wait(app, &row, Some(Wait::Closed), None).await?);
    }
    let Some(grant) = grant else {
        forget(&app.db, &row).await?;
        let lapsed = (!live.is_empty()).then_some(Wait::Authority);
        return Ok(wait(app, &row, lapsed, None).await?);
    };
    if !grant.repository.eq_ignore_ascii_case(name) {
        forget(&app.db, &row).await?;
        return Ok(wait(app, &row, Some(Wait::Binding), None).await?);
    }
    // Paused work (or one of its units, or its sprint) holds a merge that was
    // already allowed. The grant stays; Resume work lets it go on by itself.
    if row.on_hold {
        forget(&app.db, &row).await?;
        return Ok(wait(app, &row, Some(Wait::Paused), None).await?);
    }
    let Some(approved) = row.approved_tree.as_deref().filter(|_| row.approved) else {
        forget(&app.db, &row).await?;
        let why = if row.in_review {
            Wait::Review
        } else {
            Wait::ApprovalChanged
        };
        return Ok(wait(app, &row, Some(why), None).await?);
    };
    // Exactly the reviewed commit: the head the host pushed, whose tree is
    // the approved tree, as GitHub reports it.
    if pr.head != row.head_sha {
        forget(&app.db, &row).await?;
        return Ok(wait(app, &row, Some(Wait::HeadMoved), None).await?);
    }
    match compare::head_commit(&repo, &pr.head).await {
        Ok((tree, _)) if tree == approved => {}
        Ok(_) => {
            forget(&app.db, &row).await?;
            return Ok(wait(app, &row, Some(Wait::HeadMoved), None).await?);
        }
        Err(error) => {
            let reason = format!("Could not read the head commit: {error:#}");
            return Ok(wait_for_github(app, &row, &reason).await?);
        }
    }
    // A word given for the whole sprint does not cover what the person said
    // since: REV sees it first (`conductor::merging`).
    if grant.standing && unread(&app.db, row.run).await? {
        crate::conductor::parallel::wake();
        return Ok(wait(app, &row, Some(Wait::Answered), None).await?);
    }
    let checks =
        (row.ci_head.as_deref() == Some(pr.head.as_str())).then_some(row.ci_state.as_str());
    let policy = row.policy(grant);
    let ci = match ci_gate(policy, checks) {
        Ok(ci) => ci,
        Err(w) => return Ok(wait(app, &row, Some(w), None).await?),
    };
    // "No checks" is settled early. A check that appeared since still counts.
    if ci == "none" {
        let now = watch::confirm(app, row.id, &pr.head).await?;
        match ci_gate(policy, now.as_deref()) {
            Ok("none") => {}
            Ok(_) => return Ok(wait(app, &row, Some(Wait::ChecksRunning), None).await?),
            Err(w) => return Ok(wait(app, &row, Some(w), None).await?),
        }
    }
    let gate = mergeable_gate(pr.mergeable.as_deref());
    if matches!(gate, Ok(()) | Err(Wait::Behind | Wait::Conflicted)) {
        // Someone else's merge may have changed the same files since REV and
        // the verification saw this.
        match crate::conductor::merging::up_to_date(app, row.run, gate == Err(Wait::Behind)).await {
            Ok(Stands::Clean) => {}
            Ok(Stands::Back) => return Ok(wait(app, &row, Some(Wait::Behind), None).await?),
            // Nobody looked at the two together, so only the person's own
            // click on this pull request merges it.
            Ok(Stands::Stuck) if grant.standing && gate.is_ok() => {
                return Ok(wait(app, &row, Some(Wait::Overlaps), None).await?);
            }
            Ok(Stands::Stuck) => {
                if let Err(why) = gate {
                    return Ok(wait(
                        app,
                        &row,
                        Some(why),
                        Some("Could not sync this checkout with the default branch.".into()),
                    )
                    .await?);
                }
            }
            Err(error) => {
                return Ok(wait_for_github(app, &row, &format!("{error:#}")).await?);
            }
        }
    }
    if let Err(w) = gate {
        return Ok(wait(app, &row, Some(w), None).await?);
    }
    if pr.draft {
        let ready = repo.send(Write::MarkReady { node: &pr.node }).await;
        let done = ready.as_ref().is_ok_and(|r| {
            let p = &r.body["data"]["markPullRequestReadyForReview"]["pullRequest"];
            r.status == 200
                && r.body.get("errors").is_none()
                && p["number"].as_i64() == Some(row.number.into())
                && p["isDraft"] == false
                && p["repository"]["nameWithOwner"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
        });
        if !done {
            eprintln!(
                "Merge: {}#{} couldn't be marked ready",
                row.repository, row.number
            );
        }
        // Either way, merge only after reading what GitHub says about the
        // ready PR: a draft's mergeable state hides a required review.
        return Ok(wait(app, &row, Some(Wait::Github), None).await?);
    }
    // The subject is the title on GitHub, which someone may have edited:
    // take out what the secret check would refuse, so it cannot stop here.
    let (title, message) = match super::boundary::Checker::load(&repo).await {
        Ok(checker) => (
            checker.redact(&subject(&pr.title, row.number)),
            super::open::squashed(app, row.run, &checker).await?,
        ),
        Err(reason) => {
            return Ok(wait_for_github(app, &row, &reason).await?);
        }
    };
    // Decide: the grant must still count while the merge is recorded as
    // started. A revocation, a pause or the answer that merging deploys,
    // either lands first or sees this row (`hold` writes pull_requests too).
    let mut tx = app.db.begin().await?;
    let still = still_granted(&mut tx, grant.id, row.id).await?;
    if still.is_none() {
        tx.rollback().await?;
        // Something changed just now: say pause if that is what changed.
        let paused = load(&app.db, row.id).await?.is_some_and(|r| r.on_hold);
        let why = if paused { Wait::Paused } else { Wait::Github };
        return Ok(wait(app, &row, Some(why), None).await?);
    }
    sqlx::query(
        "INSERT INTO merges(pull_request,project_id,grant_id,head_sha,tree,ci,state)
         VALUES ($1,$2,$3,$4,$5,$6,'merging')
         ON CONFLICT (pull_request) DO UPDATE SET decided_at=now(),grant_id=$3,ci=$6
            WHERE merges.state='merging'",
    )
    .bind(row.id)
    .bind(row.project_id)
    .bind(grant.id)
    .bind(&pr.head)
    .bind(approved)
    .bind(ci)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let reply = repo
        .send(Write::Merge {
            number: row.number,
            sha: &pr.head,
            title: &title,
            message: &message,
        })
        .await;
    match reply {
        Ok(Reply { status: 200, body }) => {
            let sha = body["sha"].as_str().filter(|s| {
                s.len() == pr.head.len()
                    && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            });
            match (body["merged"] == true, sha) {
                (true, Some(sha)) => merged(app, &row, Some(grant.id), &pr.head, sha, true).await?,
                // An answer that doesn't say what happened: read again soon.
                _ => wait(app, &row, Some(Wait::Github), None).await?,
            }
        }
        Ok(Reply { status, body }) => {
            forget(&app.db, &row).await?;
            let (w, reason) = refusal(status, body["message"].as_str().unwrap_or_default());
            eprintln!(
                "Merge: {}#{} waits: GitHub answered {status}",
                row.repository, row.number
            );
            wait(app, &row, Some(w), reason).await?;
        }
        // No answer: the merge may or may not have happened. The row stays
        // 'merging', and the next pass reads the pull request first.
        Err(_) => wait(app, &row, Some(Wait::Github), None).await?,
    }
    Ok(())
}

/// Whether `grant` still lets `pr` merge and start now: live, covering this
/// pull request, its approval standing and neither the work nor its sprint
/// paused. Run inside the transaction that records the merge.
async fn still_granted(
    db: &mut sqlx::PgConnection,
    grant: Uuid,
    pr: Uuid,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT g.id FROM merge_grants g JOIN pull_requests p ON p.id=$2 JOIN projects j ON j.id=p.project_id
         WHERE g.id=$1 AND g.revoked_at IS NULL AND (g.pr_id=p.id
           OR (g.sprint_run_id=granting_sprint(p.run_id) AND j.merge_deploys IS NOT TRUE
               AND NOT unread_answer(p.run_id)))
           AND EXISTS(SELECT FROM runs r WHERE r.id=p.run_id AND git_handoff(r,p.project_id,true)
                AND NOT work_on_hold(r)) FOR SHARE OF p,g,j",
    )
    .bind(grant)
    .bind(pr)
    .fetch_optional(db)
    .await
}

async fn attempt(app: &App, id: Uuid) {
    let slot = slot(id);
    let _guard = slot.lock().await;
    if let Err(e) = pass(app, id).await {
        eprintln!("Merge: could not finish a pass: {e}");
        let _ = sqlx::query(
            "UPDATE pull_requests SET merge_next_at=least(merge_next_at,now()+$2*interval '1 second')
             WHERE id=$1",
        )
        .bind(id)
        .bind(watch::secs(RETRY))
        .execute(&app.db)
        .await;
    }
}

// ---------------------------------------------------------------- follow-up

#[derive(sqlx::FromRow)]
struct Follow {
    id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    merge_sha: String,
    /// The host's own branch, which goes. Dependabot removes its own.
    branch: Option<String>,
    number: i32,
    repository: String,
    base_sha: Option<String>,
    pr_base: String,
    branch_deleted: bool,
    checkout: Option<String>,
    integration: Option<Uuid>,
    path: String,
    follow_checkout: bool,
    owner: String,
    bound: Option<String>,
    revision: Option<i64>,
    /// PLN's conclusion comes after the merge, so the work is still open.
    unfinished: bool,
}

/// After a merge, by the host or on GitHub, in order and each once: delete the
/// `sf/` branch, fetch
/// the default branch into `refs/subfloor/base/<branch>`, move a clean checkout on
/// the default branch forward, queue the integration check for it.
async fn follow(app: &App, id: Uuid) -> anyhow::Result<()> {
    let Some(f) = sqlx::query_as::<_, Follow>(
        "SELECT m.id,m.project_id,p.run_id,m.merge_sha,p.branch,p.number,p.repository,
            m.base_sha,p.base_sha AS pr_base,m.branch_deleted,m.checkout,m.integration,pj.path,
            pj.follow_checkout,c.owner_login AS owner,g.repository AS bound,g.revision,
            r.status IN ('queued','running') OR (r.status='blocked' AND r.delivery->>'stage'='limited') AS unfinished
         FROM merges m JOIN pull_requests p ON p.id=m.pull_request
         JOIN projects pj ON pj.id=m.project_id
         JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN github_projects g ON g.project_id=m.project_id
         WHERE m.id=$1 AND m.state='merged' AND m.followed_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    else {
        return Ok(());
    };
    let Some(name) = f
        .bound
        .as_deref()
        .filter(|b| b.eq_ignore_ascii_case(&f.repository))
    else {
        return done(
            app,
            &f,
            Some("GitHub connection changed · checkout left as is"),
        )
        .await;
    };
    let repo = Repository {
        db: &app.db,
        project: f.project_id,
        revision: f.revision.unwrap_or(0),
        name,
    };
    if let Some(branch) = f.branch.as_deref().filter(|_| !f.branch_deleted) {
        let gone = repo
            .send(Write::DeleteRef { branch })
            .await
            .is_ok_and(|r| matches!(r.status, 204 | 404 | 422));
        if gone {
            sqlx::query("UPDATE merges SET branch_deleted=true WHERE id=$1")
                .bind(f.id)
                .execute(&app.db)
                .await?;
        }
    }
    let base = match f.base_sha.clone() {
        Some(base) => base,
        None => {
            let fetched = async {
                let default = repo.describe().await?;
                let default = default["default_branch"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let sha = sync::fetch(
                    f.project_id,
                    FsPath::new(&f.path),
                    name,
                    &default,
                    &f.pr_base,
                )
                .await?;
                anyhow::Ok((default, sha))
            }
            .await;
            match fetched {
                Ok((_, sha)) => {
                    sqlx::query("UPDATE merges SET base_sha=$2 WHERE id=$1")
                        .bind(f.id)
                        .bind(&sha)
                        .execute(&app.db)
                        .await?;
                    sha
                }
                Err(e) => {
                    eprintln!("Merge: {}#{} fetch failed: {e}", f.repository, f.number);
                    return later(app, &f, "Couldn't fetch the default branch · retrying").await;
                }
            }
        }
    };
    let checkout = match f.checkout.clone() {
        Some(c) => c,
        None => {
            let default = repo
                .describe()
                .await
                .ok()
                .and_then(|d| d["default_branch"].as_str().map(str::to_owned));
            let outcome = match default {
                Some(default) => crate::runner::follow::follow(
                    FsPath::new(&f.path),
                    &default,
                    &base,
                    f.follow_checkout,
                )
                .await
                .map(|c| c.code())
                .unwrap_or("unavailable"),
                None => return later(app, &f, "Couldn't read the default branch · retrying").await,
            };
            sqlx::query("UPDATE merges SET checkout=$2 WHERE id=$1")
                .bind(f.id)
                .bind(outcome)
                .execute(&app.db)
                .await?;
            outcome.to_owned()
        }
    };
    if !matches!(checkout.as_str(), "updated" | "current") || f.integration.is_some() {
        return done(app, &f, None).await;
    }
    // The check is for the work as it ended, on a machine that is free of it.
    // The end of the work looks here again (`delivery`).
    if f.unfinished {
        sqlx::query(
            "UPDATE merges SET note=$2,next_follow_at=now()+$3*interval '1 second' WHERE id=$1",
        )
        .bind(f.id)
        .bind("Integration check waits for the conclusion")
        .bind(watch::secs(FOLLOW_RETRY))
        .execute(&app.db)
        .await?;
        changed(app, f.project_id);
        return Ok(());
    }
    let head = crate::runner::acceptance::head(&f.path, &f.merge_sha).await;
    // The integration check is for the merge commit itself: a checkout with
    // later commits on top, or a base that moved past the merge, gets none.
    if head.as_ref().is_some_and(|h| h.commit != f.merge_sha) {
        return done(
            app,
            &f,
            Some("Integration check not started · the checkout isn't at the merge commit"),
        )
        .await;
    }
    let Some(commit) = head.map(|h| h.commit) else {
        return done(
            app,
            &f,
            Some("Integration check not started · couldn't read the checkout"),
        )
        .await;
    };
    match crate::acceptance::queue_merged(app, f.run_id, &f.owner, &commit, f.number, f.id).await {
        Ok(check) => {
            sqlx::query("UPDATE merges SET integration=$2 WHERE id=$1")
                .bind(f.id)
                .bind(check)
                .execute(&app.db)
                .await?;
            done(app, &f, None).await
        }
        Err(crate::acceptance::NotQueued::Busy) => {
            sqlx::query("UPDATE merges SET note=$2,next_follow_at=now()+$3*interval '1 second' WHERE id=$1")
                .bind(f.id).bind("Integration check waits for earlier work")
                .bind(watch::secs(FOLLOW_RETRY)).execute(&app.db).await?;
            changed(app, f.project_id);
            Ok(())
        }
        Err(crate::acceptance::NotQueued::Blocked(reason)) => {
            let note = format!("Integration check not started · {}", line(&reason, 160));
            done(app, &f, Some(&note)).await
        }
    }
}

async fn done(app: &App, f: &Follow, note: Option<&str>) -> anyhow::Result<()> {
    sqlx::query("UPDATE merges SET followed_at=now(),next_follow_at=NULL,note=$2 WHERE id=$1")
        .bind(f.id)
        .bind(note)
        .execute(&app.db)
        .await?;
    crate::worktrees::wake();
    changed(app, f.project_id);
    Ok(())
}

/// Try a follow-up step again later; after a few tries keep its note.
async fn later(app: &App, f: &Follow, note: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE merges SET note=$2,
            followed_at=CASE WHEN tried>$4 THEN now() END,
            next_follow_at=CASE WHEN tried>$4 THEN NULL ELSE now()+$3*interval '1 second' END
         FROM (SELECT m.id AS merge,extract(epoch FROM now()-greatest(m.merged_at,r.finished_at)) AS tried
             FROM merges m JOIN pull_requests p ON p.id=m.pull_request JOIN runs r ON r.id=p.run_id) t
         WHERE id=$1 AND merge=id",
    )
    .bind(f.id)
    .bind(note)
    .bind(watch::secs(FOLLOW_RETRY))
    .bind(watch::secs(FOLLOW_RETRY) * f64::from(FOLLOW_TRIES))
    .execute(&app.db)
    .await?;
    changed(app, f.project_id);
    Ok(())
}

// ---------------------------------------------------------------- worker

pub(crate) async fn worker(app: App, stop: tokio::sync::watch::Receiver<bool>) {
    // A restart picks up merges in flight, granted pull requests and
    // unfinished follow-ups at once.
    let resumed = async {
        sqlx::query(
            "UPDATE pull_requests p SET merge_next_at=now()
             WHERE EXISTS(SELECT FROM merges m WHERE m.pull_request=p.id AND m.state='merging')
                OR (p.state='open' AND NOT EXISTS(SELECT FROM merges m WHERE m.pull_request=p.id)
                    AND EXISTS(SELECT FROM merge_word(p)))",
        )
        .execute(&app.db)
        .await?;
        sqlx::query(
            "UPDATE merges SET next_follow_at=now() WHERE state='merged' AND followed_at IS NULL",
        )
        .execute(&app.db)
        .await
    };
    if let Err(e) = resumed.await {
        eprintln!("Merge: could not resume: {e}");
    }
    run_loop(
        &app,
        stop,
        On {
            name: "Merge",
            hears: &[],
            wake: Some(&WAKE),
        },
        (),
        |app, stop, ()| Box::pin(async move { Ok(watch::due_in(tick(app, stop).await?, TICK)) }),
    )
    .await;
}

/// Passes and follow-ups that are due. Returns seconds until the next one.
async fn tick(app: &App, stop: &tokio::sync::watch::Receiver<bool>) -> sqlx::Result<f64> {
    // The secret check compares with the vault's values.
    if crate::vault::closed().await {
        return Ok(f64::MAX);
    }
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM pull_requests WHERE merge_next_at<=now() ORDER BY merge_next_at LIMIT 16",
    )
    .fetch_all(&app.db)
    .await?;
    for id in due {
        if *stop.borrow() {
            break;
        }
        sqlx::query(
            "UPDATE pull_requests SET merge_next_at=NULL WHERE id=$1 AND merge_next_at<=now()",
        )
        .bind(id)
        .execute(&app.db)
        .await?;
        attempt(app, id).await;
    }
    let follows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM merges WHERE followed_at IS NULL AND state='merged' AND next_follow_at<=now()
         ORDER BY next_follow_at LIMIT 4",
    )
    .fetch_all(&app.db)
    .await?;
    for id in follows {
        if *stop.borrow() {
            break;
        }
        sqlx::query("UPDATE merges SET next_follow_at=NULL WHERE id=$1")
            .bind(id)
            .execute(&app.db)
            .await?;
        if let Err(e) = follow(app, id).await {
            eprintln!("Merge: follow-up paused: {e}");
            let _ = sqlx::query(
                "UPDATE merges SET next_follow_at=now()+$2*interval '1 second' WHERE id=$1",
            )
            .bind(id)
            .bind(watch::secs(FOLLOW_RETRY))
            .execute(&app.db)
            .await;
        }
    }
    let next: Option<f64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM least(
            (SELECT min(merge_next_at) FROM pull_requests WHERE merge_next_at IS NOT NULL),
            (SELECT min(next_follow_at) FROM merges WHERE followed_at IS NULL))-now())::float8",
    )
    .fetch_one(&app.db)
    .await?;
    Ok(next.unwrap_or(f64::MAX))
}

/// Pull requests whose merge waits on the person: their word, or approval on GitHub. For
/// Check in, for the people who may merge them.
pub(crate) async fn waiting_on(db: &PgPool, login: &str) -> sqlx::Result<Value> {
    sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(jsonb_build_object('run_id',p.run_id,'project_id',p.project_id,
                'project_name',pj.name,'number',p.number,'repository',p.repository,
                'url','https://github.com/'||p.repository||'/pull/'||p.number,
                'conversation_id',c.id,'since',run_ms(coalesce(p.merge_checked_at,r.finished_at,p.updated_at)))
                ||CASE WHEN p.merge_wait IN ('approval','blocked') THEN jsonb_build_object('wait',p.merge_wait)
                  ELSE jsonb_build_object('wait','yours','why',CASE WHEN p.merge_wait IN ('overlaps','answered') THEN p.merge_wait END) END
                ORDER BY coalesce(p.merge_checked_at,r.finished_at,p.updated_at) DESC),'[]')
         FROM pull_requests p JOIN projects pj ON pj.id=p.project_id
         JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE p.run_id IN (SELECT run_id FROM waiting_you WHERE login=$1 AND kind='merge') AND p.state='open'",
    )
    .bind(login)
    .fetch_one(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_members_who_own_the_work_or_administer_it_may_merge() {
        assert!(may_merge(Some("admin"), "admin@x", "owner@x"));
        assert!(may_merge(Some("user"), "owner@x", "owner@x"));
        assert!(!may_merge(Some("user"), "other@x", "owner@x"));
        assert!(!may_merge(None, "owner@x", "owner@x"));
        assert!(!may_merge(None, "admin@x", "owner@x"));
    }

    #[test]
    fn ci_follows_the_project_policy() {
        assert_eq!(ci_gate("off", None), Ok("off"));
        assert_eq!(ci_gate("off", Some("red")), Ok("off"));
        assert_eq!(ci_gate("off", Some("pending")), Ok("off"));
        assert_eq!(ci_gate("advisory", Some("red")), Ok("advisory_red"));
        assert_eq!(ci_gate("advisory", Some("none")), Ok("none"));
        assert_eq!(
            ci_gate("advisory", Some("pending")),
            Err(Wait::ChecksRunning)
        );
        assert_eq!(ci_gate("advisory", None), Err(Wait::ChecksRunning));
        assert_eq!(ci_gate("required", Some("green")), Ok("green"));
        assert_eq!(ci_gate("required", Some("red")), Err(Wait::ChecksFailed));
        assert_eq!(ci_gate("required", Some("none")), Err(Wait::ChecksRunning));
        assert_eq!(ci_gate("required", None), Err(Wait::ChecksRunning));
        // A sprint's own merges do not run ahead of what GitHub runs.
        assert_eq!(ci_gate("settled", Some("green")), Ok("green"));
        assert_eq!(ci_gate("settled", Some("none")), Ok("none"));
        assert_eq!(ci_gate("settled", Some("red")), Err(Wait::ChecksFailed));
        for running in [None, Some("pending"), Some("unknown")] {
            assert_eq!(ci_gate("settled", running), Err(Wait::ChecksRunning));
        }
    }

    #[test]
    fn mergeable_states_wait_or_go() {
        for go in ["clean", "unstable", "has_hooks", "draft"] {
            assert_eq!(mergeable_gate(Some(go)), Ok(()), "{go}");
        }
        assert_eq!(mergeable_gate(Some("blocked")), Err(Wait::Blocked));
        assert_eq!(mergeable_gate(Some("dirty")), Err(Wait::Conflicted));
        assert_eq!(mergeable_gate(Some("behind")), Err(Wait::Behind));
        assert_eq!(mergeable_gate(Some("unknown")), Err(Wait::Github));
        assert_eq!(mergeable_gate(None), Err(Wait::Github));
    }

    #[test]
    fn refusals_say_what_they_wait_on() {
        assert_eq!(
            refusal(409, "Head branch was modified."),
            (Wait::HeadMoved, None)
        );
        assert_eq!(
            refusal(
                405,
                "At least 1 approving review is required by reviewers with write access."
            ),
            (Wait::Approval, None)
        );
        assert_eq!(
            refusal(
                405,
                "Repository rule violations found\n\nCommits must have verified signatures.\n"
            ),
            (
                Wait::Rule,
                Some("Commits must have verified signatures.".into())
            )
        );
        assert_eq!(
            refusal(405, "Required status check \"build\" is expected."),
            (
                Wait::Rule,
                Some("Required status check \"build\" is expected.".into())
            )
        );
        assert_eq!(
            refusal(422, "Validation\u{7} Failed"),
            (Wait::Refused, Some("Validation Failed".into()))
        );
        let (w, reason) = refusal(405, &"x".repeat(500));
        assert_eq!(w, Wait::Refused);
        assert!(reason.unwrap().chars().count() <= 161);
    }

    #[test]
    fn the_squash_subject_is_the_title_on_one_line() {
        assert_eq!(subject("Fix add\n\nmore", 7), "Fix add more (#7)");
        assert_eq!(subject("  ", 7), "Merge pull request #7");
        assert!(subject(&"é".repeat(300), 7).ends_with("… (#7)"));
    }

    #[test]
    fn only_the_host_pull_request_is_read() {
        let pr = json!({"number": 7, "state": "open", "merged": false, "draft": true,
            "node_id": "PR_x", "title": "t", "mergeable_state": "clean",
            "head": {"ref": "sf/b1-x", "sha": "c".repeat(40), "repo": {"full_name": "Example/Calc"}},
            "base": {"repo": {"full_name": "example/calc"}}});
        let f = fresh(&pr, "example/calc", 7, "sf/b1-x").unwrap();
        assert_eq!((f.state, f.draft, f.node.as_str()), ("open", true, "PR_x"));
        assert!(fresh(&pr, "example/calc", 8, "sf/b1-x").is_none());
        assert!(fresh(&pr, "example/calc", 7, "sf/b1-y").is_none());
        assert!(fresh(&pr, "other/calc", 7, "sf/b1-x").is_none());
        let mut merged = pr.clone();
        merged["state"] = json!("closed");
        merged["merged"] = json!(true);
        merged["merge_commit_sha"] = json!("d".repeat(40));
        let f = fresh(&merged, "example/calc", 7, "sf/b1-x").unwrap();
        assert_eq!(
            (f.state, f.merge_sha.as_deref()),
            ("merged", Some("d".repeat(40).as_str()))
        );
        let mut odd = pr;
        odd["state"] = json!("open");
        odd["merged"] = json!(true);
        assert!(fresh(&odd, "example/calc", 7, "sf/b1-x").is_none());
    }

    #[test]
    fn paused_wait_says_paused_without_retrying_on_a_timer() {
        assert_eq!(Wait::Paused.code(), "paused");
        assert!(!Wait::Paused.retries());
    }

    fn merge_plan() -> Value {
        json!({
            "stage":"merging","parallel":false,"agreed":true,
            "planner":{"provider":"claude","model":null,"effort":null},
            "reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","rounds":[{
                "developer":{"provider":"codex","model":null,"effort":null},
                "base":"b","tree":"a".repeat(40),"has_patch":true,"binary_omitted":false,
                "check":"passed","verification":"V",
                "verdict":"approved","evidence":"Adds both inputs.","gaps":"","findings":[],
                "reviewer":{"provider":"codex","model":null,"effort":null}
            }]
        })
    }

    async fn seal(db: &sqlx::PgPool, run: Uuid) {
        sqlx::query("UPDATE runs AS r SET review_fingerprint=reviewed_version(r) WHERE r.id=$1")
            .bind(run)
            .execute(db)
            .await
            .unwrap();
        let handoff: bool = sqlx::query_scalar(
            "SELECT git_handoff(r,c.project_id,true) FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1",
        )
        .bind(run)
        .fetch_one(db)
        .await
        .unwrap();
        assert!(handoff, "test run {run} must have an approved handoff");
    }

    async fn seed_approved_pr(
        db: &sqlx::PgPool,
        kind: &str,
        number: i32,
        sprint_grant: bool,
    ) -> (Uuid, Uuid, Uuid) {
        let project: Uuid = sqlx::query_scalar("SELECT id FROM projects WHERE name='Example'")
            .fetch_one(db)
            .await
            .unwrap();
        let chat: Uuid = sqlx::query_scalar(
            "INSERT INTO conversations(project_id,owner_login,title,role)
             VALUES($1,'example-owner',$2,'DEV') RETURNING id",
        )
        .bind(project)
        .bind(format!("Example {number}"))
        .fetch_one(db)
        .await
        .unwrap();
        let tree = "a".repeat(40);
        let run: Uuid = sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
                named_checks,packs,pack_versions,revit_year,status,delivery,verification,diff)
             SELECT $1,$3,'Example',p.dev,p.verify,p.machine_id,p.environment_revision,
                e.named_checks,e.packs,e.pack_versions,e.revit_year,'running',$4,'V','diff'
             FROM projects p JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
             WHERE p.id=$2 RETURNING id",
        )
        .bind(chat)
        .bind(project)
        .bind(kind)
        .bind(sqlx::types::Json(merge_plan()))
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO model_usage(run_id,step,route) VALUES($1,'review','{\"provider\":\"codex\"}')",
        )
        .bind(run)
        .execute(db)
        .await
        .unwrap();
        seal(db, run).await;
        let pr: Uuid = sqlx::query_scalar(
            "INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,
                pushed_tree,approved_tree,state,draft,opened_by)
             VALUES($1,$2,'example/repo',$3,$4,$5,$6,$7,$7,'open',false,'example-owner') RETURNING id",
        )
        .bind(project)
        .bind(run)
        .bind(number)
        .bind(format!("sf/b{number}-pause"))
        .bind("b".repeat(40))
        .bind("c".repeat(40))
        .bind(&tree)
        .fetch_one(db)
        .await
        .unwrap();
        let grant: Uuid = if sprint_grant {
            sqlx::query_scalar(
                "INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via)
                 VALUES($1,'sprint',$2,'example/repo','example-owner','launch') RETURNING id",
            )
            .bind(project)
            .bind(run)
            .fetch_one(db)
            .await
            .unwrap()
        } else {
            sqlx::query_scalar(
                "INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via)
                 VALUES($1,'pr',$2,'example/repo','example-owner','button') RETURNING id",
            )
            .bind(project)
            .bind(pr)
            .fetch_one(db)
            .await
            .unwrap()
        };
        (run, pr, grant)
    }

    async fn set_hold(app: &App, run: Uuid, paused: bool, unit: Option<i32>) {
        let _ = crate::delivery::manage::set_hold(
            State(app.clone()),
            Extension(Operator("example-owner".to_owned())),
            Path(run),
            Json(serde_json::from_value(json!({"paused": paused, "unit": unit})).unwrap()),
        )
        .await
        .unwrap();
    }

    async fn set_sprint_merges(app: &App, run: Uuid, allow: bool) -> Value {
        sprint_set(
            State(app.clone()),
            Extension(Operator("example-owner".to_owned())),
            Path(run),
            Json(Allow { allow }),
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn merge_pause_holds_allowed_merge_until_resume_and_pause_merges_is_separate()
    -> anyhow::Result<()> {
        use crate::test_db::Cluster;
        let Some(cluster) = Cluster::start() else {
            eprintln!("merge pause test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql(
            "INSERT INTO operators(login) VALUES('example-owner');
             INSERT INTO projects(path,name,mode,dev,verify,merge_deploys) VALUES('/home/example/p','Example','small','Local','true',false);
             INSERT INTO project_environments(project_id,machine_id,verify) SELECT id,machine_id,verify FROM projects;
             INSERT INTO members(project_id,login,role) SELECT id,'example-owner','admin' FROM projects;
             INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'example-owner','Example','DEV' FROM projects;
             INSERT INTO github_projects(project_id,revision,repository,ci,required) SELECT id,1,'example/repo','off','[]' FROM projects;",
        )
        .execute(&db)
        .await?;
        let app = crate::test_db::app(db.clone());
        let mut conn = db.acquire().await?;

        // A granted, merge-ready pull request: the final check lets it start.
        let (run, pr, grant) = seed_approved_pr(&db, "sprint", 7, true).await;
        assert_eq!(still_granted(&mut *conn, grant, pr).await?, Some(grant));
        assert!(!load(&db, pr).await?.unwrap().on_hold);

        // Pause work through the endpoint: the merge pass's hold condition and
        // the final check both hold it, while the grant stays live and unsent.
        sqlx::query("UPDATE pull_requests SET merge_next_at=NULL WHERE id=$1")
            .bind(pr)
            .execute(&db)
            .await?;
        set_hold(&app, run, true, None).await;
        let (held, due): (bool, bool) = sqlx::query_as(
            "SELECT r.on_hold,p.merge_next_at IS NOT NULL FROM runs r JOIN pull_requests p ON p.run_id=r.id WHERE p.id=$1",
        )
        .bind(pr)
        .fetch_one(&db)
        .await?;
        assert!(held && due);
        let row = load(&db, pr).await?.unwrap();
        assert!(row.on_hold && row.approved);
        assert_eq!(still_granted(&mut *conn, grant, pr).await?, None);
        assert_eq!(grants(&db, &row).await?.len(), 1);
        wait(&app, &row, Some(Wait::Paused), None).await?;
        let paused = view(&db, pr, "example-owner").await?;
        assert_eq!(paused["wait"], json!("paused"));
        assert_eq!(paused["grant"]["id"], json!(grant));
        assert_eq!(paused["merge"], Value::Null);

        // Resume work through the endpoint: same grant, merge can go on itself.
        set_hold(&app, run, false, None).await;
        assert!(!load(&db, pr).await?.unwrap().on_hold);
        assert_eq!(still_granted(&mut *conn, grant, pr).await?, Some(grant));

        // Pause merges is separate: it revokes the grant even while not paused,
        // and Resume work does not give it back.
        assert_eq!(
            set_sprint_merges(&app, run, false).await["allowed"],
            json!(false)
        );
        assert_eq!(still_granted(&mut *conn, grant, pr).await?, None);
        set_hold(&app, run, false, None).await;
        assert_eq!(still_granted(&mut *conn, grant, pr).await?, None);
        assert!(
            grants(&db, &load(&db, pr).await?.unwrap())
                .await?
                .is_empty()
        );
        assert_eq!(
            set_sprint_merges(&app, run, true).await["allowed"],
            json!(true)
        );
        let restored: Uuid = sqlx::query_scalar(
            "SELECT g.id FROM pull_requests p CROSS JOIN LATERAL merge_word(p) g WHERE p.id=$1",
        )
        .bind(pr)
        .fetch_one(&db)
        .await?;
        assert_ne!(restored, grant);
        assert_eq!(
            still_granted(&mut *conn, restored, pr).await?,
            Some(restored)
        );

        // Its sprint's pause and one unit's pause both hold a unit's merge.
        let project: Uuid = sqlx::query_scalar("SELECT id FROM projects WHERE name='Example'")
            .fetch_one(&db)
            .await?;
        let parent_chat: Uuid = sqlx::query_scalar(
            "INSERT INTO conversations(project_id,owner_login,title,role)
             VALUES($1,'example-owner','Example parent','DEV') RETURNING id",
        )
        .bind(project)
        .fetch_one(&db)
        .await?;
        let parent: Uuid = sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
             SELECT $2,'sprint','Example',p.dev,p.verify,'running',$1
             FROM projects p WHERE p.id=$3 RETURNING id",
        )
        .bind(sqlx::types::Json(
            json!({"stage":"development","parallel":true}),
        ))
        .bind(parent_chat)
        .bind(project)
        .fetch_one(&db)
        .await?;
        let item: i64 = sqlx::query_scalar(
            "INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id)
             VALUES($1,1,1,'Unit','Build','build',$2) RETURNING id",
        )
        .bind(parent)
        .bind(parent_chat)
        .fetch_one(&db)
        .await?;
        let (unit_run, unit_pr, unit_grant) = seed_approved_pr(&db, "build", 8, false).await;
        sqlx::query(
            "UPDATE runs SET sprint_run=$1,sprint_item=$2,sprint_launched=true WHERE id=$3",
        )
        .bind(parent)
        .bind(item)
        .bind(unit_run)
        .execute(&db)
        .await?;
        sqlx::query("UPDATE work_items SET unit_run=$1 WHERE id=$2")
            .bind(unit_run)
            .bind(item)
            .execute(&db)
            .await?;
        seal(&db, unit_run).await;
        assert_eq!(
            still_granted(&mut *conn, unit_grant, unit_pr).await?,
            Some(unit_grant)
        );

        // The sprint envelope's own pause holds the unit's merge.
        set_hold(&app, parent, true, None).await;
        assert!(load(&db, unit_pr).await?.unwrap().on_hold);
        assert_eq!(still_granted(&mut *conn, unit_grant, unit_pr).await?, None);
        set_hold(&app, parent, false, None).await;
        assert!(!load(&db, unit_pr).await?.unwrap().on_hold);
        assert_eq!(
            still_granted(&mut *conn, unit_grant, unit_pr).await?,
            Some(unit_grant)
        );

        // One unit's pause holds its merge and wakes its pull request's pass.
        sqlx::query("UPDATE pull_requests SET merge_next_at=NULL WHERE id=$1")
            .bind(unit_pr)
            .execute(&db)
            .await?;
        set_hold(&app, parent, true, Some(1)).await;
        assert!(load(&db, unit_pr).await?.unwrap().on_hold);
        assert_eq!(still_granted(&mut *conn, unit_grant, unit_pr).await?, None);
        let next_due: bool =
            sqlx::query_scalar("SELECT merge_next_at IS NOT NULL FROM pull_requests WHERE id=$1")
                .bind(unit_pr)
                .fetch_one(&db)
                .await?;
        assert!(next_due);
        set_hold(&app, parent, false, Some(1)).await;
        assert!(!load(&db, unit_pr).await?.unwrap().on_hold);
        assert_eq!(
            still_granted(&mut *conn, unit_grant, unit_pr).await?,
            Some(unit_grant)
        );

        // Waiting exposes the current reason even when the wait code stays the same.
        let (_, pr, grant) = seed_approved_pr(&db, "build", 9, false).await;
        let row = load(&db, pr).await?.unwrap();
        wait_for_github(&app, &row, "Could not fetch\n the default branch.").await?;
        assert_eq!(
            view(&db, pr, "example-owner").await?["reason"],
            "Could not fetch the default branch."
        );
        wait_for_github(&app, &row, "Unlock the vault to check for secrets.").await?;
        assert_eq!(
            view(&db, pr, "example-owner").await?["reason"],
            "Unlock the vault to check for secrets."
        );

        // Clicking Merge again brings the existing grant's next attempt forward.
        sqlx::query("UPDATE pull_requests SET merge_next_at=now()+interval '1 hour' WHERE id=$1")
            .bind(pr)
            .execute(&db)
            .await?;
        let response = give(&app, "example-owner", project, 9, "button", None)
            .await
            .unwrap();
        assert_eq!(response["merge"]["grant"]["id"], json!(grant));
        let due: bool =
            sqlx::query_scalar("SELECT merge_next_at<=now() FROM pull_requests WHERE id=$1")
                .bind(pr)
                .fetch_one(&db)
                .await?;
        assert!(due);
        Ok(())
    }
}
