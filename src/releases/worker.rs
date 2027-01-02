//! A restart can continue a test plan, but cannot authorize a second
//! execution of an interrupted test.
use super::plan::{FILE, On, Plan, SIGNATURE, SIGNERS, SUMS, Step, name};
use crate::{
    App,
    changes::{About, What},
    environments::boxes::release as boxes,
    github::{
        boundary::{self, Checker, Finding, refused},
        broker::Failure,
        credential, sync,
    },
    loops::{self, AGAIN, REST, run_loop},
    runner::{follow, process, release},
    scheduler::LOOK,
    vault,
};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, types::Json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    sync::{Notify, watch},
    task::JoinSet,
    time::{sleep, timeout},
};
use uuid::Uuid;

static WAKE: Notify = Notify::const_new();
pub(super) fn poke() {
    WAKE.notify_one();
}

/// A step that says nothing for this long hangs.
const SILENT: Duration = Duration::from_secs(2 * 3600);

pub(super) type Outcome<T = ()> = Result<T, Halt>;

/// Why a release does not go on now.
pub(super) enum Halt {
    /// One or two sentences for whoever asked, with what must not be sent.
    Problem(String, Vec<Finding>),
    /// Publishing waits for a person: all is ready, or REV gave no clear go.
    Held,
    /// An earlier step has to run again.
    Back(&'static str),
    /// GitHub is away for a moment, until this Unix time if it said so. The
    /// sentence is for when it stays away.
    Later(String, Option<i64>),
    /// Someone stopped it.
    Cancelled,
    /// The server stops: the next start goes on.
    Stopping,
}

pub(super) fn stop(text: impl Into<String>) -> Halt {
    Halt::Problem(text.into(), Vec::new())
}

impl From<Failure> for Halt {
    fn from(failure: Failure) -> Self {
        let at = match failure {
            Failure::AccessLost => {
                return stop("GitHub does not accept this project's sign-in. Sign in again.");
            }
            Failure::RateLimited(at) => at,
            Failure::Unreachable => None,
        };
        Halt::Later(format!("{failure}. Try again later."), at)
    }
}

impl From<anyhow::Error> for Halt {
    fn from(e: anyhow::Error) -> Self {
        if let Some(failure) = e.downcast_ref::<Failure>() {
            return (*failure).into();
        }
        eprintln!(
            "A release stopped: {}",
            vault::scrub::scrub(&format!("{e:#}"))
        );
        stop("The server could not finish this step. Its log has the reason. Try again.")
    }
}
impl From<sqlx::Error> for Halt {
    fn from(e: sqlx::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Built {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(FromRow)]
pub(super) struct Row {
    pub id: Uuid,
    pub project_id: Uuid,
    pub login: String,
    run_id: Option<Uuid>,
    pub version: String,
    pub notes: String,
    pub prerelease: bool,
    pub asked_commit: Option<String>,
    pub repository: String,
    pub commit_id: Option<String>,
    pub tree: Option<String>,
    pub tag: Option<String>,
    steps: Option<Json<Plan>>,
    pub step: String,
    #[sqlx(json)]
    pub files: Vec<Built>,
    pub release_id: Option<i64>,
    pub tag_made: bool,
    pub revision: i64,
    /// The repository the project is connected to now.
    bound: String,
    pub path: String,
}

pub(super) struct Work {
    pub app: App,
    pub row: Row,
}

pub(super) fn folder(app: &App, id: Uuid) -> PathBuf {
    app.cfg.state.join(process::RELEASES).join(id.to_string())
}

pub async fn recover(app: &App) -> sqlx::Result<()> {
    // A lease can already be gone. An exit receipt survives a crash
    // between seeing the result and recording the release's final status.
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "UPDATE box_release_actions SET state='uncertain',finished_at=now() WHERE state='started'",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH stopped AS (
            SELECT DISTINCT ON (v.id) v.id,a.state,a.code
            FROM releases v JOIN box_release_actions a ON a.release_id=v.id
            WHERE v.status='running' AND v.step='test'
              AND a.started_at>=coalesce(v.started_at,'-infinity')
              AND (a.state<>'exited' OR a.code IS DISTINCT FROM 0
                   OR (a.action='test' AND (a.test_index IS NULL OR a.test_batch IS DISTINCT FROM v.test_batch)))
            ORDER BY v.id,a.id DESC)
         UPDATE releases v SET status='failed',finished_at=now(),detail=NULL,
            problem=CASE WHEN s.state='exited' AND s.code<>0
                THEN 'Release testing failed (exit '||s.code||'). Check the log before retrying.'
                ELSE 'The release test operation was not confirmed. Check its effects before retrying.' END
         FROM stopped s WHERE v.id=s.id"
    ).execute(&mut *tx).await?;
    sqlx::query(
        // A cancelled one goes on too: it cleans up after itself.
        "UPDATE releases v SET crashes=n.crashes,
            status=CASE n.verdict WHEN 'stopped' THEN 'failed' ELSE 'waiting' END,
            problem=CASE n.verdict WHEN 'stopped' THEN 'The server stopped several times during this step.' END
         FROM (SELECT x.id,a.* FROM releases x,after_restart(x.crashes,x.started_at,x.cancel_requested) a
            WHERE x.status='running') n
         WHERE n.id=v.id",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Built files stay until the release is published or cleaned up, a month at
/// most, and so does the log of one that is over.
pub async fn expire(app: &App) -> anyhow::Result<()> {
    let Ok(entries) = fs::read_dir(app.cfg.state.join(process::RELEASES)) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|n| Uuid::parse_str(n).ok())
        else {
            continue;
        };
        let keep = sqlx::query_scalar::<_, bool>(
            "SELECT status IN ('waiting','running','held') OR coalesce(finished_at,created_at)>now()-interval '30 days'
             FROM releases WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
        if keep != Some(true) {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

pub async fn worker(app: App, stop: watch::Receiver<bool>) {
    use About::*;
    let hears = [Work, Queue, Github, Machines, Releases];
    let mut jobs = run_loop(
        &app,
        stop,
        loops::On {
            name: "Releases",
            hears: &hears,
            wake: Some(&WAKE),
        },
        (JoinSet::new(), Vec::new()),
        |app, stop, (jobs, failures)| {
            Box::pin(async move {
                while let Some(done) = jobs.try_join_next() {
                    if let Ok(Some(id)) = done {
                        failures.push(id);
                    }
                }
                // A failed receipt is retried by this worker's usual backoff.
                // Keeping the ID across a database outage allows Stop to clean
                // up what the task left when the connection comes back.
                while let Some(id) = failures.last() {
                    sqlx::query(
                        "UPDATE releases SET status='failed',finished_at=now(),
                            problem='Could not save release progress.',detail=NULL
                         WHERE id=$1 AND status='running'",
                    )
                    .bind(id)
                    .execute(&app.db)
                    .await?;
                    failures.pop();
                    app.changed_in(What::about(About::Releases));
                }
                match next(app).await? {
                    Ok(id) => {
                        let (app, stop) = (app.clone(), stop.clone());
                        jobs.spawn(async move {
                            use futures_util::FutureExt;
                            let result = std::panic::AssertUnwindSafe(drive(&app, id, stop))
                                .catch_unwind()
                                .await;
                            let failed = match result {
                                Ok(Ok(())) => None,
                                Ok(Err(error)) => {
                                    eprintln!("Could not record a release: {error}");
                                    Some(id)
                                }
                                Err(_) => Some(id),
                            };
                            poke();
                            failed
                        });
                        Ok(AGAIN)
                    }
                    Err(wait) => Ok(wait),
                }
            })
        },
    )
    .await
    .0;
    while jobs.join_next().await.is_some() {}
}

/// Clean up what was stopped, then claim one that can go on.
/// The release that goes on now, or how long until the next look.
async fn next(app: &App) -> sqlx::Result<Result<Uuid, Duration>> {
    let waiting = credential::waiting(&app.db).await?;
    let stopped = sqlx::query_scalar::<_, Uuid>(
        "SELECT v.id FROM releases v WHERE status IN ('waiting','held','failed') AND (cancel_requested
            OR (status<>'failed' AND NOT EXISTS(
                SELECT FROM members m WHERE m.project_id=v.project_id AND m.login=v.login AND m.grant_id=v.grant_id)))
            AND (retry_at IS NULL OR retry_at<=now()) AND project_id<>ALL($1)",
    )
    .bind(&waiting)
    .fetch_all(&app.db)
    .await?;
    for id in stopped {
        if let Some(mut work) = load(app, id).await? {
            work.clean_up().await?;
        }
    }
    // Each step checks its files and texts against the vault's values.
    let closed = vault::closed().await;
    let said = sqlx::query(
        "UPDATE releases SET detail=$1 WHERE status='waiting' AND detail IS DISTINCT FROM $1",
    )
    .bind(closed.then_some(vault::WAITS))
    .execute(&app.db)
    .await?;
    if said.rows_affected() > 0 {
        app.changed_in(What::about(crate::changes::About::Releases));
    }
    if closed {
        return Ok(Err(REST));
    }
    // REV's drive has its own scheduler. Waiting for its turn or box leaves
    // room in this worker for other releases to run their tests.
    let running: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM releases WHERE status='running' AND step<>'drive'
           AND NOT coalesce(step='test' AND detail LIKE 'Waiting for%test box%',false)",
    )
    .fetch_one(&app.db)
    .await?;
    let waiting = sqlx::query_as::<_, (Uuid, String, Option<Uuid>)>(
        "SELECT id,step,after_sprint FROM releases WHERE status='waiting' AND NOT cancel_requested
            AND (retry_at IS NULL OR retry_at<=now())
            AND NOT EXISTS(SELECT FROM harness_updates WHERE state='running')
            AND NOT EXISTS(SELECT FROM machine_maintenance WHERE setup_until>statement_timestamp()
                AND machine_id='00000000-0000-0000-0000-000000000001')
         ORDER BY created_at",
    )
    .fetch_all(&app.db)
    .await?;
    for (id, step, sprint) in waiting {
        if let Some(sprint) = sprint.filter(|_| step == "check")
            && !merged(app, id, sprint).await?
        {
            continue;
        }
        let heavy = matches!(step.as_str(), "check" | "build" | "files" | "test");
        if heavy && !crate::scheduler::job_room(running as usize) {
            continue;
        }
        let claimed = sqlx::query(
            "UPDATE releases v SET status='running',started_at=now(),problem=NULL,findings=NULL,retry_at=NULL
             WHERE id=$1 AND status='waiting' AND NOT cancel_requested
               AND EXISTS(SELECT FROM members m WHERE m.project_id=v.project_id AND m.login=v.login AND m.grant_id=v.grant_id)",
        )
        .bind(id)
        .execute(&app.db)
        .await?;
        if claimed.rows_affected() == 1 {
            if heavy {
                crate::scheduler::job_starting();
            }
            app.changed_in(What::about(crate::changes::About::Releases));
            return Ok(Ok(id));
        }
    }
    let open: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM releases WHERE status='waiting' OR cancel_requested AND status IN ('held','failed'))",
    )
    .fetch_one(&app.db)
    .await?;
    Ok(Err(if open { LOOK } else { REST }))
}

/// Whether the sprint this release waits for is merged. Its merge commit is
/// what gets released.
async fn merged(app: &App, id: Uuid, sprint: Uuid) -> sqlx::Result<bool> {
    let (works, open, merged, commit) = sqlx::query_as::<_, (bool, bool, bool, Option<String>)>(
        // Approved work whose pull request nobody opened yet can still merge.
        "WITH pulls AS (SELECT p.id,p.state,p.updated_at FROM pull_requests p, releases v
            WHERE v.id=$1 AND p.project_id=v.project_id AND granting_sprint(p.run_id)=$2)
         SELECT coalesce((SELECT status IN ('queued','running','blocked')
                OR (status='verified' AND diff<>'' AND NOT EXISTS(SELECT FROM pulls)) FROM runs WHERE id=$2),false),
            EXISTS(SELECT FROM pulls WHERE state='open'),
            EXISTS(SELECT FROM pulls WHERE state='merged'),
            (SELECT m.merge_sha FROM merges m JOIN pulls p ON p.id=m.pull_request
             WHERE m.state='merged' ORDER BY m.merged_at DESC LIMIT 1)",
    )
    .bind(id)
    .bind(sprint)
    .fetch_one(&app.db)
    .await?;
    if works || open {
        let ended = sqlx::query(
            "UPDATE releases SET status='failed',finished_at=now(),
                problem='The work did not merge in time. Continue after it merges.'
             WHERE id=$1 AND status='waiting' AND coalesce(started_at,created_at)<=now()-$2*interval '1 second'",
        )
        .bind(id)
        .bind(crate::github::watch::secs(crate::standstill::RELEASE_SPRINT))
        .execute(&app.db)
        .await?;
        if ended.rows_affected() != 0 {
            app.changed_in(What::about(About::Releases));
        }
        return Ok(false);
    }
    if merged {
        sqlx::query("UPDATE releases SET asked_commit=coalesce(asked_commit,$2) WHERE id=$1")
            .bind(id)
            .bind(commit)
            .execute(&app.db)
            .await?;
        return Ok(true);
    }
    sqlx::query(
        "UPDATE releases SET status='failed',finished_at=now(),
            problem='The work ended without a merge, so there is nothing new to release.'
         WHERE id=$1 AND status='waiting'",
    )
    .bind(id)
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(crate::changes::About::Releases));
    Ok(false)
}

pub(super) async fn load(app: &App, id: Uuid) -> sqlx::Result<Option<Work>> {
    let row = sqlx::query_as::<_, Row>(
        "SELECT v.id,v.project_id,v.login,v.run_id,v.version,v.notes,v.prerelease,v.asked_commit,
            v.repository,v.commit_id,v.tree,v.tag,v.steps,v.step,coalesce(v.files,'[]') AS files,v.release_id,
            v.tag_made,coalesce(g.revision,0) AS revision,coalesce(g.repository,'') AS bound,p.path
         FROM releases v JOIN projects p ON p.id=v.project_id
         LEFT JOIN github_projects g ON g.project_id=v.project_id WHERE v.id=$1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|row| Work {
        app: app.clone(),
        row,
    }))
}

async fn drive(app: &App, id: Uuid, mut stopping: watch::Receiver<bool>) -> sqlx::Result<()> {
    vault::scrub::settle().await;
    let Some(mut work) = load(app, id).await? else {
        return Ok(());
    };
    let halt = loop {
        let step = work.row.step.clone();
        // Publishing is not left half way by a click.
        let firm = matches!(step.as_str(), "publish" | "compare");
        let done = tokio::select! {
            done = work.step(&step) => done,
            _ = stopping.wait_for(|s| *s) => Err(Halt::Stopping),
            _ = asked_to_stop(app, id), if !firm => Err(Halt::Cancelled),
        };
        let next = match done {
            Ok(next) => next,
            Err(Halt::Back(step)) => step,
            Err(halt) => break halt,
        };
        // A stop that came while the step ended still counts: the next one may
        // be one that no click interrupts.
        let moved = sqlx::query(
            "UPDATE releases v SET step=$2,detail=NULL,tries=0 WHERE id=$1 AND NOT cancel_requested
                AND ($3 OR EXISTS(SELECT FROM members m WHERE m.project_id=v.project_id
                    AND m.login=v.login AND m.grant_id=v.grant_id))",
        )
        .bind(id)
        .bind(next)
        .bind(firm)
        .execute(&app.db)
        .await?;
        if moved.rows_affected() == 0 {
            break Halt::Cancelled;
        }
        work.row.step = next.into();
        app.changed_in(What::project(work.row.project_id).on(About::Releases));
        if next == "done" {
            work.ship_cards().await;
            work.end("published", None, &[]).await?;
            // On its own: the release is over, whatever comes of this.
            tokio::spawn(super::cleanup::run(work));
            return Ok(());
        }
    };
    match halt {
        Halt::Stopping | Halt::Back(_) => Ok(()),
        Halt::Cancelled => work.clean_up().await,
        Halt::Held => work.end("held", None, &[]).await,
        Halt::Later(_, at) if work.later(at).await? => Ok(()),
        Halt::Later(text, _) => {
            work.log(&format!("\n{text}\n"));
            work.end("failed", Some(&text), &[]).await
        }
        Halt::Problem(text, findings) => {
            // A lease can observe a revocation before the stop watcher.
            if work.row.step == "test" && stopped(app, id).await? {
                return work.clean_up().await;
            }
            work.log(&format!("\n{text}\n"));
            work.end("failed", Some(&text), &findings).await
        }
    }
}

async fn stopped(app: &App, id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(
            "SELECT cancel_requested OR NOT EXISTS(
                SELECT FROM members m WHERE m.project_id=v.project_id AND m.login=v.login AND m.grant_id=v.grant_id)
             FROM releases v WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await.map(|row| row.unwrap_or(true))
}

/// Ends when someone stopped this release or its owner left the project.
async fn asked_to_stop(app: &App, id: Uuid) {
    loop {
        if matches!(stopped(app, id).await, Ok(true)) {
            return;
        }
        sleep(Duration::from_secs(1)).await;
    }
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
}

impl Work {
    fn dir(&self) -> PathBuf {
        folder(&self.app, self.row.id)
    }

    /// The release's files, the server's own among them once it signed.
    pub(super) fn files(&self) -> PathBuf {
        self.dir().join("files")
    }

    fn repo_path(&self) -> &Path {
        Path::new(&self.row.path)
    }

    fn plan(&self) -> Outcome<Plan> {
        let plan = self.row.steps.as_ref().map(|p| p.0.clone());
        plan.ok_or(Halt::Back("check"))
    }

    pub(super) fn log(&self, text: &str) {
        self.log_bytes(text.as_bytes());
    }

    fn log_bytes(&self, bytes: &[u8]) {
        let written = private_dir(&self.dir()).and_then(|()| {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(self.dir().join("log"))?
                .write_all(bytes)
        });
        if let Err(e) = written {
            eprintln!("Could not write a release's log: {e}");
        }
    }

    /// What the step works on, for the line people see.
    pub(super) async fn now(&self, detail: Option<&str>) -> sqlx::Result<()> {
        sqlx::query("UPDATE releases SET detail=$2 WHERE id=$1")
            .bind(self.row.id)
            .bind(detail)
            .execute(&self.app.db)
            .await?;
        self.app
            .changed_in(What::project(self.row.project_id).on(About::Releases));
        Ok(())
    }

    async fn end(
        &self,
        status: &str,
        problem: Option<&str>,
        findings: &[Finding],
    ) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE releases SET status=$2,problem=$3,findings=$4,detail=NULL,cancel_requested=false,
                retry_at=NULL,tries=0,
                finished_at=CASE WHEN $2<>'held' THEN now() END WHERE id=$1",
        )
        .bind(self.row.id)
        .bind(status)
        .bind(problem)
        .bind((!findings.is_empty()).then(|| Json(&findings[..findings.len().min(50)])))
        .execute(&self.app.db)
        .await?;
        if matches!(status, "published" | "cancelled") {
            let _ = fs::remove_dir_all(self.files());
        }
        self.app
            .changed_in(What::project(self.row.project_id).on(crate::changes::About::Releases));
        poke();
        Ok(())
    }

    /// GitHub is away or asks to wait: leave the same step, or the cleaning up,
    /// for a while. False once that was often enough.
    async fn later(&self, at: Option<i64>) -> sqlx::Result<bool> {
        let mut tx = self.app.db.begin().await?;
        let left = crate::resume::later(
            &mut *tx,
            "releases",
            self.row.id,
            Some(crate::resume::TRIES),
            at,
        )
        .await?;
        if left {
            sqlx::query(
                "UPDATE releases SET status=CASE status WHEN 'running' THEN 'waiting' ELSE status END,detail=NULL
                 WHERE id=$1",
            )
            .bind(self.row.id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.app
            .changed_in(What::project(self.row.project_id).on(crate::changes::About::Releases));
        Ok(left)
    }

    /// Stop for good: nothing stays on GitHub or here.
    async fn clean_up(&mut self) -> sqlx::Result<()> {
        if self.row.step == "drive" {
            self.leave().await?;
        }
        if self.row.release_id.is_some()
            || self.row.tag_made
            || matches!(self.row.step.as_str(), "upload" | "publish")
        {
            match self.take_back().await {
                Ok(true) => {}
                Ok(false) => {
                    sqlx::query("UPDATE releases SET step='compare' WHERE id=$1")
                        .bind(self.row.id)
                        .execute(&self.app.db)
                        .await?;
                    let text = "It is published already. A published release stays as it is.";
                    return self.end("failed", Some(text), &[]).await;
                }
                Err(Halt::Later(_, at)) if self.later(at).await? => return Ok(()),
                Err(halt) => {
                    let why = match halt {
                        Halt::Problem(text, _) | Halt::Later(text, _) => text,
                        _ => "GitHub did not answer.".into(),
                    };
                    let text = format!("Not cleaned up. {why}");
                    return self.end("failed", Some(&text), &[]).await;
                }
            }
        }
        self.end("cancelled", None, &[]).await
    }

    /// One step. Returns the next.
    async fn step(&mut self, step: &str) -> Outcome<&'static str> {
        // Another setting of the connection can have changed during a long step.
        (self.row.revision, self.row.bound) = sqlx::query_as(
            "SELECT coalesce(g.revision,0),coalesce(g.repository,'') FROM projects p
             LEFT JOIN github_projects g ON g.project_id=p.id WHERE p.id=$1",
        )
        .bind(self.row.project_id)
        .fetch_one(&self.app.db)
        .await?;
        if !self.row.bound.eq_ignore_ascii_case(&self.row.repository) {
            return Err(stop(
                "The project is connected to another GitHub repository now. Start a new release.",
            ));
        }
        match step {
            "check" => self.check().await.map(|()| "build"),
            "build" => self.build().await.map(|()| "files"),
            "files" => self.guard().await.map(|()| "test"),
            "test" => self.test().await.map(|()| "drive"),
            "drive" => self.drive().await.map(|()| "sign"),
            "sign" => self.sign().await.map(|()| "upload"),
            "upload" => {
                let key = self.key().await?;
                self.whole()?;
                self.upload(&key).await.map(|()| "publish")
            }
            "publish" => {
                if self.waits().await? {
                    return Err(Halt::Held);
                }
                self.publish().await.map(|()| "compare")
            }
            "compare" => {
                let url = self.compare().await?;
                sqlx::query("UPDATE releases SET url=$2 WHERE id=$1")
                    .bind(self.row.id)
                    .bind(url)
                    .execute(&self.app.db)
                    .await?;
                Ok("done")
            }
            // The server stopped before it could say so.
            "done" => Ok("done"),
            other => Err(anyhow::anyhow!("unknown release step {other}").into()),
        }
    }

    /// The commit, the project's steps and the name, before any work starts.
    async fn check(&mut self) -> Outcome {
        self.log(&format!("== Release {}\n", self.row.version));
        let described = self.repo().describe().await.map_err(|e| {
            eprintln!("A release can't read its repository: {e:#}");
            match e.downcast_ref::<Failure>() {
                Some(Failure::AccessLost) | None => {
                    stop("This project's GitHub sign-in can't read the repository.")
                }
                Some(failure) => (*failure).into(),
            }
        })?;
        if described["permissions"]["push"] == false {
            return Err(stop(
                "This project's GitHub connection may read the repository but not write to it. A release needs the right to write Contents.",
            ));
        }
        let branch = described["default_branch"].as_str().unwrap_or_default();
        let path = self.repo_path().to_owned();
        let have = release::head(&path).await?;
        let newest = sync::fetch(
            self.row.project_id,
            &path,
            &self.row.repository,
            branch,
            &have,
        )
        .await
        .map_err(|e| {
            eprintln!("A release can't fetch its branch: {e:#}");
            Halt::Later(
                format!("Couldn't fetch {branch} from GitHub. Try again later."),
                None,
            )
        })?;
        let asked = self.row.asked_commit.as_deref().unwrap_or(&newest);
        let (commit, tree, time) = release::commit(&path, asked)
            .await
            .map_err(|_| stop(format!("There is no commit {asked} here.")))?;
        if !follow::ancestor(&path, &commit, &newest).await? {
            return Err(stop(format!(
                "Commit {} is not in {branch} on GitHub. Merge it first.",
                &commit[..12]
            )));
        }
        let text = release::read(&path, &commit, FILE)
            .await?
            .ok_or_else(|| {
                stop(format!(
                    "There is no {FILE} in {branch}. It says how this project is built, tested and packaged. An agent can write it: see sc release help."
                ))
            })?;
        let plan = Plan::read(&text).map_err(stop)?;
        let tag = plan.tag_for(&self.row.version).map_err(stop)?;
        self.unused(&tag).await?;
        // Better now than after an hour of building.
        self.key().await?;
        sqlx::query(
            "UPDATE releases SET branch=$2,commit_id=$3,tree=$4,tag=$5,steps=$6 WHERE id=$1",
        )
        .bind(self.row.id)
        .bind(branch)
        .bind(&commit)
        .bind(&tree)
        .bind(&tag)
        .bind(Json(&plan))
        .execute(&self.app.db)
        .await?;
        self.log(&format!("{tag} from {commit}, {branch}\n"));
        self.epoch(time)?;
        self.row.commit_id = Some(commit);
        self.row.tree = Some(tree);
        self.row.tag = Some(tag);
        self.row.steps = Some(Json(plan));
        Ok(())
    }

    fn epoch(&self, time: i64) -> Outcome {
        private_dir(&self.dir()).context("release folder")?;
        fs::write(self.dir().join("epoch"), time.to_string()).context("release folder")?;
        Ok(())
    }

    fn env(&self) -> Vec<(&'static str, String)> {
        let own = |text: &Option<String>| text.clone().unwrap_or_default();
        vec![
            ("RELEASE_VERSION", self.row.version.clone()),
            ("RELEASE_TAG", own(&self.row.tag)),
            ("RELEASE_COMMIT", own(&self.row.commit_id)),
            (
                "SOURCE_DATE_EPOCH",
                fs::read_to_string(self.dir().join("epoch")).unwrap_or_else(|_| "0".into()),
            ),
        ]
    }

    async fn copy(&self) -> Outcome<release::Copy> {
        let tree = self.row.tree.as_deref().ok_or(Halt::Back("check"))?;
        Ok(release::Copy::new(self.repo_path(), tree).await?)
    }

    async fn build(&mut self) -> Outcome {
        let plan = self.plan()?;
        let copy = self.copy().await?;
        for step in &plan.build {
            self.here(&copy, step, None, None).await?;
        }
        self.now(Some("Collecting the files")).await?;
        let files = self.files();
        let (root, version) = (copy.dir().to_owned(), self.row.version.clone());
        let built = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let found = match plan.collect(&root, &version) {
                Ok(found) => found,
                Err(problem) => return Ok(Err(problem)),
            };
            if files.exists() {
                fs::remove_dir_all(&files)?;
            }
            private_dir(&files)?;
            let mut built = Vec::new();
            for path in found {
                let to = files.join(name(&path));
                fs::copy(&path, &to)?;
                built.push(fingerprint(&to)?);
            }
            Ok(Ok(built))
        })
        .await
        .context("collecting")??
        .map_err(stop)?;
        self.record(built).await
    }

    async fn record(&mut self, files: Vec<Built>) -> Outcome {
        sqlx::query(
            "UPDATE releases SET files=$2,
            test_batch=CASE WHEN step='build' THEN gen_random_uuid() ELSE test_batch END,
            drive=CASE WHEN step<>'build' THEN drive END WHERE id=$1",
        )
        .bind(self.row.id)
        .bind(Json(&files))
        .execute(&self.app.db)
        .await?;
        self.row.files = files;
        Ok(())
    }

    /// The files are here and are the ones that were recorded.
    pub(super) fn whole(&self) -> Outcome {
        let same = !self.row.files.is_empty()
            && tokio::task::block_in_place(|| {
                self.row.files.iter().all(|f| {
                    fingerprint(&self.files().join(&f.name)).is_ok_and(|now| now.sha256 == f.sha256)
                })
            });
        if same {
            Ok(())
        } else {
            Err(Halt::Back("build"))
        }
    }

    /// The leak guard: over the notes, the files and what is in them.
    async fn guard(&mut self) -> Outcome {
        self.whole()?;
        let commit = self.row.commit_id.clone().ok_or(Halt::Back("check"))?;
        let checker = Checker::load(&self.repo()).await.map_err(stop)?;
        let mut found: Vec<Finding> = checker
            .text("release notes", &self.row.notes)
            .into_iter()
            // A private detail in words is replaced when they are sent.
            .filter(|f| f.stand_in.is_none())
            .collect();
        found.extend(super::scan::files(checker, self.repo_path(), &commit, &self.files()).await?);
        if found.is_empty() {
            return Ok(());
        }
        boundary::name(
            &self.app.db,
            self.row.run_id.unwrap_or_default(),
            &mut found,
        )
        .await?;
        Err(Halt::Problem(refused(&found), found))
    }

    async fn test(&mut self) -> Outcome {
        self.whole()?;
        let plan = self.plan()?;
        // Use the position in the saved plan, before partitioning. Two
        // tests can have the same display name, or even the same command.
        let passed = sqlx::query_scalar::<_, i32>(
            "SELECT a.test_index FROM releases v JOIN box_release_actions a
             ON a.release_id=v.id AND a.test_batch=v.test_batch
             WHERE v.id=$1 AND a.test_index IS NOT NULL AND a.state='exited' AND a.code=0",
        )
        .bind(self.row.id)
        .fetch_all(&self.app.db)
        .await?;
        let (here, there): (Vec<_>, Vec<_>) = (0i32..)
            .zip(&plan.test)
            .filter(|(index, _)| !passed.contains(index))
            .partition(|(_, s)| s.on == On::Server);
        if !here.is_empty() {
            let copy = self.copy().await?;
            let commit = self.row.commit_id.clone().ok_or(Halt::Back("check"))?;
            let tests = crate::test_files::Project::of(&self.app, self.row.project_id)
                .checks(self.repo_path(), &commit)
                .await
                .map_err(|e| stop(format!("{e:#}")))?;
            for (index, step) in here {
                self.here(&copy, step, Some(index), tests.as_ref()).await?;
            }
        }
        if !there.is_empty() {
            self.on_box(&there, plan.test_box.as_ref()).await?;
        }
        Ok(())
    }

    /// Run one step in the sandbox on this server.
    async fn here(
        &self,
        copy: &release::Copy,
        step: &Step,
        test_index: Option<i32>,
        tests: Option<&crate::test_files::Set>,
    ) -> Outcome {
        self.now(Some(&step.name)).await?;
        self.log(&format!("\n== {}\n", step.name));
        let files = test_index.map(|_| self.files());
        let (results, earlier) = match test_index {
            Some(index) => {
                let dir = self.dir().join("left");
                super::results::fresh(&dir).context("results folder")?;
                (Some(dir), self.earlier(index, step).await)
            }
            None => (None, None),
        };
        let mut cmd = copy.command(
            &step.run,
            &self.env(),
            files.as_deref(),
            tests,
            results.as_deref(),
            earlier.as_deref(),
        )?;
        let (reader, writer) = std::io::pipe().context("pipe")?;
        let mut out =
            tokio::net::unix::pipe::Receiver::from_owned_fd(std::os::fd::OwnedFd::from(reader))
                .context("pipe")?;
        // Server tests precede box tests in the same plan. Do not replay
        // them after a crash on the guest either.
        let receipt = if let Some(index) = test_index {
            Some(sqlx::query_scalar::<_,i64>(
                "INSERT INTO box_release_actions(release_id,machine_id,action,test_batch,test_index)
                 SELECT id,$2,'test',test_batch,$3 FROM releases v
                 WHERE id=$1 AND status='running' AND NOT cancel_requested
                   AND EXISTS(SELECT FROM members m WHERE m.project_id=v.project_id
                       AND m.login=v.login AND m.grant_id=v.grant_id)
                   AND NOT EXISTS(SELECT FROM box_release_actions a WHERE a.test_batch=v.test_batch
                       AND a.test_index=$3 AND (a.state IN ('started','uncertain','timed_out') OR a.code=0))
                 RETURNING id"
            ).bind(self.row.id).bind(crate::environments::HERE).bind(index)
                .fetch_one(&self.app.db).await?)
        } else {
            None
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(writer.try_clone().context("pipe")?)
            .stderr(writer)
            .spawn()
            .context("start a release step")?;
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let _group = process::ProcessGroup(child.id().context("missing step PID")? as i32);
        let hangs = || stop(format!("{} said nothing for two hours.", step.name));
        let mut buf = vec![0; 64 * 1024];
        loop {
            let read = timeout(SILENT, out.read(&mut buf)).await;
            match read.map_err(|_| hangs())?.context("read a step's output")? {
                0 => break,
                n => self.log_bytes(&buf[..n]),
            }
        }
        let status = timeout(SILENT, child.wait()).await.map_err(|_| hangs())?;
        let status = status.context("wait for a step")?;
        if let (Some(index), Some(dir)) = (test_index, results) {
            self.keep(index, super::results::read(&dir));
            let _ = fs::remove_dir_all(dir);
        }
        if let Some(id) = receipt {
            sqlx::query("UPDATE box_release_actions SET state='exited',code=$2,finished_at=now() WHERE id=$1")
                .bind(id).bind(status.code()).execute(&self.app.db).await?;
        }
        if status.success() {
            return Ok(());
        }
        Err(self.failed(&step.name, status.code()))
    }

    fn failed(&self, name: &str, code: Option<i32>) -> Halt {
        let code = code.map_or(String::new(), |c| format!(" (exit {c})"));
        stop(format!("{name} failed{code}. The log has the reason."))
    }

    async fn on_box(&self, steps: &[(i32, &Step)], needs: Option<&boxes::Requirements>) -> Outcome {
        let detail = needs.map_or_else(
            || "Waiting for a test box".to_owned(),
            |r| {
                let arch = r
                    .arch
                    .as_ref()
                    .map_or_else(String::new, |arch| format!(" {arch}"));
                format!("Waiting for a compatible {}{arch} test box", r.platform)
            },
        );
        self.now(Some(&detail)).await?;
        let why: String = format!("Release {}", self.row.version)
            .chars()
            .take(80)
            .collect();
        let waiting = timeout(
            Duration::from_secs_f64(
                crate::scheduler::memory::test_reading("SF_RELEASE_BOX_WAIT")
                    .and_then(|seconds| seconds.trim().parse().ok())
                    .unwrap_or(crate::standstill::RELEASE_BOX),
            ),
            boxes::take(
                &self.app,
                self.row.project_id,
                &self.row.login,
                self.row.id,
                &why,
                needs,
            ),
        )
        .await;
        let held = match waiting {
            Ok(result) => result?.map_err(stop)?,
            Err(_) => {
                let reason = sqlx::query_scalar::<_, String>(
                    "SELECT problem FROM box_queue WHERE release_id=$1 AND problem IS NOT NULL
                     ORDER BY created_at DESC LIMIT 1",
                )
                .bind(self.row.id)
                .fetch_optional(&self.app.db)
                .await?;
                let reason = reason.map_or_else(
                    || "No compatible test box was available.".into(),
                    |reason| format!("The test box did not become available. {reason}"),
                );
                return Err(stop(reason));
            }
        };
        self.log(&format!("\n== On {}\n", held.name));
        let result = self.use_box(&held, steps).await;
        held.release().await;
        result
    }

    async fn use_box(&self, held: &boxes::TestBox, steps: &[(i32, &Step)]) -> Outcome {
        self.now(Some("Sending the files to the test box")).await?;
        let files: Vec<_> = self
            .row
            .files
            .iter()
            .map(|f| self.files().join(&f.name))
            .collect();
        let commit = self.row.commit_id.as_deref().ok_or(Halt::Back("check"))?;
        if !held.put(self.repo_path(), commit, &files).await? {
            return Err(stop("The test box did not take the files. Try again."));
        }
        for &(index, step) in steps {
            self.now(Some(&step.name)).await?;
            self.log(&format!("\n== {}\n", step.name));
            let earlier = self.earlier(index, step).await;
            let (output, code, left) = held
                .run(index, &step.run, &self.env(), earlier.as_deref())
                .await?;
            self.log(&output);
            if code.is_some() {
                self.keep(index, Ok(left));
            }
            match code {
                Some(0) => {}
                None => {
                    return Err(stop(format!(
                        "The connection ended during {}. Check what ran before starting a new release.",
                        step.name
                    )));
                }
                code => return Err(self.failed(&step.name, code)),
            }
        }
        Ok(())
    }

    /// The project's signing key. The server makes it for the first release.
    pub(super) async fn key(&self) -> Outcome<vault::signing::Public> {
        let vault = vault::get()
            .ok_or_else(|| stop("This server has no vault to keep the signing key in."))?;
        vault
            .signing_key(self.row.project_id)
            .await
            .map_err(|e| stop(format!("No signing key: {}", crate::ApiError::from(e).1)))
    }

    async fn sign(&mut self) -> Outcome {
        self.whole()?;
        let mut built = self.row.files.clone();
        built.retain(|f| ![SUMS, SIGNATURE, SIGNERS].contains(&f.name.as_str()));
        let sums: String = built
            .iter()
            .map(|f| format!("{}  {}\n", f.sha256, f.name))
            .collect();
        let key = self.key().await?;
        let vault = vault::get().context("vault")?;
        let signature = vault
            .sign_release(self.row.project_id, &key, sums.as_bytes())
            .await
            .map_err(|e| stop(format!("Not signed: {}", crate::ApiError::from(e).1)))?;
        let signers = format!(
            "{} namespaces=\"{}\" {}\n",
            self.row.repository,
            vault::signing::NAMESPACE,
            key.line()
        );
        for (name, text) in [(SUMS, &sums), (SIGNATURE, &signature), (SIGNERS, &signers)] {
            let path = self.files().join(name);
            fs::write(&path, text).context("write the checksums")?;
            built.push(fingerprint(&path).context("read the checksums")?);
        }
        sqlx::query("UPDATE releases SET signing_key=$2 WHERE id=$1")
            .bind(self.row.id)
            .bind(key.id)
            .execute(&self.app.db)
            .await?;
        self.record(built).await
    }

    /// Whether publishing is a person's step and nobody took it yet.
    async fn waits(&self) -> Outcome<bool> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT v.approved_by IS NULL AND ({}) FROM releases v WHERE v.id=$1",
            super::WAITS
        ))
        .bind(self.row.id)
        .fetch_one(&self.app.db)
        .await?)
    }
}

fn fingerprint(path: &Path) -> std::io::Result<Built> {
    let mut file = fs::File::open(path)?;
    let (mut sum, mut size) = (Sha256::new(), 0);
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        sum.update(&buf[..n]);
    }
    Ok(Built {
        name: name(path),
        size,
        sha256: format!("{:x}", sum.finalize()),
    })
}

/// Run inside the handoff fixture, with its real queue and simulated guest.
/// Neither recovery nor the test phase needs to publish anything.
#[cfg(test)]
pub(crate) async fn test_recovery(app: &App, project: Uuid, commit: &str) {
    let steps = serde_json::json!({"build":[],"files":["fixture"],"test":[
        {"name":"same","on":"test box","run":"exit 0"},
        {"name":"same","on":"test box","run":"exit 0"},
        {"name":"same","on":"test box","run":"exit 7"}
    ]});
    let id:Uuid = sqlx::query_scalar(
        "INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step,started_at,commit_id,steps,grant_id)
         SELECT $1,'local','steps','',true,'fixture','running','test',now(),$2,$3,grant_id FROM members
         WHERE project_id=$1 AND login='local' RETURNING id"
    ).bind(project).bind(commit).bind(steps).fetch_one(&app.db).await.unwrap();
    let mut work = load(app, id).await.unwrap().unwrap();
    private_dir(&work.files()).unwrap();
    let file = work.files().join("fixture");
    fs::write(&file, b"artifact").unwrap();
    assert!(work.record(vec![fingerprint(&file).unwrap()]).await.is_ok());
    let held = boxes::take(app, project, "local", id, "Restart between tests", None)
        .await
        .unwrap()
        .unwrap();
    assert!(held.put(work.repo_path(), commit, &[file]).await.unwrap());
    assert_eq!(held.run(0, "exit 0", &[], None).await.unwrap().1, Some(0));
    // Admission also guards against a stale caller bypassing the plan filter.
    assert!(held.run(0, "exit 8", &[], None).await.is_err());
    held.release().await;
    // Lose the worker between successful steps. Resume the saved plan.
    recover(app).await.unwrap();
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE releases SET status='running',started_at=now()
        WHERE id=$1 AND status='waiting' RETURNING id",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await
    .unwrap();
    let mut work = load(app, id).await.unwrap().unwrap();
    let result = timeout(Duration::from_secs(30), work.test()).await.unwrap();
    assert!(matches!(result,Err(Halt::Problem(ref text,_)) if text.contains("exit 7")));
    // Lose the worker after recording exit 7 but before Work::end.
    recover(app).await.unwrap();
    let observed:Vec<(i32,i32)>=sqlx::query_as(
        "SELECT test_index,code FROM box_release_actions WHERE release_id=$1 AND action='test' ORDER BY id"
    ).bind(id).fetch_all(&app.db).await.unwrap();
    assert_eq!(observed, [(0, 0), (1, 0), (2, 7)]);
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT status='failed' AND problem LIKE '%exit 7%'
        FROM releases WHERE id=$1"
        )
        .bind(id)
        .fetch_one(&app.db)
        .await
        .unwrap()
    );
}
