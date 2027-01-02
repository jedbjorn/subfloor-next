//! The Release audit: after a public release, everything the repository shows
//! since the last finished audit is read for leaks. The fixed checks go over
//! all of it, then a model from its own row reads it in portions, with a mark
//! in place of every value the checks found.
//!
//! The audit must not leak by itself. The model has three tools that answer
//! from the audit's own folder, and no found value is kept, logged or sent
//! anywhere. A release never waits for its audit and never fails by it.
mod findings;
mod material;
#[cfg(test)]
mod tests;
pub(crate) mod tools;

use crate::{
    Api, App,
    api::access,
    auth::Operator,
    changes::{About, What},
    conflict, connections,
    github::{
        boundary::{self, Checker},
        broker::{Failure, Repository},
    },
    loops::{self, AGAIN, REST, run_loop},
    missing,
    models::{self, Lead, defaults, reserve},
    research::child::Child,
    resume,
    runner::{self, Job, limits::Limited},
    scheduler::LOOK,
    vault,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use futures_util::{FutureExt, StreamExt, stream::FuturesUnordered};
use material::{Folder, Index, Portion};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, watch},
    task::JoinSet,
    time::sleep,
};
use uuid::Uuid;

static WAKE: Notify = Notify::const_new();

/// Sessions in flight for one audit.
const PARALLEL: usize = 4;

/// What one portion may take.
const WALL: Duration = Duration::from_secs(45 * 60);
/// Until the next look at GitHub or the vault, which an audit waits for.
const PATIENCE: i32 = 60;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/audits", post(start))
        .route("/api/audits/{id}", get(report))
        .route("/api/audits/{id}/stop", post(stop))
        .route("/api/audits/{id}/again", post(again))
        .route("/api/leaks/{id}/done", post(done))
        .route("/api/leaks/{id}/not-a-leak", post(not_a_leak))
}

// ---------------------------------------------------------------------------
// The worker.

#[derive(Clone, sqlx::FromRow)]
struct Audit {
    id: Uuid,
    project_id: Uuid,
    repository: String,
    login: String,
    status: String,
    step: String,
    portion: i32,
    given: Vec<u8>,
    read: Value,
    skipped: Value,
    read_attempts: sqlx::types::Json<HashMap<usize, Attempt>>,
    revision: i64,
    /// The repository the project is connected to now.
    bound: String,
    /// Whoever it counts for is still in the project.
    member: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Attempt {
    tries: i32,
    at: i64,
}

impl Audit {
    fn repo<'a>(&'a self, app: &'a App) -> Repository<'a> {
        Repository {
            db: &app.db,
            project: self.project_id,
            revision: self.revision,
            name: &self.repository,
        }
    }
}

/// Why an audit does not go on now.
#[derive(Debug)]
enum Halt {
    /// The repository is not public: there is nothing to audit.
    Private,
    /// GitHub or the vault is away. It waits as long as that takes.
    Wait(String),
    /// Every model is at its limit, until then if anyone knows.
    Limit(Option<i64>),
    /// Something failed: again after a pause, a few times.
    Later(String, Option<i64>),
    /// Unfinished portions already have their own durable retry times.
    Portions(String, i64),
    Problem(String),
    Cancelled,
    /// The server stops: the next start goes on.
    Stopping,
}

impl From<anyhow::Error> for Halt {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<Failure>() {
            Some(Failure::AccessLost) => {
                return Self::Problem(
                    "GitHub does not accept this project's sign-in. Sign in again.".into(),
                );
            }
            Some(Failure::RateLimited(at)) => {
                return Self::Later("GitHub asked to wait.".into(), *at);
            }
            Some(Failure::Unreachable) => {
                return Self::Later("GitHub did not answer.".into(), None);
            }
            None => {}
        }
        let why = vault::scrub::scrub_owned(format!("{e:#}"));
        eprintln!("A release audit stopped: {why}");
        Self::Later("The server could not finish this step.".into(), None)
    }
}
impl From<sqlx::Error> for Halt {
    fn from(e: sqlx::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

fn private_dir(path: &FsPath) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
}

fn folders(app: &App) -> PathBuf {
    app.cfg.state.join("audits")
}

fn folder(app: &App, id: Uuid) -> Folder {
    Folder(folders(app).join(id.to_string()))
}

/// What an audit collected goes with its end.
fn tidy(folder: &Folder) {
    if let Err(e) = fs::remove_dir_all(&folder.0)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("Could not remove an audit's folder: {}", e.kind());
    }
}

pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE leak_audits v SET crashes=n.crashes,
            status=CASE n.verdict WHEN 'cancelled' THEN 'stopped' WHEN 'stopped' THEN 'failed' ELSE v.status END,
            finished_at=CASE WHEN n.verdict<>'again' THEN now() END,
            problem=CASE WHEN n.verdict='stopped' THEN 'The server stopped several times during this step.' ELSE v.problem END
         FROM (SELECT x.id,a.* FROM leak_audits x,after_restart(x.crashes,x.started_at,x.cancel_requested) a
            WHERE x.status='running') n
         WHERE n.id=v.id",
    )
    .execute(&app.db)
    .await?;
    if let Err(e) = expire(app).await {
        eprintln!("Could not clear old audits: {e}");
    }
    Ok(())
}

/// Folders of audits that are over, whatever kept them.
pub(crate) async fn expire(app: &App) -> anyhow::Result<()> {
    let Ok(entries) = fs::read_dir(folders(app)) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let id = entry.file_name().to_str().map(Uuid::parse_str);
        let Some(Ok(id)) = id else { continue };
        let open: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM leak_audits WHERE id=$1 AND status IN ('waiting','running'))",
        )
        .bind(id)
        .fetch_one(&app.db)
        .await?;
        if !open {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// The audits someone works on right now.
type Active = Arc<Mutex<HashSet<Uuid>>>;

pub(crate) async fn worker(app: App, stop: watch::Receiver<bool>) {
    let hears = [About::Releases, About::Github, About::Settings];
    let (mut jobs, _) = run_loop(
        &app,
        stop,
        loops::On {
            name: "Release audits",
            hears: &hears,
            wake: Some(&WAKE),
        },
        (JoinSet::new(), Active::default()),
        |app, stop, (jobs, active)| {
            Box::pin(async move {
                while jobs.try_join_next().is_some() {}
                let Some(id) = next(app, active).await? else {
                    let open: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT FROM leak_audits WHERE status IN ('waiting','running'))",
                    )
                    .fetch_one(&app.db)
                    .await?;
                    return Ok(if open { LOOK } else { REST });
                };
                active.lock().expect("audits").insert(id);
                let (app, stop, active) = (app.clone(), stop.clone(), active.clone());
                jobs.spawn(async move {
                    if let Err(e) = drive(&app, id, stop).await {
                        eprintln!("Could not record a release audit: {e}");
                    }
                    active.lock().expect("audits").remove(&id);
                    WAKE.notify_one();
                });
                Ok(AGAIN)
            })
        },
    )
    .await;
    while jobs.join_next().await.is_some() {}
}

/// End what was stopped, then find an audit that can go on.
async fn next(app: &App, active: &Active) -> sqlx::Result<Option<Uuid>> {
    let busy: Vec<Uuid> = active.lock().expect("audits").iter().copied().collect();
    let stopped: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE leak_audits SET status='stopped',finished_at=now(),problem=NULL,retry_at=NULL
         WHERE status IN ('waiting','running') AND cancel_requested AND id<>ALL($1) RETURNING id,project_id",
    )
    .bind(&busy)
    .fetch_all(&app.db)
    .await?;
    for (id, project) in stopped {
        tidy(&folder(app, id));
        told(app, project);
    }
    sqlx::query_scalar(
        "SELECT a.id FROM leak_audits a WHERE a.status IN ('waiting','running') AND a.id<>ALL($1)
            AND NOT a.cancel_requested AND (a.retry_at IS NULL OR a.retry_at<=now())
            AND (a.status='running' OR NOT EXISTS(
                SELECT FROM leak_audits r WHERE r.project_id=a.project_id AND r.status='running'))
            AND NOT EXISTS(SELECT FROM harness_updates WHERE state='running')
         ORDER BY a.status='running' DESC,a.created_at LIMIT 1",
    )
    .bind(&busy)
    .fetch_optional(&app.db)
    .await
}

async fn load(app: &App, id: Uuid) -> sqlx::Result<Option<Audit>> {
    sqlx::query_as(
        "SELECT a.id,a.project_id,a.repository,a.login,a.status,a.step,a.portion,a.given,a.read,a.skipped,a.read_attempts,
            coalesce(g.revision,0) AS revision,coalesce(g.repository,'') AS bound,
            EXISTS(SELECT FROM members m WHERE m.project_id=a.project_id AND m.login=a.login) AS member
         FROM leak_audits a LEFT JOIN github_projects g ON g.project_id=a.project_id WHERE a.id=$1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await
}

fn told(app: &App, project: Uuid) {
    app.changed_in(What::project(project).on(About::Releases));
    app.changed_in(What::project(project).on(About::Attention));
}

async fn drive(app: &App, id: Uuid, mut stopping: watch::Receiver<bool>) -> sqlx::Result<()> {
    let Some(audit) = load(app, id).await? else {
        return Ok(());
    };
    let (_running, cancel) = watch::channel(false);
    let halt = tokio::select! {
        biased;
        _ = stopping.wait_for(|s| *s) => Err(Halt::Stopping),
        _ = asked_to_stop(app, id) => Err(Halt::Cancelled),
        done = go(app, &audit, cancel) => done,
    };
    let halt = match halt {
        // A session the server cut off by going down.
        Err(Halt::Later(..) | Halt::Portions(..)) if resume::stopping() => Err(Halt::Stopping),
        halt => halt,
    };
    let pause = async |text: &str, at: Option<i64>, seconds: i32| {
        sqlx::query(
            "UPDATE leak_audits SET problem=$2,retry_at=coalesce(to_timestamp($3),now()+make_interval(secs=>$4)) WHERE id=$1",
        )
        .bind(id)
        .bind(text)
        .bind(at.map(|at| at as f64))
        .bind(f64::from(seconds))
        .execute(&app.db)
        .await
    };
    match halt {
        Ok(()) => end(app, &audit, "done", None).await?,
        Err(Halt::Stopping) => return Ok(()),
        Err(Halt::Cancelled) => end(app, &audit, "stopped", None).await?,
        Err(Halt::Problem(text)) => end(app, &audit, "failed", Some(&text)).await?,
        Err(Halt::Private) => {
            sqlx::query("DELETE FROM leak_audits WHERE id=$1")
                .bind(id)
                .execute(&app.db)
                .await?;
            tidy(&folder(app, id));
        }
        Err(Halt::Wait(text)) => {
            pause(&text, None, PATIENCE).await?;
        }
        Err(Halt::Limit(at)) => {
            let wait = i32::try_from(resume::gap(0)).unwrap_or(PATIENCE);
            pause("Every model is at its usage limit.", at, wait).await?;
        }
        Err(Halt::Portions(text, at)) => {
            pause(&text, Some(at), 0).await?;
        }
        Err(Halt::Later(text, at)) => {
            if resume::later(&app.db, "leak_audits", id, Some(resume::TRIES), at).await? {
                sqlx::query("UPDATE leak_audits SET problem=$2 WHERE id=$1")
                    .bind(id)
                    .bind(&text)
                    .execute(&app.db)
                    .await?;
            } else {
                end(app, &audit, "failed", Some(&text)).await?;
            }
        }
    }
    told(app, audit.project_id);
    Ok(())
}

/// Keep the outcome and the collection boundary in the same write.
async fn end(app: &App, audit: &Audit, status: &str, problem: Option<&str>) -> sqlx::Result<()> {
    let folder = folder(app, audit.id);
    let index = if status == "done" {
        Some(
            folder
                .index()
                .ok_or_else(|| sqlx::Error::Protocol("Audit index is missing".into()))?,
        )
    } else {
        None
    };
    // Only a finished audit says where the next one begins.
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "UPDATE leak_audits SET status=CASE WHEN cancel_requested THEN 'stopped' ELSE $2 END,
            problem=CASE WHEN cancel_requested THEN NULL ELSE $3 END,
            refs=CASE WHEN cancel_requested THEN NULL ELSE $4 END,
            since=CASE WHEN cancel_requested THEN NULL ELSE $5::timestamptz END,
            retry_at=NULL,cancel_requested=false,finished_at=now() WHERE id=$1",
    )
    .bind(audit.id)
    .bind(status)
    .bind(problem)
    .bind(index.as_ref().map(|i| json!(i.refs)))
    .bind(index.as_ref().map(|i| &i.began))
    .execute(&mut *tx)
    .await?;
    tidy(&folder);
    tx.commit().await
}

async fn asked_to_stop(app: &App, id: Uuid) {
    loop {
        let asked =
            sqlx::query_scalar::<_, bool>("SELECT cancel_requested FROM leak_audits WHERE id=$1")
                .bind(id)
                .fetch_optional(&app.db)
                .await;
        // The row goes with its project.
        if matches!(asked, Ok(None | Some(true))) {
            return;
        }
        sleep(Duration::from_secs(1)).await;
    }
}

async fn go(app: &App, audit: &Audit, cancel: watch::Receiver<bool>) -> Result<(), Halt> {
    if !audit.bound.eq_ignore_ascii_case(&audit.repository) {
        return Err(Halt::Problem(
            "The project is connected to another repository now.".into(),
        ));
    }
    if !audit.member {
        return Err(Halt::Problem(format!(
            "{} is no longer in this project. Try again starts it for you.",
            audit.login
        )));
    }
    let folder = folder(app, audit.id);
    // Without the index the folder is not whole: it is made again, and made
    // only after GitHub says again that the repository is public.
    let collected = folder.index().filter(|_| audit.step == "read");
    if audit.status == "waiting" || collected.is_none() {
        match boundary::asked(&audit.repo(app)).await {
            Some(true) => return Err(Halt::Private),
            Some(false) => {}
            None => return Err(Halt::Wait("GitHub did not answer yet.".into())),
        }
    }
    if let Err(reason) = vault::scrub::complete().await {
        return Err(Halt::Wait(format!(
            "{reason} The audit goes on after that."
        )));
    }
    let checker = Checker::public(&audit.repo(app)).await;
    let checker = checker.map_err(|reason| Halt::Later(reason, None))?;
    sqlx::query(
        "UPDATE leak_audits SET status='running',started_at=now(),problem=NULL,retry_at=NULL WHERE id=$1",
    )
    .bind(audit.id)
    .execute(&app.db)
    .await?;
    told(app, audit.project_id);
    let collected_attempts = collected.is_some();
    let index = match collected {
        Some(index) => index,
        None => {
            let index = material::collect(app, audit, checker, &folder).await?;
            let models = if audit.portion > 0 {
                let mut models = shown_models(app, audit.id).await?;
                let mut next = 1;
                // Recollection packs the unread blocks into a new index.
                for span in &mut models {
                    let len = span.to - span.from + 1;
                    span.from = next;
                    span.to = next + len - 1;
                    next += len;
                }
                models
            } else {
                Vec::new()
            };
            sqlx::query(
                "UPDATE leak_audits SET step='read',portions=$2,read=$3,skipped=$4,
                    models=$5,read_attempts='{}',tries=0 WHERE id=$1",
            )
            .bind(audit.id)
            .bind(i32::try_from(index.first + index.portions.len()).unwrap_or(i32::MAX))
            .bind(json!(index.read))
            .bind(json!(index.skipped))
            .bind(sqlx::types::Json(models))
            .execute(&app.db)
            .await?;
            told(app, audit.project_id);
            index
        }
    };
    read(
        app,
        audit,
        &folder,
        Arc::new(index),
        cancel,
        collected_attempts,
    )
    .await
}

/// Every unfinished portion gets its own session. The driver commits progress
/// as each session ends, and dropping it cancels all in-flight sessions.
async fn read(
    app: &App,
    audit: &Audit,
    folder: &Folder,
    index: Arc<Index>,
    cancel: watch::Receiver<bool>,
    collected: bool,
) -> Result<(), Halt> {
    let of = index.first + index.portions.len();
    let mut pending = index.pending(&audit.given);
    let mut attempts = if collected {
        audit.read_attempts.0.clone()
    } else {
        HashMap::new()
    };
    let mut resting = HashMap::new();
    let mut running = FuturesUnordered::new();
    let mut limited = false;
    let mut halt = None;
    let mut problem = "The model could not finish this part.";
    loop {
        // Process a ready limit or completion before opening another session.
        let ready = running.next().now_or_never().flatten();
        while ready.is_none() && halt.is_none() && !limited && running.len() < PARALLEL {
            let now = crate::attention::now();
            let Some(pos) = pending
                .iter()
                .position(|n| attempts.get(n).is_none_or(|a| a.at <= now))
            else {
                break;
            };
            if let Err(reason) = vault::scrub::complete().await {
                halt = Some(Halt::Wait(format!(
                    "{reason} The audit goes on after that."
                )));
                break;
            }
            let number = pending.remove(pos);
            let portion = &index.portions[number - index.first];
            match choose(app, audit, &resting, portion.pictures).await {
                Ok(Some(lead)) => {
                    let cancel = cancel.clone();
                    let index = Arc::clone(&index);
                    running.push(async move {
                        let pictures = if portion.pictures {
                            portion.blocks.as_slice()
                        } else {
                            &[]
                        };
                        let desk =
                            Arc::new(tools::Reading::new(app, audit, folder, index, pictures));
                        let result = match desk.prompt(portion, number + 1, of).await {
                            Ok(prompt) => {
                                session(app, audit, &lead, desk.clone(), prompt, &cancel).await
                            }
                            Err(e) => Err(e),
                        };
                        (number, lead, desk, result)
                    });
                }
                Ok(None) => {
                    let unseen = unopened(folder, &index, portion, &HashSet::new())?;
                    finished(app, audit, number, &index, portion, None, &unseen).await?;
                    attempts.remove(&number);
                }
                Err(reason) => {
                    halt = Some(reason);
                }
            }
        }

        let result = match ready {
            Some(result) => Some(result),
            None => running.next().await,
        };
        let Some((number, lead, desk, result)) = result else {
            if let Some(reason) = halt {
                return Err(reason);
            }
            if limited {
                limited = false;
                continue;
            }
            if pending.is_empty() {
                return Ok(());
            }
            let at = pending
                .iter()
                .filter_map(|n| attempts.get(n).map(|a| a.at))
                .min();
            // The retry time can pass while a sibling is finishing.
            if let Some(at) = at.filter(|at| *at > crate::attention::now()) {
                return Err(Halt::Portions(problem.into(), at));
            }
            continue;
        };
        let portion = &index.portions[number - index.first];
        match result {
            Ok(name) if !desk.failed() => {
                let unseen = unopened(folder, &index, portion, &desk.opened())?;
                finished(app, audit, number, &index, portion, Some(&name), &unseen).await?;
                attempts.remove(&number);
                continue;
            }
            Err(ref error) if error.is::<Limited>() => {
                let limit = error.downcast_ref::<Limited>().expect("usage limit");
                let back = resume::reset(app, &audit.login, limit).await;
                resting.insert(lead.meter(), back);
                pending.push(number);
                pending.sort_unstable();
                // Wait for sessions already started before selecting a fallback.
                limited = true;
                continue;
            }
            Ok(_) => problem = "The server could not finish this part.",
            Err(_) => problem = "The model could not finish this part.",
        }
        if let Err(reason) = vault::scrub::complete().await {
            halt.get_or_insert_with(|| {
                Halt::Wait(format!("{reason} The audit goes on after that."))
            });
        } else if let Some(attempt) =
            retry_part(app, audit.id, number, attempts.get(&number)).await?
        {
            attempts.insert(number, attempt);
            pending.push(number);
            pending.sort_unstable();
        } else {
            halt = Some(Halt::Problem(problem.into()));
        }
    }
}

async fn retry_part(
    app: &App,
    id: Uuid,
    number: usize,
    previous: Option<&Attempt>,
) -> sqlx::Result<Option<Attempt>> {
    let tries = previous.map_or(1, |a| a.tries + 1);
    let secs = crate::github::watch::secs;
    let Some(wait) = loops::backoff(tries, secs(15.0), secs(3840.0), Some(resume::TRIES)) else {
        return Ok(None);
    };
    let attempt = Attempt {
        tries,
        at: crate::attention::now() + (wait.ceil() as i64).max(1),
    };
    sqlx::query(
        "UPDATE leak_audits SET read_attempts=jsonb_set(read_attempts,ARRAY[$2],$3),
            tries=greatest(tries,$4) WHERE id=$1",
    )
    .bind(id)
    .bind(number.to_string())
    .bind(sqlx::types::Json(attempt))
    .bind(tries)
    .execute(&app.db)
    .await?;
    Ok(Some(attempt))
}

/// The first model of the row that can take this portion. None: it is made of
/// pictures, and no model in the row takes any.
async fn choose(
    app: &App,
    audit: &Audit,
    resting: &HashMap<String, Option<i64>>,
    pictures: bool,
) -> Result<Option<Lead>, Halt> {
    let (project, login) = (audit.project_id, audit.login.as_str());
    let Some(row) = models::standing(app, project, login, "AUD").await? else {
        return Err(Halt::Problem(defaults::CONNECT.into()));
    };
    let now = crate::attention::now();
    let mut leads: Vec<Lead> = Vec::new();
    for lead in row.leads() {
        let model = lead.model.as_deref();
        if !pictures || models::sees(app, login, &lead.provider, model).await == Some(true) {
            leads.push(lead.clone());
        }
    }
    if leads.is_empty() {
        return Ok(None);
    }
    let rests = |lead: &Lead| {
        let back = resting.get(&lead.meter());
        back.is_some_and(|back| back.is_none_or(|at| at > now))
    };
    let soonest = resting.values().flatten().min().copied();
    leads.retain(|lead| !rests(lead));
    let fallback = &row.fallback;
    let Some(left) = models::Policy::of(leads, fallback.allow_unknown, fallback.standard) else {
        return Err(Halt::Limit(soonest));
    };
    let home = connections::profile(app, login).await?;
    match reserve::free(app, login, home.as_deref(), &left).await? {
        reserve::Free::Lead(lead) => Ok(Some(lead)),
        reserve::Free::At(at) => Err(Halt::Limit(at.into_iter().chain(soonest).min())),
        reserve::Free::None(_) if !resting.is_empty() => Err(Halt::Limit(soonest)),
        reserve::Free::None(why) => Err(Halt::Problem(why)),
    }
}

/// One session over one portion. Its end is the portion's end: what it says
/// is not read. The name of the model that read it.
async fn session(
    app: &App,
    audit: &Audit,
    lead: &Lead,
    desk: Arc<tools::Reading>,
    prompt: String,
    cancel: &watch::Receiver<bool>,
) -> anyhow::Result<String> {
    let login = &audit.login;
    let opencode = if lead.provider == "opencode" {
        let model = lead.model.as_deref();
        Some(runner::opencode::Launch::new(app, login, None, model, Some(WALL)).await?)
    } else {
        None
    };
    let job = Job {
        profile: connections::profile(app, login).await?,
        opencode,
        timeout: Some(WALL),
        research: Some(Arc::new(Child::desk(desk))),
        ..Job::bare((&app.cfg.codex, &app.cfg.claude), "research", lead, prompt)
    };
    let (progress, _) = mpsc::channel(1);
    let readings = reserve::Readings::default();
    let result = runner::run(
        &job,
        runner::Phase::Direct,
        progress,
        readings.clone(),
        cancel.clone(),
    )
    .await;
    let _ = readings.flush(app, login, &lead.provider).await;
    result?;
    Ok(defaults::name(lead))
}

#[derive(Deserialize, Serialize)]
struct ModelSpan {
    name: String,
    from: usize,
    to: usize,
}

async fn shown_models(app: &App, id: Uuid) -> sqlx::Result<Vec<ModelSpan>> {
    let models: sqlx::types::Json<Vec<ModelSpan>> =
        sqlx::query_scalar("SELECT models FROM leak_audits WHERE id=$1")
            .bind(id)
            .fetch_one(&app.db)
            .await?;
    Ok(models.0)
}

fn note_model(models: &mut Vec<ModelSpan>, name: &str, number: usize) {
    models.push(ModelSpan {
        name: name.into(),
        from: number,
        to: number,
    });
    models.sort_by_key(|span| span.from);
    let mut spans: Vec<ModelSpan> = Vec::new();
    for span in models.drain(..) {
        match spans.last_mut() {
            Some(last) if last.name == span.name && last.to + 1 == span.from => last.to = span.to,
            _ => spans.push(span),
        }
    }
    *models = spans;
}

/// Note one completed session and its output, or pictures left unopened.
/// The counter is a count: there may be earlier portions still running.
async fn finished(
    app: &App,
    audit: &Audit,
    number: usize,
    index: &Index,
    portion: &Portion,
    model: Option<&str>,
    unseen: &[String],
) -> Result<(), Halt> {
    let mut tx = app.db.begin().await?;
    let Some((sqlx::types::Json(mut models), sqlx::types::Json(mut skipped))) = sqlx::query_as::<_, (
        sqlx::types::Json<Vec<ModelSpan>>,
        sqlx::types::Json<std::collections::BTreeMap<String, material::Skipped>>,
    )>("SELECT models,skipped FROM leak_audits WHERE id=$1 AND status='running' AND NOT cancel_requested FOR UPDATE")
        .bind(audit.id)
        .fetch_optional(&mut *tx)
        .await? else {
            return Err(Halt::Cancelled);
        };
    if let Some(name) = model {
        note_model(&mut models, name, number + 1);
    }
    if !unseen.is_empty() {
        let skipped = skipped.entry("unseen pictures".into()).or_default();
        skipped.count += unseen.len();
        skipped.names.extend_from_slice(unseen);
    }
    sqlx::query(
        "UPDATE leak_audits SET portion=portion+1,given=given||$2,models=$3,skipped=$4,problem=NULL,
           read=read||jsonb_build_object(
             'full_parts',coalesce((read->>'full_parts')::int,0)+$5::int,
             'images_read',coalesce((read->>'images_read')::int,0)+$6::int,
             'values_read',coalesce((read->>'values_read')::int,0)+$7::int),
           read_attempts=read_attempts-$8::text,
           tries=coalesce((SELECT max((value->>'tries')::int) FROM jsonb_each(read_attempts-$8::text)),0)
         WHERE id=$1",
    )
    .bind(audit.id)
    .bind(index.given(portion))
    .bind(sqlx::types::Json(models))
    .bind(sqlx::types::Json(skipped))
    .bind(i32::from(model.is_some() && !portion.pictures && !portion.values))
    .bind(if portion.pictures { (portion.blocks.len() - unseen.len()) as i32 } else { 0 })
    .bind(i32::from(model.is_some() && portion.values))
    .bind(number.to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed_in(What::project(audit.project_id).on(About::Releases));
    Ok(())
}

fn unopened(
    folder: &Folder,
    index: &Index,
    portion: &Portion,
    opened: &HashSet<usize>,
) -> anyhow::Result<Vec<String>> {
    if !portion.pictures {
        return Ok(Vec::new());
    }
    portion
        .blocks
        .iter()
        .filter(|id| !opened.contains(id))
        .map(|&id| Ok(folder.block(index, id)?.at(None).place))
        .collect()
}

// ---------------------------------------------------------------------------
// What a person sees and does.

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    release_id: Option<Uuid>,
    repository: String,
    status: String,
    step: String,
    portion: i32,
    portions: i32,
    read: Value,
    skipped: Value,
    models: Value,
    problem: Option<String>,
    cancel_requested: bool,
    found: i64,
    open: bool,
    version: Option<String>,
    admin: bool,
    at: i64,
    retry: Option<i64>,
}

const ROW: &str = "SELECT a.id,a.release_id,a.repository,a.status,a.step,a.portion,a.portions,a.read,a.skipped,a.models,a.problem,
        a.cancel_requested,audit_found(a) AS found,EXISTS(SELECT FROM leak_findings f
            WHERE a.id=ANY(f.audits) AND f.status='open' AND f.real IS NOT FALSE) AS open,
        (SELECT version FROM releases v WHERE v.id=a.release_id) AS version,m.role='admin' AS admin,
        run_ms(coalesce(a.finished_at,a.created_at)) AS at,
        CASE WHEN a.retry_at>now() THEN run_ms(a.retry_at) END AS retry
    FROM leak_audits a JOIN members m ON m.project_id=a.project_id AND m.login=$1
    WHERE audit_visible(a,$1)";

impl Row {
    fn view(&self) -> Value {
        let live = matches!(self.status.as_str(), "waiting" | "running");
        json!({
            "id": self.id, "release": self.release_id, "status": self.status, "step": self.step,
            "portion": self.portion, "portions": self.portions, "problem": self.problem,
            "found": self.found, "open": self.open, "at": self.at, "retry": self.retry.filter(|_| live),
            "stopping": self.cancel_requested,
            "can": {"stop": live && !self.cancel_requested, "again": self.admin && self.status == "failed"},
        })
    }
}

/// The audit of each of these releases, and the latest one without a release.
/// With them, whether this person can start one now.
pub(crate) async fn beside(app: &App, project: Uuid, login: &str) -> sqlx::Result<Value> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT * FROM (SELECT DISTINCT ON (release_id) * FROM ({ROW} AND a.project_id=$2) x
         ORDER BY release_id,at DESC) y ORDER BY at DESC LIMIT 21"
    ))
    .bind(login)
    .bind(project)
    .fetch_all(&app.db)
    .await?;
    let ready: bool = sqlx::query_scalar(
        "SELECT m.role='admin' AND EXISTS(SELECT FROM github_projects g WHERE g.project_id=$1 AND g.repository<>'' AND g.private IS NOT TRUE)
            AND NOT EXISTS(SELECT FROM leak_audits a WHERE a.project_id=$1 AND a.status IN ('waiting','running'))
         FROM members m WHERE m.project_id=$1 AND m.login=$2",
    )
    .bind(project)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(json!({"list": rows.iter().map(Row::view).collect::<Vec<_>>(), "ready": ready}))
}

async fn one(app: &App, login: &str, id: Uuid) -> Api<Row> {
    sqlx::query_as(&format!("{ROW} AND a.id=$2"))
        .bind(login)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(missing)
}

/// Audit now: everything since the last audit, without a release.
async fn start(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, true).await?;
    let (repository, private) = sqlx::query_as::<_, (String, bool)>(
        "SELECT repository,private IS TRUE FROM github_projects WHERE project_id=$1 AND repository<>''",
    )
    .bind(project)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict("Connect the project to GitHub first."))?;
    if private {
        return Err(conflict("The repository is private."));
    }
    let added = sqlx::query(
        "INSERT INTO leak_audits(project_id,repository,login) SELECT $1,$2,$3
         WHERE NOT EXISTS(SELECT FROM leak_audits WHERE project_id=$1 AND status IN ('waiting','running'))
         ON CONFLICT DO NOTHING",
    )
    .bind(project)
    .bind(repository)
    .bind(&login)
    .execute(&app.db)
    .await?;
    if added.rows_affected() == 0 {
        return Err(conflict("An audit is under way already."));
    }
    WAKE.notify_one();
    told(&app, project);
    Ok(Json(beside(&app, project, &login).await?))
}

async fn report(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let row = one(&app, &login, id).await?;
    let seen = sqlx::query(
        "UPDATE leak_audits SET seen_by=seen_by||$2::text WHERE id=$1 AND status='done' AND $2<>ALL(seen_by)",
    )
    .bind(id)
    .bind(&login)
    .execute(&app.db)
    .await?;
    if seen.rows_affected() == 1 {
        app.private_changed_in(&login, What::about(About::Attention));
    }
    let found = findings::shown(&app.db, &login, Some(id), None).await?;
    let mut view = row.view();
    view["repository"] = json!(row.repository);
    view["version"] = json!(row.version);
    view["read"] = row.read;
    view["skipped"] = row.skipped;
    view["models"] = row.models;
    view["findings"] = found.iter().map(findings::Shown::view).collect();
    Ok(Json(view))
}

async fn stop(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    one(&app, &login, id).await?;
    sqlx::query(
        "UPDATE leak_audits SET cancel_requested=true WHERE id=$1 AND status IN ('waiting','running')",
    )
    .bind(id)
    .execute(&app.db)
    .await?;
    WAKE.notify_one();
    let project = project(&app, id).await?;
    told(&app, project);
    Ok(Json(json!({"ok": true})))
}

async fn project(app: &App, id: Uuid) -> sqlx::Result<Uuid> {
    sqlx::query_scalar("SELECT project_id FROM leak_audits WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await
}

/// A failed audit goes on where it stopped. It counts for the same person,
/// or for this one where that person left.
async fn again(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    one(&app, &login, id).await?;
    let project = project(&app, id).await?;
    access(&app, project, &login, true).await?;
    let gone = sqlx::query(
        "UPDATE leak_audits a SET status='waiting',step='collect',tries=0,read_attempts='{}',crashes=0,problem=NULL,retry_at=NULL,finished_at=NULL,
            login=CASE WHEN EXISTS(SELECT FROM members m WHERE m.project_id=a.project_id AND m.login=a.login)
                THEN a.login ELSE $2 END
         WHERE id=$1 AND status='failed' AND NOT EXISTS(
            SELECT FROM leak_audits o WHERE o.project_id=a.project_id AND o.status IN ('waiting','running'))",
    )
    .bind(id)
    .bind(&login)
    .execute(&app.db)
    .await?;
    if gone.rows_affected() == 0 {
        return Err(conflict("An audit is under way already."));
    }
    WAKE.notify_one();
    told(&app, project);
    Ok(Json(json!({"ok": true})))
}

/// An admin took care of a finding.
async fn done(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    settle(&app, &login, id, "done").await
}

/// An admin says this value may stand there. Later audits and the check
/// before GitHub let it through (`boundary::remember`).
async fn not_a_leak(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    settle(&app, &login, id, "not_leak").await
}

async fn settle(app: &App, login: &str, id: Uuid, status: &str) -> Api {
    let (project, repository, digest, kind) =
        sqlx::query_as::<_, (Uuid, String, Option<String>, String)>(
            "SELECT project_id,repository,digest,kind FROM leak_findings f WHERE id=$1 AND leak_visible(f,$2)",
        )
        .bind(id)
        .bind(login)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(missing)?;
    access(app, project, login, true).await?;
    let mut tx = app.db.begin().await?;
    if status == "not_leak" {
        let digest = digest.ok_or_else(|| conflict("A vault value is always a leak."))?;
        boundary::remember(&mut *tx, &repository, &digest, &kind, login).await?;
    }
    sqlx::query(
        "UPDATE leak_findings SET status=$2,settled_by=$3,settled_at=now() WHERE id=$1 AND status='open'",
    )
    .bind(id)
    .bind(status)
    .bind(login)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    told(app, project);
    let row = findings::shown(&app.db, login, None, Some(id)).await?;
    Ok(Json(
        json!({"finding": row.first().map(findings::Shown::view)}),
    ))
}

/// Open findings for Check in.
pub(crate) async fn open(db: &sqlx::PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    let rows = findings::shown(db, login, None, None).await?;
    Ok(rows.iter().map(findings::Shown::view).collect())
}

/// Where a project's audit stands, as its mark says it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sign {
    /// Findings are open.
    Leak,
    Failed,
    /// Nothing found, and this person has not opened the report.
    Clear,
}

/// One sign per project for the attention badge, and since when.
pub(crate) async fn attention(
    db: &sqlx::PgPool,
    login: &str,
) -> sqlx::Result<Vec<(Uuid, Sign, i64)>> {
    findings::close_rotated(db).await?;
    /// Open findings since, what the last audit came to, and when.
    type Row = (Uuid, Option<i64>, Option<String>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.project_id,w.since,a.sign,a.at FROM members m
         LEFT JOIN LATERAL (SELECT floor(extract(epoch FROM min(created_at)))::bigint AS since FROM waiting
            WHERE login=$1 AND kind='leak' AND project_id=m.project_id) w ON true
         LEFT JOIN LATERAL (
            SELECT CASE a.status WHEN 'failed' THEN 'failed'
                WHEN 'done' THEN CASE WHEN $1<>ALL(a.seen_by) AND audit_found(a)=0 THEN 'clear' END END AS sign,
                floor(extract(epoch FROM a.finished_at))::bigint AS at
            FROM (SELECT * FROM leak_audits l WHERE l.project_id=m.project_id ORDER BY l.created_at DESC LIMIT 1) a
            WHERE audit_visible(a,$1)) a ON true
         WHERE m.login=$1 AND (w.since IS NOT NULL OR a.sign IS NOT NULL)
         ORDER BY m.project_id",
    )
    .bind(login)
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for (project, since, sign, at) in rows {
        if let Some(since) = since {
            out.push((project, Sign::Leak, since));
        }
        match sign.as_deref() {
            Some("failed") => out.push((project, Sign::Failed, at.unwrap_or_default())),
            Some("clear") => out.push((project, Sign::Clear, at.unwrap_or_default())),
            _ => {}
        }
    }
    Ok(out)
}
