//! Pins in the database and bringing machines to them. A Check on a machine
//! starts this in the background: read the live list (at most every ten
//! minutes), adopt a newer patch within the pinned minor, hold a newer minor
//! or major for the owner's Use, then install the pin if the machine lacks
//! it. A failure keeps the installed version working.
use super::{
    browser,
    catalog::{self, Component, Source, Version},
    fetch::{self, Problem, Upstream},
    outcome_message,
};
use crate::{
    App,
    changes::{About, What},
    environments::boxes::exclusion,
    runner::dev::{Machine, MachineBusy},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use uuid::Uuid;

/// One download or listing at a time, server-wide.
static FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Machines with an install running now.
static INSTALLING: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);
/// How long a read of the live list stays good.
const LISTING: &str = "10 minutes";
/// How long a machine may take to receive and run an installer.
const INSTALL: Duration = Duration::from_secs(20 * 60);

pub fn installing(machine: Uuid) -> bool {
    INSTALLING
        .lock()
        .expect("install registry")
        .contains(&machine)
}

struct Running(Uuid);
impl Running {
    fn start(machine: Uuid) -> Option<Self> {
        let fresh = INSTALLING.lock().expect("install registry").insert(machine);
        // Built only when it is ours: dropping one locks INSTALLING and ends
        // the install.
        fresh.then(|| Self(machine))
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        INSTALLING.lock().expect("install registry").remove(&self.0);
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    version: String,
    sha256: String,
    size: i64,
    signer: String,
    source: String,
    pinned_by: String,
    /// Epoch seconds.
    pinned_at: i64,
}

pub struct Pin {
    pub version: Version,
    pub sha256: String,
    pub size: i64,
    pub signer: String,
    pub source: String,
    pub pinned_by: String,
    pub pinned_at: i64,
}

pub async fn current(db: &sqlx::PgPool, c: &Component) -> sqlx::Result<Pin> {
    let row: Row = sqlx::query_as(
        "SELECT version,sha256,size,signer,source,pinned_by,extract(epoch FROM pinned_at)::bigint AS pinned_at
         FROM component_pins WHERE component=$1 AND platform=$2 AND state='current'",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .fetch_one(db)
    .await?;
    Ok(Pin {
        version: Version::parse(&row.version).ok_or(sqlx::Error::RowNotFound)?,
        sha256: row.sha256,
        size: row.size,
        signer: row.signer,
        source: row.source,
        pinned_by: row.pinned_by,
        pinned_at: row.pinned_at,
    })
}

/// Record the bundled pins. A Subfloor release that ships a newer pin than
/// the stored one moves the stored one to previous; a newer pin the owner
/// adopted stays. A bundled pin whose hashes a maintainer recorded since
/// (same version, new hash) replaces the earlier bundled one.
pub async fn seed(db: &sqlx::PgPool, state: &std::path::Path) -> sqlx::Result<()> {
    browser::init(state);
    for c in catalog::all() {
        let mut tx = db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(1820103372)")
            .execute(&mut *tx)
            .await?;
        let stored = sqlx::query_as::<_, (String, String, String)>(
            "SELECT version,sha256,source FROM component_pins WHERE component=$1 AND platform=$2 AND state='current'",
        )
        .bind(&c.id)
        .bind(&c.platform)
        .fetch_optional(&mut *tx)
        .await?;
        let outdated = stored.as_ref().is_none_or(|(version, sha256, source)| {
            Version::parse(version).is_none_or(|v| {
                v < c.version || (v == c.version && source == "bundled" && *sha256 != c.sha256)
            })
        });
        if outdated {
            pin(
                &mut tx,
                c,
                c.version,
                &c.sha256,
                c.size as i64,
                "bundled",
                "bundled",
            )
            .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

async fn pin(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    c: &Component,
    version: Version,
    sha256: &str,
    size: i64,
    source: &str,
    by: &str,
) -> sqlx::Result<()> {
    let revision = sqlx::query_scalar::<_, i64>(
        "UPDATE component_pins SET state='previous' WHERE component=$1 AND platform=$2 AND state='current'
         RETURNING revision",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(0);
    sqlx::query(
        "INSERT INTO component_pins(component,platform,version,sha256,size,signer,source,pinned_by,state,revision)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,'current',$9)",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .bind(version.to_string())
    .bind(sha256)
    .bind(size)
    .bind(&c.signer)
    .bind(source)
    .bind(by)
    .bind(revision + 1)
    .execute(&mut **tx)
    .await?;
    // A held release at or below the new pin is no longer newer.
    sqlx::query(
        "UPDATE component_listings SET newer=NULL WHERE component=$1 AND platform=$2
           AND newer IS NOT NULL AND string_to_array(newer,'.')::int[] <= string_to_array($3,'.')::int[]",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .bind(version.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn set_problem(app: &App, c: &Component, problem: Option<(Problem, Option<Version>)>) {
    let result = sqlx::query(
        "INSERT INTO component_listings(component,platform,problem,problem_version) VALUES($1,$2,$3,$4)
         ON CONFLICT(component,platform) DO UPDATE SET problem=excluded.problem,problem_version=excluded.problem_version",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .bind(problem.map(|p| p.0.code()))
    .bind(problem.and_then(|p| p.1).map(|v| v.to_string()))
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        eprintln!("Component listing not saved: {e}");
    }
}

/// A download or listing failure, in the server log only.
fn log(c: &Component, what: &str, p: Problem) {
    eprintln!("Component {} {what}: {}", c.id, p.code());
}

async fn record(
    c: &Component,
    pinned: Version,
    by: &str,
    fetched: &fetch::Fetched,
    app: &App,
) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    pin(
        &mut tx,
        c,
        pinned,
        &fetched.sha256,
        fetched.size as i64,
        "adopted",
        by,
    )
    .await?;
    tx.commit().await?;
    let keep = sqlx::query_scalar::<_, String>(
        "SELECT version FROM component_pins WHERE component=$1 AND platform=$2
         ORDER BY state='current' DESC,id DESC LIMIT 2",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .fetch_all(&app.db)
    .await?;
    fetch::prune(&app.cfg.state, c, &keep).await;
    Ok(())
}

/// Read the live list when it is older than ten minutes. A newer patch
/// within the pinned minor is fetched, verified and pinned here; a newer
/// minor or major is remembered for the owner.
async fn refresh(app: &App, upstream: &Upstream, c: &Component, pool_desktop: bool) -> sqlx::Result<()> {
    let due = sqlx::query_scalar::<_, bool>(&format!(
        "SELECT NOT EXISTS(SELECT FROM component_listings WHERE component=$1 AND platform=$2
           AND checked_at > clock_timestamp()-interval '{LISTING}')"
    ))
    .bind(&c.id)
    .bind(&c.platform)
    .fetch_one(&app.db)
    .await?;
    if !due {
        return Ok(());
    }
    let releases = upstream.releases(c).await;
    let listing = sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "INSERT INTO component_listings(component,platform,checked_at) VALUES($1,$2,clock_timestamp())
         ON CONFLICT(component,platform) DO UPDATE SET checked_at=excluded.checked_at
         RETURNING problem,problem_version",
    )
    .bind(&c.id)
    .bind(&c.platform)
    .fetch_one(&app.db)
    .await?;
    let releases = match releases {
        Ok(r) => r,
        Err(p) => {
            log(c, "release list", p);
            set_problem(app, c, Some((p, None))).await;
            return Ok(());
        }
    };
    let current = current(&app.db, c).await?;
    let mut plan = catalog::plan(current.version, &releases);
    if pool_desktop {
        plan.adopt = plan.adopt.max(plan.held.take());
    } else if !c.auto_patch() {
        // Every newer release waits for the owner's Use.
        plan.held = plan.held.max(plan.adopt.take());
    }
    sqlx::query("UPDATE component_listings SET newer=$3 WHERE component=$1 AND platform=$2")
        .bind(&c.id)
        .bind(&c.platform)
        .bind(plan.held.map(|v| v.to_string()))
        .execute(&app.db)
        .await?;
    let Some(next) = plan.adopt else {
        // Keep only a refusal of the pinned version itself: nothing newer replaced it.
        let pinned = listing.1.as_deref() == Some(&current.version.to_string());
        if listing.0.is_some() && (listing.0.as_deref() == Some("unreachable") || !pinned) {
            set_problem(app, c, None).await;
        }
        return Ok(());
    };
    // A release already refused is not fetched again until a newer one appears.
    if listing.0.as_deref().is_some_and(|p| p != "unreachable")
        && listing.1.as_deref() == Some(&next.to_string())
    {
        return Ok(());
    }
    match upstream.download(&app.cfg.state, c, next, None).await {
        Ok(fetched) => {
            record(c, next, "auto", &fetched, app).await?;
            set_problem(app, c, None).await;
        }
        Err(p) => {
            log(c, "patch release", p);
            set_problem(app, c, Some((p, Some(next)))).await;
        }
    }
    Ok(())
}

pub enum AdoptError {
    NotListed,
    Fetch(Problem),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for AdoptError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// The owner's Use of a newer release from the live list.
pub async fn adopt(app: &App, c: &Component, version: Version, by: &str) -> Result<(), AdoptError> {
    let _one = FETCH.lock().await;
    let pin = current(&app.db, c).await?;
    if version == pin.version {
        return Ok(());
    }
    let upstream = Upstream::new().map_err(|_| AdoptError::Fetch(Problem::Unreachable))?;
    let listed = match upstream.releases(c).await {
        Ok(r) => r,
        Err(p) => {
            log(c, "release list", p);
            set_problem(app, c, Some((p, None))).await;
            return Err(AdoptError::Fetch(p));
        }
    };
    if version <= pin.version || !listed.contains(&version) {
        return Err(AdoptError::NotListed);
    }
    match upstream.download(&app.cfg.state, c, version, None).await {
        Ok(fetched) => {
            record(c, version, by, &fetched, app).await?;
            set_problem(app, c, None).await;
            Ok(())
        }
        Err(p) => {
            log(c, "adopted release", p);
            set_problem(app, c, Some((p, Some(version)))).await;
            Err(AdoptError::Fetch(p))
        }
    }
}

/// Whether a project on this machine has enabled the component's pack.
/// Desktop control goes on every Windows machine; the browsers only where
/// a project uses them.
async fn wanted(app: &App, machine: &Machine, c: &Component) -> sqlx::Result<bool> {
    if c.desktop() {
        return Ok(machine.kind != "local");
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM dev_environments WHERE machine_id=$1 AND $2=ANY(packs))",
    )
    .bind(machine.id)
    .bind(&c.pack)
    .fetch_one(&app.db)
    .await
}

/// After a Check: bring this machine's components to their pins, in the
/// background. The Check itself has already been answered and saved.
pub fn ensure(app: &App, machine: Machine, observation: &Value) {
    if observation["runner"] != true || observation["busy"] == true {
        return;
    }
    let candidates: Vec<_> = catalog::for_platform(&machine.platform).collect();
    if candidates.is_empty() {
        return;
    }
    let Some(running) = Running::start(machine.id) else {
        return;
    };
    let app = app.clone();
    let observation = observation.clone();
    tokio::spawn(async move {
        let _running = running;
        let mut changed = false;
        let mut wanted_here = Vec::new();
        for c in candidates {
            match wanted(&app, &machine, c).await {
                Ok(true) if c.desktop() || browser::supported(&observation) => wanted_here.push(c),
                Ok(true) => {}
                Ok(false) => {}
                Err(e) => eprintln!("Component {} upkeep stopped: {e}", c.id),
            }
        }
        for c in wanted_here {
            match bring(&app, &machine, &observation, c).await {
                Ok(sent) => changed |= sent,
                Err(e) => eprintln!("Component {} upkeep stopped: {e}", c.id),
            }
        }
        let mut latest = observation;
        if changed && let Ok(probe) = exclusion::acquire(&app, exclusion::Work::Request, || async {
            let _check = exclusion::reserve(&app.db, machine.id, None).await?;
            machine.free_runner(&app.cfg.state, true).await
        }).await {
            if let Ok(mut tx) = app.db.begin().await
                && crate::environments::setup::save(&mut tx, &machine, &probe, None)
                    .await
                    .is_ok()
            {
                let _ = tx.commit().await;
                latest = probe;
            }
        }
        drop(_running);
        let desktop = &latest["components"]["dos-win-mcp"];
        if let Some(version) = desktop["version"].as_str()
            && let Err(e) = crate::environments::broker::prove_pool_desktop(&app, &machine, version).await
        {
            eprintln!("Windows desktop setup check stopped: {e}");
        }
        app.changed_in(What::about(About::Machines));
    });
}

/// Start upkeep for the machine a run is about to use, from its last saved
/// observation, so the browsers are ready by the time its checks run.
pub async fn prepare(app: &App, machine_id: Uuid) {
    let found = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE id=$1")
        .bind(machine_id)
        .fetch_optional(&app.db)
        .await;
    let saved =
        sqlx::query_scalar::<_, Option<Value>>("SELECT observation FROM dev_machines WHERE id=$1")
            .bind(machine_id)
            .fetch_optional(&app.db)
            .await;
    if let (Ok(Some(machine)), Ok(Some(Some(observation)))) = (found, saved) {
        ensure(app, machine, &observation);
    }
}

/// Returns whether an installer was sent to the machine.
async fn bring(
    app: &App,
    machine: &Machine,
    observation: &Value,
    c: &Component,
) -> anyhow::Result<bool> {
    if matches!(c.source, Source::Playwright { .. }) {
        return bring_browsers(app, machine, observation, c).await;
    }
    let upstream = Upstream::new()?;
    let pool_desktop = c.desktop() && sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_boxes b LEFT JOIN box_aliases a ON a.box_id=b.machine_id
            WHERE b.live AND (b.machine_id=$1 OR a.machine_id=$1))",
    ).bind(machine.id).fetch_one(&app.db).await?;
    let (pin, path) = {
        let _one = FETCH.lock().await;
        refresh(app, &upstream, c, pool_desktop).await?;
        let pin = current(&app.db, c).await?;
        let installed = observation["components"][&c.id]["version"].as_str();
        if installed == Some(pin.version.to_string().as_str()) {
            return Ok(false);
        }
        let size = pin.size as u64;
        let path = match fetch::cached(&app.cfg.state, c, pin.version, &pin.sha256, size).await {
            Some(path) => path,
            None => {
                let refused = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM component_listings WHERE component=$1 AND platform=$2
                       AND problem IN ('checksum','invalid') AND problem_version=$3)",
                )
                .bind(&c.id)
                .bind(&c.platform)
                .bind(pin.version.to_string())
                .fetch_one(&app.db)
                .await?;
                if refused {
                    return Ok(false);
                }
                match upstream
                    .download(&app.cfg.state, c, pin.version, Some((&pin.sha256, size)))
                    .await
                {
                    Ok(fetched) => {
                        set_problem(app, c, None).await;
                        fetched.path
                    }
                    Err(p) => {
                        log(c, "pinned release", p);
                        set_problem(app, c, Some((p, Some(pin.version)))).await;
                        return Ok(false);
                    }
                }
            }
        };
        (pin, path)
    };
    let header = json!({"protocol": 1, "operation": "component", "machine": machine.id, "id": c.id,
        "version": pin.version.to_string(), "sha256": pin.sha256, "size": pin.size, "signer": pin.signer});
    let reply = install(app, machine, &header, &[(path, pin.size as u64)]).await?;
    settle(app, machine, c, pin.version, reply).await?;
    Ok(true)
}

/// The browsers: the pin's manifest and every archive from the verified
/// cache (downloading what is missing), then the runner's unpack or, on
/// Local, the same unpack on the server itself.
async fn bring_browsers(
    app: &App,
    machine: &Machine,
    observation: &Value,
    c: &Component,
) -> anyhow::Result<bool> {
    let upstream = Upstream::new()?;
    let state = &app.cfg.state;
    let (pin, header, files) = {
        let _one = FETCH.lock().await;
        refresh(app, &upstream, c, false).await?;
        let pin = current(&app.db, c).await?;
        let installed = observation["components"][&c.id]["version"].as_str();
        if installed == Some(pin.version.to_string().as_str())
            || browser::unavailable(c, &pin.sha256)
        {
            return Ok(false);
        }
        let cached = match browser::manifest(state, c, pin.version, &pin.sha256).await {
            Some(m) => browser::cached_archives(state, c, &m).await.map(|f| (m, f)),
            None => None,
        };
        let (manifest, files) = match cached {
            Some(found) => found,
            None => {
                let refused = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM component_listings WHERE component=$1 AND platform=$2
                       AND problem IN ('checksum','invalid') AND problem_version=$3)",
                )
                .bind(&c.id)
                .bind(&c.platform)
                .bind(pin.version.to_string())
                .fetch_one(&app.db)
                .await?;
                if refused {
                    return Ok(false);
                }
                let fetched = upstream
                    .download(state, c, pin.version, Some((&pin.sha256, pin.size as u64)))
                    .await;
                if let Err(p) = fetched {
                    log(c, "pinned release", p);
                    set_problem(app, c, Some((p, Some(pin.version)))).await;
                    return Ok(false);
                }
                set_problem(app, c, None).await;
                let manifest = browser::manifest(state, c, pin.version, &pin.sha256)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("manifest missing after download"))?;
                let files = browser::cached_archives(state, c, &manifest)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("archives missing after download"))?;
                (manifest, files)
            }
        };
        let header = browser::header(machine.id, &manifest, &pin.sha256);
        (pin, header, files)
    };
    let reply = if machine.kind == "local" {
        tokio::time::timeout(INSTALL, browser::install_local(state, header, &files)).await
    } else {
        install(app, machine, &header, &files).await?
    };
    settle(app, machine, c, pin.version, reply).await?;
    Ok(true)
}

async fn install(
    app: &App,
    machine: &Machine,
    header: &Value,
    files: &[(PathBuf, u64)],
) -> anyhow::Result<Result<anyhow::Result<Value>, tokio::time::error::Elapsed>> {
    exclusion::acquire(app, exclusion::Work::Request, || async {
        let _check = exclusion::reserve(&app.db, machine.id, None).await?;
        let reply = tokio::time::timeout(
            INSTALL, machine.install_component(&app.cfg.state, header.clone(), files),
        ).await;
        if let Ok(Ok(value)) = &reply {
            // Another operation holds the runner. An add-on that is in use is
            // a result: recorded below, tried again at the next check.
            MachineBusy::check(value)?;
        }
        Ok(reply)
    }).await
}

/// Record an install attempt. Keep the runner reply diagnostic if the exchange failed.
async fn settle(
    app: &App,
    machine: &Machine,
    c: &Component,
    version: Version,
    reply: Result<anyhow::Result<Value>, tokio::time::error::Elapsed>,
) -> sqlx::Result<()> {
    let wanted = version.to_string();
    let mut diagnostic = None;
    let (outcome, error) = match reply {
        Ok(Ok(v)) => {
            let r = &v["component"];
            let installed = r["installed_version"].as_str() == Some(wanted.as_str());
            match r["outcome"].as_str() {
                Some("installed") if installed && r["elevated"] == true => ("elevated", None),
                Some("installed") if installed => ("installed", None),
                Some("busy") => ("busy", None),
                Some("checksum") => ("checksum", None),
                Some("signer") => ("signer", None),
                _ => (
                    "failed",
                    r["error"]
                        .as_str()
                        .map(|s| s.chars().take(200).collect::<String>()),
                ),
            }
        }
        Ok(Err(error)) => {
            let private = [app.cfg.state.to_str().unwrap_or_default(), machine.address()];
            let message = crate::runner::boxes::output_tail(&error.to_string(), &private);
            diagnostic = Some(message.trim_start().to_owned());
            ("failed", None)
        }
        Err(_) => {
            diagnostic = Some("The add-on install timed out.".to_owned());
            ("failed", None)
        }
    };
    if let Some(e) = error {
        // Tool text stays in the server log.
        eprintln!(
            "Component {} install on {}: {outcome}: {e}",
            c.id, machine.id
        );
    }
    let detail = diagnostic.as_deref().unwrap_or_else(|| {
        if outcome == "installed" { "" } else { outcome_message(outcome) }
    });
    sqlx::query(
        "INSERT INTO component_installs(machine_id,component,version,outcome,detail) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(machine.id)
    .bind(&c.id)
    .bind(wanted)
    .bind(outcome)
    .bind(detail)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The browsers' prepared folder for a test box at take: Local's unpacked
/// copy at the pin, prepared first when needed. None when the pin cannot be
/// used or the download fails; the take goes ahead without the add-on.
pub async fn browsers_for_box(app: &App) -> Option<(browser::Prepared, PathBuf, String, u64)> {
    let c = browser::component()?;
    let state = &app.cfg.state;
    let pin = current(&app.db, c).await.ok()?;
    if browser::unavailable(c, &pin.sha256) {
        return None;
    }
    let ready = |p: &browser::Prepared| p.version == pin.version && p.sha256 == pin.sha256;
    if !browser::local().is_some_and(|p| ready(&p)) {
        let local = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE kind='local'")
            .fetch_optional(&app.db)
            .await
            .ok()??;
        let seen = json!({"components": {}});
        if let Err(e) = bring_browsers(app, &local, &seen, c).await {
            eprintln!("Component {} for a test box: {e}", c.id);
        }
    }
    let prepared = browser::local().filter(|p| ready(p))?;
    match browser::box_tarball(state, c, &prepared).await {
        Ok((path, sha, size)) => Some((prepared, path, sha, size)),
        Err(e) => {
            eprintln!("Component {} for a test box: {e:#}", c.id);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a thread of its own: the fault this guards against hangs.
    #[test]
    fn a_second_install_is_refused_and_leaves_the_first_in_place() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let machine = Uuid::from_u128(0x5f);
            let first = Running::start(machine);
            let refused = Running::start(machine).is_none() && installing(machine);
            drop(first);
            let _ = done.send(refused && !installing(machine) && Running::start(machine).is_some());
        });
        assert_eq!(wait.recv_timeout(Duration::from_secs(60)), Ok(true));
    }
}
