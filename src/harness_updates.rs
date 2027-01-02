//! The scheduler's update loop owns native updates. An update of one CLI waits
//! only for that CLI's turns (`harness_busy`, migration 0067, and the CLI's
//! lock in `scheduler::cli`). A request spans the host, never a project, and
//! the HTTP caller cannot supply a command or a path.
mod native;

use crate::{
    Api, App,
    auth::{LOCAL, LocalConnection},
    bad, conflict, denied,
    loops::{AGAIN, REST},
    scheduler::LOOK,
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::FromRow;
use std::{env, time::Duration};
use tokio::sync::watch;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new().route("/api/harness-updates", get(status).post(edit))
}

fn opted(key: &str, provider: &str) -> bool {
    let list = env::var(key).unwrap_or_default();
    list.split(',')
        .all(|name| matches!(name, "codex" | "claude"))
        && list.split(',').any(|name| name == provider)
}

fn allowed(provider: &str) -> bool {
    opted("SF_ALLOW_HARNESS_UPDATES", provider)
}

struct Policy {
    allowed: bool,
    startup: bool,
    target: Option<String>,
}
impl Policy {
    fn new(app: &App, provider: &str) -> Self {
        let allowed = allowed(provider);
        let startup = allowed && opted("SF_STARTUP_HARNESS_UPDATES", provider);
        let target = if allowed {
            native::open(&app.cfg, provider)
                .ok()
                .map(|cli| cli.fingerprint)
        } else {
            None
        };
        Self {
            allowed,
            startup,
            target,
        }
    }
    fn revision(&self, revision: Uuid) -> String {
        let mut hash = Sha256::new();
        hash.update(revision.as_bytes());
        hash.update([
            self.allowed as u8,
            self.startup as u8,
            env::var_os("SF_HARNESS_UPDATES_OFFLINE").is_some() as u8,
        ]);
        hash.update(self.target.as_deref().unwrap_or_default());
        format!("{:x}", hash.finalize())
    }
    fn reason(&self) -> Option<&'static str> {
        if !self.allowed {
            Some(
                "Updates are off. Set SF_ALLOW_HARNESS_UPDATES and the absolute CLI path on the host.",
            )
        } else if self.target.is_none() {
            Some(
                "Use the runtime account’s official standalone Linux launcher in ~/.local/bin. Check ownership and permissions or maintain this installation manually.",
            )
        } else {
            None
        }
    }
    fn changed(&self, verified: Option<&str>) -> bool {
        self.allowed && verified.is_some() && self.target.as_deref() != verified
    }
}

#[derive(FromRow)]
struct Receipt {
    provider: String,
    revision: Uuid,
    verified: Option<String>,
    busy: bool,
    paused: bool,
    summary: Value,
}

async fn snapshot(app: &App) -> Api {
    let rows = sqlx::query_as::<_, Receipt>(
        "SELECT h.provider,h.revision,h.verified,w.busy,w.paused,
            to_jsonb(h)-ARRAY['target','verified','last_revision','last_action'] AS summary
         FROM harness_updates h CROSS JOIN harness_work w ORDER BY provider DESC",
    )
    .fetch_all(&app.db)
    .await?;
    let paused = rows.iter().any(|r| r.paused);
    let busy = paused
        || app.harness.try_write().is_err()
        || rows
            .iter()
            .any(|r| r.busy || r.summary["state"] == "running");
    let mut providers = Vec::new();
    for row in rows {
        let policy = Policy::new(app, &row.provider);
        let mut summary = row.summary;
        if policy.changed(row.verified.as_deref()) {
            summary["blocked"] = json!(true);
        }
        summary["revision"] = json!(policy.revision(row.revision));
        summary["allowed"] = json!(policy.allowed);
        summary["startup"] = json!(policy.startup);
        summary["eligible"] = json!(policy.target.is_some());
        summary["reason"] = json!(policy.reason());
        providers.push(summary);
    }
    Ok(Json(
        json!({"busy":busy,"paused":paused,"providers":providers}),
    ))
}

async fn status(
    State(app): State<App>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
) -> Api {
    if !local {
        return Err(denied());
    }
    snapshot(&app).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    provider: String,
    revision: String,
    action: String,
}

#[derive(FromRow)]
struct Current {
    state: String,
    revision: Uuid,
    last_revision: Option<String>,
    last_action: Option<String>,
    blocked: bool,
    verified: Option<String>,
}

async fn edit(
    State(app): State<App>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(req): Json<Request>,
) -> Api {
    if !local {
        return Err(denied());
    }
    change(&app, req).await
}

/// What the owner sees about CLI updates, for DevOps.
pub(crate) async fn summary(app: &App) -> Api {
    snapshot(app).await
}

/// Check or update one CLI for DevOps, which only the owner can ask, from any
/// of their devices. `revision` is the one DevOps was shown.
pub(crate) async fn start(app: &App, provider: &str, revision: &str, action: &str) -> Api {
    change(
        app,
        Request {
            provider: provider.into(),
            revision: revision.into(),
            action: action.into(),
        },
    )
    .await
}

async fn change(app: &App, req: Request) -> Api {
    if !matches!(req.provider.as_str(), "codex" | "claude")
        || !matches!(req.action.as_str(), "update" | "check" | "cancel")
    {
        return Err(bad("Choose a supported CLI and action."));
    }
    let cancel = req.action == "cancel";
    if !cancel && !allowed(&req.provider) {
        return Err(denied());
    }
    let mut tx = app.db.begin().await?;
    let row =
        sqlx::query_as::<_, Current>("SELECT * FROM harness_updates WHERE provider=$1 FOR UPDATE")
            .bind(&req.provider)
            .fetch_one(&mut *tx)
            .await?;
    if row.last_revision.as_ref() == Some(&req.revision)
        && row.last_action.as_ref() == Some(&req.action)
    {
        tx.commit().await?;
        return snapshot(app).await;
    }
    let policy = Policy::new(app, &req.provider);
    if policy.revision(row.revision) != req.revision
        || row.state == "running"
        || (row.state == "requested") != cancel
    {
        return Err(conflict(
            "The installation or request changed. Refresh and review it again.",
        ));
    }
    if !cancel && let Some(reason) = policy.reason() {
        return Err(conflict(reason));
    }
    if (row.blocked || policy.changed(row.verified.as_deref())) && req.action == "update" {
        return Err(conflict(
            "Run Check version to verify this installation first.",
        ));
    }
    sqlx::query(
        "UPDATE harness_updates SET revision=gen_random_uuid(),last_revision=$2,last_action=$3,
        action=CASE WHEN $3='cancel' THEN action ELSE $3 END,automatic=false,target=$4,
        state=CASE WHEN $3='cancel' THEN 'cancelled' ELSE 'requested' END,
        detail=NULL,at=now() WHERE provider=$1",
    )
    .bind(&req.provider)
    .bind(req.revision)
    .bind(req.action)
    .bind(policy.target)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.private_changed_in(
        LOCAL,
        crate::changes::What::about(crate::changes::About::Server),
    );
    snapshot(app).await
}

pub async fn recover(app: &App) -> sqlx::Result<()> {
    // No unattended replay after shutdown, including a request whose host
    // policy may have changed. The operator must explicitly check an unknown outcome.
    sqlx::query("WITH interrupted AS (UPDATE harness_updates SET revision=gen_random_uuid(),at=now(),
        previous=CASE WHEN state='running' THEN version ELSE previous END,
        version=CASE WHEN state<>'running' THEN version END,
        blocked=blocked OR state='running',
        state=CASE WHEN state='running' THEN 'unknown' ELSE 'cancelled' END,
        detail=CASE WHEN state='running' THEN 'The host stopped. Inspect the installation and run Check version.'
                    ELSE 'The host restarted before this request began.' END
        WHERE state IN ('running','requested') RETURNING provider,state,action)
        UPDATE operators SET codex_cache=NULL,codex_checked_at=NULL WHERE codex_cache IS NOT NULL
            AND EXISTS(SELECT FROM interrupted WHERE provider='codex' AND state='unknown' AND action='update')")
        .execute(&app.db).await?;
    for provider in ["codex", "claude"] {
        let policy = Policy::new(app, provider);
        if policy.startup
            && let Some(target) = policy.target
        {
            // Require a previously verified installation. Failures, uncertainty,
            // cancellations and binary replacements all disarm automatic pickup.
            sqlx::query(
                "UPDATE harness_updates SET revision=gen_random_uuid(),action='update',
                automatic=true,target=$2,state='requested',at=now(),detail=NULL
                WHERE provider=$1 AND verified=$2 AND state IN ('changed','unchanged','checked')
                    AND NOT blocked AND at<=now()-interval '24 hours'",
            )
            .bind(provider)
            .bind(target)
            .execute(&app.db)
            .await?;
        }
    }
    Ok(())
}

pub async fn ready(app: &App, provider: &str) -> bool {
    if !matches!(provider, "codex" | "claude") {
        return true;
    }
    let Ok((blocked, verified)) = sqlx::query_as::<_, (bool, Option<String>)>(
        "SELECT blocked,verified FROM harness_updates WHERE provider=$1",
    )
    .bind(provider)
    .fetch_one(&app.db)
    .await
    else {
        return false;
    };
    !blocked && !Policy::new(app, provider).changed(verified.as_deref())
}

#[derive(FromRow)]
struct Task {
    provider: String,
    action: String,
    target: String,
    blocked: bool,
    version: Option<String>,
}

async fn claim(app: &App, provider: &str) -> sqlx::Result<Option<Task>> {
    let mut tx = app.db.begin().await?;
    // Only on explicit requests. Let in-flight submissions finish first,
    // then reserve the worker before another queue write can commit.
    sqlx::query("LOCK TABLE runs,background_jobs IN SHARE MODE")
        .execute(&mut *tx)
        .await?;
    let paused: bool =
        sqlx::query_scalar("SELECT paused FROM machine_maintenance WHERE machine_id=$1 FOR SHARE")
            .bind(crate::environments::HERE)
            .fetch_one(&mut *tx)
            .await?;
    if paused {
        return Ok(None);
    }
    let task = sqlx::query_as::<_, Task>(
        "SELECT * FROM harness_updates
        WHERE provider=$1 AND state='requested' AND NOT harness_busy(provider) FOR UPDATE",
    )
    .bind(provider)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(t) = &task {
        sqlx::query(
            "UPDATE harness_updates SET state='running',at=now(),blocked=true,
            revision=gen_random_uuid() WHERE provider=$1",
        )
        .bind(&t.provider)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(task)
}

struct Outcome {
    state: &'static str,
    detail: Option<&'static str>,
    before: Option<String>,
    observed: Option<native::Install>,
    blocked: bool,
}
impl Outcome {
    fn failure(detail: &'static str, blocked: bool) -> Self {
        Self {
            state: "failed",
            detail: Some(detail),
            before: None,
            observed: None,
            blocked,
        }
    }
    fn unknown(before: Option<String>) -> Self {
        Self {
            state: "unknown",
            detail: Some("Could not verify the installation. Inspect it and run Check version."),
            before,
            observed: None,
            blocked: true,
        }
    }
}

async fn execute(app: &App, t: &Task) -> Outcome {
    let open = || native::open(&app.cfg, &t.provider).ok();
    let matches = || open().filter(|cli| cli.fingerprint == t.target);
    let stale = || {
        Outcome::failure(
            "The installation changed. Review it and run Check version.",
            true,
        )
    };
    let Some(cli) = matches() else { return stale() };
    let Ok(_lock) = cli.reserve() else {
        return Outcome::failure(
            "Close external CLI sessions and other updaters before retrying.",
            t.blocked,
        );
    };
    if cli.check().await.is_err() {
        return Outcome::failure(
            "Could not confirm the native version, update command or required features. Check Bubblewrap and the installation.",
            true,
        );
    }
    if matches().is_none() {
        return stale();
    }
    if t.action == "check" {
        return Outcome {
            state: "checked",
            detail: None,
            before: t.version.clone(),
            observed: Some(cli),
            blocked: false,
        };
    }
    let result = cli.update().await;
    let before = Some(cli.version);
    let Ok(success) = result else {
        return Outcome::unknown(before);
    };
    let Some(after) = open() else {
        return Outcome::unknown(before);
    };
    if after.check().await.is_err()
        || !open().is_some_and(|new| new.fingerprint == after.fingerprint)
    {
        return Outcome::unknown(before);
    }
    let changed = before.as_ref() != Some(&after.version);
    let (state, detail) = if !success {
        (
            "failed",
            Some(
                "The native updater failed. Inspect the installation before requesting another update.",
            ),
        )
    } else if changed {
        (
            "changed",
            Some("Check Connections and refresh available models before your next assignment."),
        )
    } else {
        ("unchanged", None)
    };
    Outcome {
        state,
        detail,
        before,
        observed: Some(after),
        blocked: false,
    }
}

// Claude Code updates itself in the background. When it replaces its binary
// after a verified check, ask for the same version and capability check an
// operator would, once the host is idle, instead of leaving assignments
// suspended until someone clicks. A failed or interrupted check stays put for
// the operator. Only a busy installation (open external sessions) is retried,
// at most every 5 minutes. Codex changes only through a host-requested update
// or a deliberate operator action, so a changed Codex still waits for a person.
async fn recheck(app: &App) -> sqlx::Result<()> {
    for provider in ["claude"] {
        let Some(target) = Policy::new(app, provider).target else {
            continue;
        };
        sqlx::query(
            "UPDATE harness_updates SET revision=gen_random_uuid(),action='check',automatic=true,
            target=$2,state='requested',at=now(),detail=NULL
            WHERE provider=$1 AND verified<>$2 AND NOT blocked AND (
                state IN ('checked','changed','unchanged')
                OR (state='failed' AND automatic AND action='check' AND at<=now()-interval '5 minutes'))",
        )
        .bind(provider)
        .bind(target)
        .execute(&app.db)
        .await?;
    }
    Ok(())
}

/// What tells one installation of this CLI from another, without running it.
pub fn installed(app: &App, provider: &str) -> Option<String> {
    Policy::new(app, provider).target
}

/// Run what is asked for. How long until the next look.
pub async fn idle(app: &App, stop: &mut watch::Receiver<bool>) -> sqlx::Result<Duration> {
    if *stop.borrow() || !(allowed("codex") || allowed("claude")) {
        return Ok(REST);
    }
    recheck(app).await?;
    let expired = sqlx::query(
        "UPDATE harness_updates SET state='failed',
            detail='The update stopped waiting for running work.'
         WHERE state='requested' AND NOT (automatic AND action='check')
           AND at<=now()-$1*interval '1 second'",
    )
    .bind(crate::github::watch::secs(crate::standstill::UPDATE_HOLD))
    .execute(&app.db)
    .await?;
    if expired.rows_affected() != 0 {
        app.private_changed_in(
            LOCAL,
            crate::changes::What::about(crate::changes::About::Server),
        );
        crate::scheduler::wake();
    }
    let requested: Vec<String> = sqlx::query_scalar(
        "SELECT provider FROM harness_updates WHERE state='requested' ORDER BY at,provider",
    )
    .fetch_all(&app.db)
    .await?;
    if requested.is_empty() {
        return Ok(REST);
    }
    let Ok(_permit) = app.harness.try_write() else {
        return Ok(LOOK);
    };
    // The first requested CLI with no call in flight and no turn queued or running.
    let mut claimed = None;
    for provider in requested {
        let Ok(cli) = crate::scheduler::cli(&provider).try_write() else {
            continue;
        };
        if let Some(task) = claim(app, &provider).await? {
            claimed = Some((task, cli));
            break;
        }
    }
    let Some((task, _cli)) = claimed else {
        return Ok(LOOK);
    };
    app.private_changed_in(
        LOCAL,
        crate::changes::What::about(crate::changes::About::Server),
    );
    let outcome = tokio::select! {
        biased;
        _=stop.changed()=>Outcome::unknown(None),
        result=execute(app,&task)=>result,
    };
    let mut tx = app.db.begin().await?;
    let version = outcome.observed.as_ref().map(|cli| &cli.version);
    // Keep saved model choices and rate windows. Invalidate only discovery
    // for a changed release or an update with an uncertain result.
    if task.provider == "codex"
        && ((version.is_some() && outcome.before.is_some() && version != outcome.before.as_ref())
            || (task.action == "update" && outcome.state == "unknown")
            || (version.is_some() && task.version.is_some() && version != task.version.as_ref()))
    {
        sqlx::query("UPDATE operators SET codex_cache=NULL,codex_checked_at=NULL WHERE codex_cache IS NOT NULL")
            .execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE harness_updates SET state=$2,detail=$3,previous=$4,version=$5,
        verified=coalesce($6,verified),blocked=$7,revision=gen_random_uuid(),at=now() WHERE provider=$1")
        .bind(&task.provider).bind(outcome.state).bind(outcome.detail).bind(outcome.before).bind(version)
        .bind(outcome.observed.as_ref().map(|cli|&cli.fingerprint)).bind(outcome.blocked).execute(&mut *tx).await?;
    tx.commit().await?;
    app.private_changed_in(
        LOCAL,
        crate::changes::What::about(crate::changes::About::Server),
    );
    Ok(AGAIN)
}
