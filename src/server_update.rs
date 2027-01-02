//! In-app updates of this server. A daily check (and Check now) learns
//! whether a newer version exists; the owner starts the update, now or when
//! idle; `scripts/subfloor update` does the whole job as a detached child that
//! outlives this server, and the next server reads its result from a state
//! file. Nothing from the browser is executed or interpolated: the only
//! inputs are the action words below. Every message is fixed text.
pub(crate) mod install;
pub(crate) mod release;
pub(crate) mod version;

use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
    loops::{On, run_loop},
    runner::kept,
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::get,
};
use install::{Install, Kind};
use release::Pick;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, watch};
use version::Release;

pub fn routes() -> Router<App> {
    Router::new().route("/api/server-update", get(status).post(act))
}

// ---------- Fixed messages ----------

pub const AVAILABLE: &str =
    "Updating restarts the server. Running work must finish first, or choose Update when idle.";
pub const BUSY: &str = "Work is running. Choose Update when idle, or update after it finishes.";
pub const IN_PROGRESS: &str = "An update is already in progress.";
pub const NOTHING: &str = "No newer version is available. Check again first.";
pub const NOT_WAITING: &str = "No update is waiting.";
pub const UNSUPPORTED: &str = "This server was not started from an install that can update itself.";
pub const NOT_STARTED: &str = "The update could not be started. Nothing changed.";

fn problem_message(code: &str) -> &'static str {
    match code {
        "invalid" => "The release list could not be read. The installed version keeps working.",
        "platform" => "A newer release has no download for this platform.",
        "branch" => {
            "This checkout has no remote to get a release from, so it cannot update itself."
        }
        "diverged" => {
            "This checkout has commits of its own, so it cannot update itself. Update it with Git."
        }
        _ => "Updates could not be checked. The installed version keeps working.",
    }
}

/// What the updater may report when it finishes. Anything else is `failed`.
const OUTCOMES: [(&str, &str); 16] = [
    ("updated", ""),
    ("current", "Already up to date. Nothing changed."),
    ("cancelled", "The update was cancelled. Nothing changed."),
    (
        "busy",
        "Work was running, so the update did not start. Nothing changed.",
    ),
    (
        "dirty",
        "The checkout has local changes, so it was not updated. Nothing changed.",
    ),
    (
        "diverged",
        "The checkout has commits of its own, so it was not updated. Nothing changed.",
    ),
    (
        "branch",
        "The checkout has no remote to get a release from. Nothing changed.",
    ),
    (
        "checksum",
        "The download did not match its checksum. Nothing changed.",
    ),
    (
        "invalid",
        "The release could not be verified. Nothing changed.",
    ),
    (
        "unreachable",
        "The release could not be downloaded. Nothing changed.",
    ),
    ("platform", "No release for this platform. Nothing changed."),
    (
        "database",
        "The database could not be backed up, so the update did not start. Nothing changed.",
    ),
    (
        "build",
        "The new version did not build. The previous version keeps running.",
    ),
    (
        "undone",
        "The new version did not start, so the update was undone. The previous version is running.",
    ),
    (
        "other",
        "Another Subfloor install is on this computer, so this one was not updated. Nothing changed.",
    ),
    (
        "failed",
        "The update stopped. The previous version is running.",
    ),
];

fn outcome_code(code: &str) -> &'static str {
    OUTCOMES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("failed", |(c, _)| c)
}

fn outcome_message(code: &str, running: &str) -> String {
    match code {
        "updated" => format!("Updated to {running}."),
        _ => OUTCOMES
            .iter()
            .find(|(c, _)| *c == code)
            .map_or(OUTCOMES[15].1, |(_, m)| m)
            .to_owned(),
    }
}

// ---------- The updater's state file ----------

/// `$SF_STATE/update`: the updater's state file, log, database backup and
/// previous build. Private to the server's account.
fn folder(app: &App) -> PathBuf {
    app.cfg.state.join("update")
}

const STATES: [&str; 4] = ["waiting", "preparing", "restarting", "finished"];

#[derive(Debug, Deserialize, PartialEq)]
struct Progress {
    state: String,
    #[serde(default)]
    code: Option<String>,
    pid: u32,
}

fn read_progress(path: &Path) -> Option<Progress> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(4096).read_to_string(&mut text).ok()?;
    parse_progress(&text)
}

fn parse_progress(text: &str) -> Option<Progress> {
    let p: Progress = serde_json::from_str(text).ok()?;
    STATES.contains(&p.state.as_str()).then_some(p)
}

/// The updater still runs: its PID is alive and is the launcher or the
/// update script it becomes. While it becomes that, its command line reads
/// empty or cut off for a moment, so one look never says it is gone.
fn alive(pid: u32) -> bool {
    for look in 0..20 {
        if look > 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            return false;
        };
        if cmd.windows(14).any(|w| w == b"scripts/update")
            || cmd.windows(17).any(|w| w == b"scripts/subfloor\0")
        {
            return true;
        }
    }
    false
}

/// The update in flight, if any. A finished or abandoned run is recorded
/// as the outcome to show until the owner closes it, and its state file is
/// removed.
async fn ingest(app: &App) -> Option<&'static str> {
    // One at a time: two requests that both read the finished run would
    // record it twice, and show an outcome again that was already closed.
    static RECORDING: Mutex<()> = Mutex::const_new(());
    let _one = RECORDING.lock().await;
    let path = folder(app).join("status.json");
    let mut progress = read_progress(&path)?;
    if progress.state != "finished" {
        if alive(progress.pid) {
            return STATES.iter().copied().find(|s| *s == progress.state);
        }
        // It may have recorded its result and exited since that read. It
        // always writes the result first, so this second read is final.
        progress = read_progress(&path)?;
        if progress.state != "finished" && alive(progress.pid) {
            return STATES.iter().copied().find(|s| *s == progress.state);
        }
    }
    let code = match (&progress.state[..], progress.code.as_deref()) {
        ("finished", Some(code)) => outcome_code(code),
        _ => "failed",
    };
    let recorded = sqlx::query(
        "UPDATE server_update SET outcome=$1,outcome_at=now(),outcome_shown=false,
            available=CASE WHEN $1='updated' THEN NULL ELSE available END,
            commits=CASE WHEN $1='updated' THEN NULL ELSE commits END,
            checked_at=CASE WHEN $1='updated' THEN NULL ELSE checked_at END",
    )
    .bind(code)
    .execute(&app.db)
    .await;
    if recorded.is_ok() {
        let _ = std::fs::remove_file(&path);
        app.private_changed_in(
            LOCAL,
            crate::changes::What::about(crate::changes::About::Server),
        );
    }
    None
}

/// An update is waiting for idle (or getting ready after it): the
/// scheduler starts no further step of conducted work until it has gone
/// ahead, so a long sprint gives it a gap between two steps.
pub(crate) fn waiting(app: &App) -> bool {
    read_progress(&folder(app).join("status.json"))
        .is_some_and(|p| matches!(p.state.as_str(), "waiting" | "preparing") && alive(p.pid))
}

pub(crate) fn waiting_for_work(app: &App) -> bool {
    read_progress(&folder(app).join("status.json"))
        .is_some_and(|p| p.state == "waiting" && alive(p.pid))
}

/// An update runs, from its first step to its last: it may still put the
/// database back as it was.
pub(crate) fn in_flight(state: &Path) -> bool {
    let lock = std::fs::File::open(state.join("update/lock"));
    lock.is_ok_and(|lock| lock.try_lock().is_err())
}

/// Delete the database copy of the last update. False while an update runs,
/// which may need it.
pub(crate) fn drop_copy(state: &Path) -> std::io::Result<bool> {
    let folder = state.join("update");
    let lock = std::fs::File::open(folder.join("lock"));
    if lock.as_ref().is_ok_and(|lock| lock.try_lock().is_err()) {
        return Ok(false);
    }
    for name in ["database", "database.new"] {
        match std::fs::remove_dir_all(folder.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(true)
}

/// Remove copies that a failed or cut-off update left beside the newest, which
/// is `previous` with its `database`. Only names the updater itself uses: a
/// backup someone put here stays. Returns the bytes that went.
pub(crate) fn tidy(app: &App) -> std::io::Result<u64> {
    tidy_in(&folder(app))
}

fn tidy_in(folder: &Path) -> std::io::Result<u64> {
    // The updater holds this lock from its start to its end.
    let Ok(lock) = std::fs::File::open(folder.join("lock")) else {
        return Ok(0);
    };
    if lock.try_lock().is_err() {
        return Ok(0);
    }
    let mut freed = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let left = match &*entry.file_name().to_string_lossy() {
            "previous.new" | "previous.tar.new" | "database.part" | "download" => true,
            // Whole, but never swapped in. It goes when there is a later one.
            "database.new" => {
                let made = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
                made(&folder.join("database")) > made(&path)
            }
            _ => false,
        };
        if !left {
            continue;
        }
        freed += kept::size(&path);
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(freed)
}

// ---------- Checks ----------

static CHECKING: Mutex<()> = Mutex::const_new(());

/// The server's account uses the private database the launcher started;
/// only that one is backed up and restored, so only then is updating offered.
fn local_database(app: &App) -> bool {
    std::env::var_os("PGHOST").is_some_and(|h| Path::new(&h) == app.cfg.state.join("pg"))
}

fn supported(app: &App) -> Option<&'static Install> {
    install::detect().filter(|_| local_database(app))
}

/// Ask the release list once. A clone also asks Git what the newest release
/// has that it lacks.
async fn check(app: &App) -> sqlx::Result<()> {
    let _one = CHECKING.lock().await;
    let Some(install) = supported(app) else {
        return Ok(());
    };
    let (problem, available, commits): (Option<&str>, Option<String>, Option<i32>) = match install
        .kind
    {
        Kind::Archive => {
            let list = match crate::components::fetch::Upstream::for_updates() {
                Ok(upstream) => release::releases(&upstream, release::arch()).await,
                Err(_) => Err(crate::components::fetch::Problem::Unreachable),
            };
            match list.map(|l| release::pick(&l, &install.version, None)) {
                Ok(Pick::Newer(v)) => (None, Some(v.to_string()), None),
                Ok(Pick::Platform(_)) => (Some("platform"), None, None),
                Ok(_) => (None, None, None),
                Err(p) => (Some(p.code()), None, None),
            }
        }
        Kind::Clone => match release::clone_update(&install.root, &install.version, None).await {
            Ok((_, Some(t))) => (
                None,
                Some(t.version.to_string()),
                Some(t.commits.min(99_999) as i32),
            ),
            Ok(_) => (None, None, None),
            Err(p) => (Some(p.code()), None, None),
        },
    };
    sqlx::query("UPDATE server_update SET checked_at=now(),problem=$1,available=$2,commits=$3")
        .bind(problem)
        .bind(available)
        .bind(commits)
        .execute(&app.db)
        .await?;
    app.private_changed_in(
        LOCAL,
        crate::changes::What::about(crate::changes::About::Server),
    );
    Ok(())
}

/// Not right after a start (tests and restarts make no network calls), then daily.
const FIRST_CHECK: Duration = Duration::from_secs(600);

pub async fn worker(app: App, stop: watch::Receiver<bool>) {
    let since = Instant::now();
    started();
    let status = folder(&app).join("status.json");
    run_loop(
        &app,
        stop,
        On {
            name: "Updates of this server",
            hears: &[],
            wake: None,
        },
        (status, None::<Instant>),
        |app, _, (status, asked)| {
            Box::pin(async move {
                ingest(app).await;
                // While an update runs, every open page hears its result at once.
                let wait = Duration::from_secs(if status.exists() { 1 } else { 15 });
                if since.elapsed() < FIRST_CHECK
                    || asked.is_some_and(|at| at.elapsed() < FIRST_CHECK)
                {
                    return Ok(wait);
                }
                *asked = Some(Instant::now());
                let due: bool = sqlx::query_scalar(
            "SELECT checked_at IS NULL OR checked_at<now()-interval '24 hours' FROM server_update",
        )
        .fetch_one(&app.db)
        .await?;
                if due {
                    check(app).await?;
                }
                Ok(wait)
            })
        },
    )
    .await;
}

pub async fn recover(app: &App) {
    ingest(app).await;
}

// ---------- Idle ----------

/// No run, check, running step of a sprint or reviewed Build, research run,
/// test-box lease or CLI update is active. A sprint between steps, or one
/// waiting on a person, is idle here (`harness_work`, migration 0070).
pub async fn idle(app: &App) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT NOT ((SELECT busy FROM harness_work)
            OR EXISTS(SELECT FROM research_runs WHERE status IN ('queued','running'))
            OR EXISTS(SELECT FROM box_leases)
            OR EXISTS(SELECT FROM releases WHERE status='running'
                AND NOT coalesce(step='test' AND detail LIKE 'Waiting for%test box%',false))
            OR EXISTS(SELECT FROM harness_updates WHERE state IN ('requested','running')))",
    )
    .fetch_one(&app.db)
    .await
}

// ---------- What the owner sees ----------

#[derive(sqlx::FromRow)]
struct Row {
    /// Epoch seconds: this build's sqlx has no date types.
    checked_at: Option<f64>,
    problem: Option<String>,
    available: Option<String>,
    commits: Option<i32>,
    seen: Option<String>,
    outcome: Option<String>,
    outcome_shown: bool,
}

async fn row(app: &App) -> sqlx::Result<Row> {
    sqlx::query_as(
        "SELECT extract(epoch FROM checked_at)::float8 AS checked_at,problem,available,commits,
            seen,outcome,outcome_shown FROM server_update",
    )
    .fetch_one(&app.db)
    .await
}

/// The running version as the owner reads it.
fn label(install: &Install) -> String {
    match &install.short {
        Some(short) => format!("{} ({short})", install.version),
        None => install.version.to_string(),
    }
}

/// Whether the recorded check names something newer than what runs.
fn newer(install: &Install, row: &Row) -> bool {
    let Some(available) = row.available.as_deref() else {
        return false;
    };
    let Some(version) = Release::parse(available) else {
        return false;
    };
    // A clone built between a version's first commit and its tag: the same
    // version, and only a check by this very server can say so.
    let behind = install.kind == Kind::Clone
        && version == install.version
        && row.commits.is_some()
        && row.checked_at.is_some_and(|at| at >= started());
    version > install.version || behind
}

/// When this server started, in epoch seconds.
fn started() -> f64 {
    static STARTED: std::sync::LazyLock<f64> = std::sync::LazyLock::new(|| {
        std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(0.0, |d| d.as_secs_f64())
    });
    *STARTED
}

/// The result of the last update, until the owner closes it.
fn outcome(row: &Row) -> Option<Value> {
    let code = row.outcome.as_deref().filter(|_| !row.outcome_shown)?;
    Some(json!({"ok": matches!(code, "updated" | "current"),
                "message": outcome_message(code, &running())}))
}

/// The same for the workspace state, which every page of the owner follows.
pub(crate) async fn result(app: &App) -> sqlx::Result<Option<Value>> {
    Ok(outcome(&row(app).await?))
}

/// The version this server runs. A page that loaded from another one is old.
pub(crate) fn running() -> String {
    install::detect().map_or_else(|| env!("CARGO_PKG_VERSION").into(), label)
}

/// Which build answers. The one update fact told without a sign-in: the
/// update script of an older version checks it before keeping this one.
pub(crate) fn build() -> Value {
    match install::detect() {
        Some(i) => json!({"version": i.version.to_string(), "revision": i.revision}),
        None => json!({"version": env!("CARGO_PKG_VERSION"), "revision": null}),
    }
}

async fn snapshot(app: &App) -> Api {
    let progress = ingest(app).await;
    let row = row(app).await?;
    let install = install::detect();
    let usable = supported(app);
    let running = match install {
        Some(i) => json!({"version": i.version.to_string(), "revision": i.revision,
                          "kind": i.kind.word(), "label": label(i)}),
        None => json!({"version": env!("CARGO_PKG_VERSION"), "revision": null, "kind": null,
                       "label": env!("CARGO_PKG_VERSION")}),
    };
    let available = usable
        .filter(|i| newer(i, &row))
        .map(|_| json!({"version": row.available}));
    let problem = if usable.is_none() {
        Some(UNSUPPORTED)
    } else {
        row.problem.as_deref().map(problem_message)
    };
    Ok(Json(json!({
        "running": running,
        "supported": usable.is_some(),
        "checked_at": row.checked_at.map(|t| t as i64),
        "problem": problem,
        "available": available,
        "note": available.is_some().then_some(AVAILABLE),
        // The drawer's notice is up: viewing it here sends "seen".
        "notice": available.is_some() && row.seen != row.available,
        "idle": idle(app).await?,
        "progress": progress,
        "outcome": outcome(&row),
    })))
}

async fn status(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    snapshot(&app).await
}

/// The only inputs. Unknown fields (a version, a command, a path) are refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
}

async fn act(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(req): Json<Request>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    perform(&app, &req.action).await
}

/// One owner action on this server's update. The route and DevOps share it.
pub(crate) async fn perform(app: &App, action: &str) -> Api {
    let app = app.clone();
    if action == "close" {
        // Before a run that just finished is recorded: nobody read that yet.
        sqlx::query("UPDATE server_update SET outcome_shown=true")
            .execute(&app.db)
            .await?;
        app.private_changed_in(
            LOCAL,
            crate::changes::What::about(crate::changes::About::Server),
        );
        return snapshot(&app).await;
    }
    let in_flight = ingest(&app).await;
    match action {
        "check" => {
            if supported(&app).is_none() {
                return Err(conflict(UNSUPPORTED));
            }
            // A slow upstream ends the check, not the request.
            let _ = tokio::time::timeout(Duration::from_secs(100), check(&app)).await;
        }
        "seen" => {
            sqlx::query("UPDATE server_update SET seen=available")
                .execute(&app.db)
                .await?;
            app.private_changed_in(
                LOCAL,
                crate::changes::What::about(crate::changes::About::Server),
            );
        }
        "cancel" => {
            if in_flight != Some("waiting") {
                return Err(conflict(NOT_WAITING));
            }
            std::fs::write(folder(&app).join("cancel"), b"").map_err(|_| conflict(NOT_WAITING))?;
        }
        "update" | "update-when-idle" => {
            let Some(install) = supported(&app) else {
                return Err(conflict(UNSUPPORTED));
            };
            if in_flight.is_some() {
                return Err(conflict(IN_PROGRESS));
            }
            if !newer(install, &row(&app).await?) {
                return Err(conflict(NOTHING));
            }
            let when_idle = action == "update-when-idle";
            if !when_idle && !idle(&app).await? {
                return Err(conflict(BUSY));
            }
            // First: this one can end within moments, and its result stays open.
            sqlx::query("UPDATE server_update SET seen=available,outcome_shown=true")
                .execute(&app.db)
                .await?;
            if let Err(e) = start(&app, install, when_idle) {
                eprintln!("Update not started: {}", e.kind());
                return Err(conflict(NOT_STARTED));
            }
            app.private_changed_in(
                LOCAL,
                crate::changes::What::about(crate::changes::About::Server),
            );
        }
        _ => {
            return Err(bad(
                "Choose check, update, update-when-idle, cancel, seen or close.",
            ));
        }
    }
    snapshot(&app).await
}

/// What the updater inherits: this server's state and port, and the few
/// variables a shell needs. The updater restarts the server with the running
/// server's own environment, read from the process itself.
fn child_env(app: &App) -> Vec<(String, std::ffi::OsString)> {
    let mut env: Vec<(String, std::ffi::OsString)> = vec![
        ("SF_STATE".into(), app.cfg.state.clone().into()),
        ("SF_PORT".into(), app.cfg.port.to_string().into()),
        ("LANG".into(), "C.UTF-8".into()),
    ];
    for key in [
        "HOME",
        "PATH",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "SSH_AUTH_SOCK",
        "SF_PORT_DEFAULT",
        "SF_UPDATES_UPSTREAM",
        // A scratch server beside the real one stays one while it updates.
        "SF_SCRATCH_SERVER",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
    ] {
        if let Some(value) = std::env::var_os(key) {
            env.push((key.into(), value));
        }
    }
    env
}

/// Launch `scripts/subfloor update --yes [--when-idle]` in its own session,
/// so it survives this server's shutdown. Its output goes to update.log.
fn start(app: &App, install: &Install, when_idle: bool) -> std::io::Result<()> {
    use std::os::unix::{fs::DirBuilderExt, fs::OpenOptionsExt, process::CommandExt};
    let dir = folder(app);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let _ = std::fs::remove_file(dir.join("cancel"));
    let log = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(dir.join("update.log"))?;
    let mut cmd = std::process::Command::new(install.root.join("scripts/subfloor"));
    cmd.arg("update").arg("--yes");
    if when_idle {
        cmd.arg("--when-idle");
    }
    cmd.current_dir(&install.root)
        .env_clear()
        .envs(child_env(app))
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // SAFETY: setsid is async-signal-safe and touches no memory.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();
    // Until the updater writes its own state, show that it is preparing.
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join("status.json"))
    {
        let _ = file.write_all(
            json!({"state": "preparing", "pid": pid})
                .to_string()
                .as_bytes(),
        );
    }
    // Reap it if it ends while this server still runs.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The drawer's amber item: a newer version the owner has not seen yet.
/// The version and update facts the owner sees in Global settings, for
/// DevOps. Read-only: no progress file is ingested here.
pub async fn picture(app: &App) -> Value {
    let usable = supported(app);
    let row = row(app).await.ok();
    let available = usable
        .zip(row.as_ref())
        .filter(|(i, row)| newer(i, row))
        .and_then(|(_, row)| row.available.clone());
    json!({
        "running": running(),
        "can_update_itself": usable.is_some(),
        "available": available,
        "problem": usable.and(row.as_ref()).and_then(|r| r.problem.as_deref()).map(problem_message),
    })
}

pub async fn attention(app: &App) -> Option<&'static str> {
    let install = supported(app)?;
    let row = row(app).await.ok()?;
    (newer(install, &row) && row.seen != row.available).then_some("server-update")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_an_update_left_unfinished_goes() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        for name in [
            "previous",
            "previous.new",
            "database",
            "database.part",
            "before-1a2b",
        ] {
            std::fs::create_dir(at(name)).unwrap();
            std::fs::write(at(name).join("file"), "bytes").unwrap();
        }
        std::fs::write(at("previous.tar.new"), "cut off").unwrap();
        // A backup newer than the one in place may be the only good one.
        std::fs::create_dir(at("database.new")).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(60);
        let set = |name: &str, to| std::fs::File::open(at(name)).unwrap().set_modified(to);
        set("database.new", later).unwrap();
        assert_eq!(tidy_in(folder.path()).unwrap(), 0, "no update ever ran");
        let lock = std::fs::File::create(at("lock")).unwrap();
        lock.try_lock().unwrap();
        assert_eq!(tidy_in(folder.path()).unwrap(), 0, "an update runs");
        drop(lock);
        // A program another test starts holds the lock too until it runs.
        let clear = |name: &str| {
            let until = Instant::now() + Duration::from_secs(60);
            let mut freed = 0;
            while at(name).exists() {
                assert!(Instant::now() < until, "{name} stays");
                freed += tidy_in(folder.path()).unwrap();
                std::thread::sleep(Duration::from_millis(5));
            }
            freed
        };
        assert!(clear("previous.new") > 0);
        let there = || {
            let names = std::fs::read_dir(folder.path()).unwrap();
            let mut names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(
            there(),
            [
                "before-1a2b",
                "database",
                "database.new",
                "lock",
                "previous"
            ]
        );
        set("database", later + Duration::from_secs(60)).unwrap();
        clear("database.new");
    }

    #[test]
    fn an_updater_changing_programs_is_alive_and_an_ended_one_is_not() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let scripts = dir.path().join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        // Becomes itself over and over, so most looks land between programs.
        let script = scripts.join("subfloor");
        std::fs::write(
            &script,
            "#!/bin/sh\n[ \"$1\" = 0 ] && exec sleep 0\nexec \"$0\" $(($1 - 1))\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = std::process::Command::new(&script)
            .arg("100000")
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_millis(500);
        let mut gone = 0;
        while Instant::now() < until {
            gone += usize::from(!alive(child.id()));
        }
        child.kill().unwrap();
        // Ended but not reaped yet: no command line either, and not running.
        let until = Instant::now() + Duration::from_secs(60);
        while alive(child.id()) && Instant::now() < until {}
        assert!(!alive(child.id()));
        child.wait().unwrap();
        assert_eq!(gone, 0);
    }

    #[test]
    fn the_state_file_is_read_strictly() {
        assert_eq!(
            parse_progress(r#"{"state":"finished","code":"updated","pid":12}"#),
            Some(Progress {
                state: "finished".into(),
                code: Some("updated".into()),
                pid: 12
            })
        );
        assert!(parse_progress(r#"{"state":"waiting","pid":12}"#).is_some());
        for bad in [
            "",
            "{}",
            r#"{"state":"sleeping","pid":1}"#,
            r#"{"state":"waiting"}"#,
            r#"{"state":"waiting","pid":-1}"#,
            r#"{"state":"waiting","pid":"1"}"#,
            "[]",
        ] {
            assert_eq!(parse_progress(bad), None, "{bad}");
        }
    }

    #[test]
    fn outcomes_are_fixed_sentences() {
        assert_eq!(outcome_code("updated"), "updated");
        assert_eq!(outcome_code("checksum"), "checksum");
        assert_eq!(outcome_code("rm -rf /"), "failed");
        assert_eq!(outcome_message("updated", "0.4.0"), "Updated to 0.4.0.");
        assert_eq!(
            outcome_message("anything else", "0.4.0"),
            "The update stopped. The previous version is running."
        );
        for (code, message) in OUTCOMES.iter().skip(1) {
            assert_eq!(outcome_message(code, "x"), *message);
            assert!(message.ends_with('.') && !message.contains('{'), "{code}");
        }
    }
}
