//! The host's side of every lease: promote the queue, prepare a box for its
//! holder, end leases at the end of their work or on heartbeat loss, and
//! release the machine. One driver per server resumes interrupted host work.
use super::{
    exclusion, images, inventory, power,
    release::{Readiness, Requirements},
    rules::{self, Ending, Phase},
    snapshot::{self, Stop, Vm},
};
use crate::{
    Api, App,
    changes::{About, What},
    conflict,
    loops::{On, REST, run_loop, waits},
    runner::{
        boxes::{self as transport, Facts, Outcome, Target},
        client::Fault,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

#[cfg(test)]
mod queue_tests;

/// The authority behind a queue row or lease (alias x). A heartbeat
/// cannot keep a cancelled request or a removed member's access alive.
pub(super) const LIVE: &str = "box_authorized(x.project_id,x.login,x.role,x.run_id,x.release_id,
        x.grant_id,x.environment_revision,false)
        AND NOT EXISTS(SELECT FROM box_queue cancelled WHERE cancelled.run_id=x.run_id
          AND cancelled.request_key=x.request_key AND cancelled.status='cancelled')";

pub const NO_ANSWER: &str = "The test box did not answer. Try again later.";
pub const NEEDS_LOOK: &str = "This test box needs attention. The host keeps waiting requests until it can verify a clean handoff.";
pub const NO_CLIENT: &str =
    "The server could not start its connection to the test box. The server log has the reason.";
pub const NOT_LET_IN: &str =
    "The test box refused the connection. Check its Tailscale SSH rule and account.";
pub(crate) const NOT_LENT: &str = "This release needs a box with a Unix release runner.";

/// What people and agents read when a box could not be used. `silent` is for
/// a box that did not answer at all.
pub fn unreached(fault: Fault, silent: &'static str) -> &'static str {
    match fault {
        Fault::Client => NO_CLIENT,
        Fault::Refused => NOT_LET_IN,
        Fault::NoAnswer => silent,
    }
}

/// Between two looks while a loan or a request is open: a heartbeat ends.
const OPEN: Duration = Duration::from_secs(2);

static WAKE: Notify = Notify::const_new();
static FREED: Notify = Notify::const_new();
static BUSY: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

/// Ask the driver to look at leases and queues now.
pub fn poke() {
    WAKE.notify_one();
}

/// Host work on a box runs to its end, also when whoever asked for it has
/// gone: a closed page or a stopped turn must not leave a VM halfway.
pub async fn whole<T: Send + 'static>(
    work: impl Future<Output = Api<T>> + Send + 'static,
) -> Api<T> {
    tokio::spawn(work).await.unwrap_or_else(|_| {
        Err(conflict(
            "The host could not finish this. Check the test box.",
        ))
    })
}

/// Exclusive host work on one box in this process. Released on drop.
pub struct Claim(pub(super) Uuid);
impl Claim {
    pub fn take(machine: Uuid) -> Option<Self> {
        let fresh = BUSY.lock().expect("box claims").insert(machine);
        // Built only when it is ours: dropping a claim locks BUSY and frees
        // the box.
        fresh.then(|| Self(machine))
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        BUSY.lock().expect("box claims").remove(&self.0);
        FREED.notify_waiters();
        poke();
    }
}
pub(crate) fn busy(machine: Uuid) -> bool {
    BUSY.lock().expect("box claims").contains(&machine)
}
/// Until no host work holds the box.
pub(super) async fn freed(machine: Uuid) {
    loop {
        let mut freed = std::pin::pin!(FREED.notified());
        // Listen before looking, or a claim dropped in between is missed.
        freed.as_mut().enable();
        if !busy(machine) {
            return;
        }
        freed.await;
    }
}

pub async fn event(
    app: &App,
    machine: Uuid,
    kind: &str,
    lease: Option<Uuid>,
    run: Option<Uuid>,
    detail: Value,
) {
    let result = sqlx::query(
        "INSERT INTO box_events(machine_id,kind,lease_id,run_id,request_key,project_id,login,detail)
         SELECT $1,$2,$3,$4,coalesce(($5->>'request_key')::uuid,l.request_key),l.project_id,l.login,$5-'request_key'
         FROM (SELECT 1) one LEFT JOIN box_leases l ON l.id=$3",
    )
    .bind(machine)
    .bind(kind)
    .bind(lease)
    .bind(run)
    .bind(&detail)
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        eprintln!("Could not record a test box event: {e}");
    }
}

pub async fn driver(app: App, stop: watch::Receiver<bool>) {
    let seen = inventory::watch(&app);
    let hears = [About::Machines, About::Work, About::Queue];
    let loans = run_loop(
        &app,
        stop,
        On {
            name: "Test boxes",
            hears: &hears,
            wake: Some(&WAKE),
        },
        (Instant::now(), WakeRequests::default()),
        |app, _, (look, awake)| {
            Box::pin(async move {
                if *look <= Instant::now() {
                    *look = Instant::now() + power::every();
                    power::spawn_pass(app);
                }
                let next = look.saturating_duration_since(Instant::now());
                let open = if tick(app, awake).await? { OPEN } else { REST };
                Ok(next.clamp(Duration::from_millis(100), open))
            })
        },
    );
    tokio::select! {
        _ = loans => {}
        () = seen => {}
    }
}

#[derive(Default)]
struct WakeRequests(HashMap<Uuid, tokio::task::JoinHandle<()>>);

impl Drop for WakeRequests {
    fn drop(&mut self) {
        for task in self.0.values() {
            task.abort();
        }
    }
}

/// One SSH connection keeps a checkout awake between commands. Its input
/// closes when the lease or the server ends, including a server crash.
async fn hold_awake(app: App, machine: Uuid, id: Uuid) -> anyhow::Result<()> {
    use std::process::Stdio;
    let Some(w) = work(&app, machine, "held").await?.filter(|w| w.lease == id && w.run_alive) else {
        return Ok(());
    };
    let mut client = checkout_client(&app, machine, &w).await?;
    let mut guest = client.arg(crate::runner::remote::keep_awake(&w.platform))
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let _input = guest.stdin.take();
    guest.wait().await?;
    Ok(())
}

/// Whether a loan, or a request for one, is open.
async fn tick(app: &App, awake: &mut WakeRequests) -> sqlx::Result<bool> {
    // A guest operation this process did not see finish: after a restart
    // its outcome is unknown. Report it once and never retry it.
    let interrupted = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT machine_id,coalesce(operation->>'op','') FROM test_boxes
         WHERE retired_at IS NULL AND operation IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for (machine, op) in interrupted {
        let Some(claim) = Claim::take(machine) else {
            continue;
        };
        // A live worker could have finished between the scan and our claim.
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND retired_at IS NULL AND operation IS NOT NULL)",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await?;
        if pending {
            if op == "snapshot-maintenance" {
                let app = app.clone();
                tokio::spawn(async move {
                    if let Err(error) = super::vm_snapshots::resume(&app, machine).await {
                        eprintln!("Pool snapshot recovery ended: {}", crate::vault::detect::box_output(&error.1));
                        // Keep the claim during a database outage before the next driver pass.
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    drop(claim);
                });
            } else {
                interrupt(app, &claim, &op).await?;
            }
        }
    }
    let now: f64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::float8")
        .fetch_one(&app.db)
        .await?;
    let leases = sqlx::query_as::<_, (Uuid, Uuid, String, bool, f64, f64, bool, bool)>(&format!(
        "SELECT x.machine_id,x.id,x.phase,{LIVE} AND p.live,
            extract(epoch FROM x.heartbeat_until)::float8,
            extract(epoch FROM x.until)::float8,x.run_id IS NOT NULL,
            p.online AND p.platform IN ('windows','macos')
         FROM box_leases x JOIN box_pool p USING(machine_id)",
    ))
    .fetch_all(&app.db)
    .await?;
    let mut held = HashMap::new();
    for (machine, id, phase, run_alive, heartbeat_until, until, for_run, wakes) in leases {
        let Some(phase) = Phase::parse(&phase) else {
            continue;
        };
        match rules::resume(phase, busy(machine)) {
            Some(rules::Resume::Prepare) => spawn_prepare(app, machine),
            Some(rules::Resume::Release) => spawn_release(app, machine),
            None => {
                let facts = rules::Facts {
                    phase,
                    run_alive,
                    heartbeat_until,
                    until: if for_run { f64::INFINITY } else { until },
                };
                match rules::verdict(&facts, now) {
                    Some(ending) if !busy(machine) => {
                        let seen = (id, heartbeat_until, until);
                        end_if(app, machine, ending, None, Some(seen)).await?;
                    }
                    None if phase == Phase::Held && wakes => { held.insert(id, machine); }
                    _ => {}
                }
            }
        }
    }
    awake.0.retain(|id, task| {
        let keep = held.contains_key(id) && !task.is_finished();
        if !keep { task.abort(); }
        keep
    });
    for (id, machine) in held {
        awake.0.entry(id).or_insert_with(|| {
            let app = app.clone();
            tokio::spawn(async move { let _ = hold_awake(app, machine, id).await; })
        });
    }
    // The scheduler puts interrupted work back in queued/waiting. Only
    // running work receives a grant; waiting itself needs no heartbeat.
    let invalid = sqlx::query(
        "UPDATE box_queue x SET status='cancelled',finished_at=now(),
            end_reason=box_end_reason(project_id,login,grant_id,run_id,release_id,id,NULL,NULL)
         WHERE status IN ('waiting','blocked') AND NOT box_authorized(x.project_id,x.login,x.role,
            x.run_id,x.release_id,x.grant_id,x.environment_revision,true)",
    )
    .execute(&app.db)
    .await?;
    if invalid.rows_affected() > 0 {
        app.changed_in(What::about(About::Machines));
    }
    let expired = sqlx::query(
        "UPDATE box_queue q SET status='finished',finished_at=now(),
            problem=concat_ws(' ', 'No test box became available in time.',q.problem)
         FROM runs r WHERE q.run_id=r.id AND r.live_drive IS NOT NULL
           AND q.status IN ('waiting','blocked')
           AND least(q.seen_until,q.created_at)<=now()-$1*interval '1 second'",
    )
    .bind(crate::github::watch::secs(crate::standstill::RELEASE_BOX))
    .execute(&app.db)
    .await?;
    if expired.rows_affected() > 0 {
        app.changed_in(What::about(About::Machines));
    }
    // Collect idle upkeep under the same reservation before a new borrower.
    super::repair::poll(app).await?;
    for (queued, machine) in candidates(&app.db).await? {
        if promote(&app.db, queued, machine).await? {
            app.changed_in(What::about(About::Machines));
            spawn_prepare(app, machine);
            // A request at the head on several machines only took one.
            poke();
        }
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM box_leases) OR EXISTS(SELECT FROM box_queue
            WHERE status IN ('waiting','blocked','preparing'))",
    )
    .fetch_one(&app.db)
    .await
}

async fn withdraw_satisfied(
    db: impl sqlx::PgExecutor<'_>, run: Uuid, machine: Uuid, image: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE box_queue q SET status='cancelled',finished_at=now(),
                end_reason='The checkout satisfies this request'
         WHERE q.run_id=$1 AND q.finished_at IS NULL AND q.status IN ('waiting','blocked')
           AND (q.image IS NULL OR q.image=$3)
           AND EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id AND m.machine_id=$2 AND m.equipped)",
    ).bind(run).bind(machine).bind(image).execute(db).await?;
    Ok(())
}

pub(super) async fn candidates(db: &sqlx::PgPool) -> sqlx::Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as(&format!(
        "SELECT t.queue_id,t.machine_id FROM box_turns t JOIN box_queue x ON x.id=t.queue_id
         JOIN test_boxes b ON b.machine_id=t.machine_id JOIN dev_machines d ON d.id=t.machine_id
         WHERE t.position=1 AND (b.state='idle' OR b.reset='rolling') AND b.operation IS NULL AND b.start_after<=now() AND {LIVE}
           AND (x.release_id IS NULL OR b.platform<>'windows')
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=t.machine_id)
         ORDER BY x.lane,x.created_at,x.id,(t.reachable OR b.domain IS NOT NULL) DESC,t.equipped DESC,
            (b.state='idle') DESC,
            coalesce(b.reset='rolling' AND b.power='off',false),lower(d.name)"
    ))
    .fetch_all(db)
    .await
}

/// Move the head waiter into the lease. The box's primary key makes a
/// second promotion for the same box a no-op. A box waits while a dev
/// runner check, a setup proof or an acceptance check uses its machine.
pub(super) async fn promote(db: &sqlx::PgPool, queued: Uuid, machine: Uuid) -> sqlx::Result<bool> {
    let _gate = exclusion::gate().await;
    let checking = exclusion::checking(machine) || busy(machine);
    let mut tx = db.begin().await?;
    // The row lock orders this grant with setup proofs and acceptance
    // checks, which hold the same row while they decide.
    let conflicts = sqlx::query_as::<_, (bool, bool)>(
        "SELECT setup_until>clock_timestamp() OR paused,
            EXISTS(SELECT FROM acceptance_checks a WHERE a.machine_id=m.machine_id
                AND (a.status='running' OR a.status='queued' AND (a.retry_at IS NULL OR a.retry_at<=now())))
         FROM machine_maintenance m WHERE machine_id=$1 OR machine_id IN (
             SELECT machine_id FROM box_aliases WHERE box_id=$1) ORDER BY machine_id FOR UPDATE",
    )
    .bind(machine)
    .fetch_all(&mut *tx)
    .await?;
    if conflicts.is_empty()
        || conflicts
            .iter()
            .any(|&(setup, accept)| !exclusion::may_grant(checking, setup, accept))
    {
        return Ok(false);
    }
    let machine = sqlx::query_scalar::<_, Uuid>(&format!(
        "INSERT INTO box_leases(machine_id,holder_kind,run_id,release_id,project_id,login,role,image,why,phase,
            until,heartbeat_until,request_key,request_id,grant_id,environment_revision)
         SELECT m.machine_id,x.holder_kind,x.run_id,x.release_id,x.project_id,x.login,x.role,m.image,x.why,
            'preparing',CASE WHEN x.run_id IS NULL THEN now()+make_interval(mins=>x.minutes) ELSE 'infinity' END,now()+make_interval(secs=>$2),x.request_key,x.id,
            x.grant_id,x.environment_revision
         FROM box_queue x JOIN box_turns m ON m.queue_id=x.id
         JOIN test_boxes b ON b.machine_id=m.machine_id
         WHERE x.id=$1 AND m.machine_id=$3 AND m.position=1 AND (b.state='idle' OR b.reset='rolling') AND b.operation IS NULL
           AND b.start_after<=now() AND (x.release_id IS NULL OR b.platform<>'windows') AND x.status IN ('waiting','blocked') AND {LIVE} FOR UPDATE OF x,b ON CONFLICT DO NOTHING RETURNING machine_id",
    ))
    .bind(queued)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .bind(machine)
    .fetch_optional(&mut *tx)
    .await?;
    if machine.is_some() {
        sqlx::query(
            "UPDATE box_queue SET status='preparing',last_machine=$2 WHERE id=$1",
        )
        .bind(queued)
        .bind(machine)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(machine.is_some())
}

/// End a lease for a holder that is gone or out of time. The host releases
/// it with the full cleanup check; nobody needs to ask.
pub async fn end(app: &App, machine: Uuid, ending: Ending) -> sqlx::Result<bool> {
    end_if(app, machine, ending, None, None).await
}

pub(super) async fn end_if(
    app: &App,
    machine: Uuid,
    ending: Ending,
    release_id: Option<Uuid>,
    seen: Option<(Uuid, f64, f64)>,
) -> sqlx::Result<bool> {
    let Some(claim) = Claim::take(machine) else {
        return Ok(false);
    };
    let ended = mark_end(&app.db, machine, ending, release_id, seen).await?;
    if ended {
        app.changed_in(What::about(About::Machines));
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = release(&app, &claim).await {
                eprintln!("Could not return the test box: {e}");
            }
        });
    }
    Ok(ended)
}

async fn mark_end(
    db: &sqlx::PgPool,
    machine: Uuid,
    ending: Ending,
    release_id: Option<Uuid>,
    seen: Option<(Uuid, f64, f64)>,
) -> sqlx::Result<bool> {
    // A replacement loan, heartbeat after the scan wins.
    Ok(sqlx::query(
        "UPDATE box_leases SET phase='releasing',ending=$2,
            end_reason=box_end_reason(project_id,login,grant_id,run_id,release_id,request_id,machine_id,$2)
         WHERE machine_id=$1 AND phase='held' AND ($3::uuid IS NULL OR release_id=$3)
            AND ($4::uuid IS NULL OR (id=$4 AND extract(epoch FROM heartbeat_until)::float8=$5
                AND extract(epoch FROM until)::float8=$6))",
    )
    .bind(machine)
    .bind(ending.as_str())
    .bind(release_id)
    .bind(seen.map(|s| s.0))
    .bind(seen.map(|s| s.1))
    .bind(seen.map(|s| s.2))
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

fn spawn_prepare(app: &App, machine: Uuid) {
    let Some(claim) = Claim::take(machine) else {
        return;
    };
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(e) = prepare(&app, &claim, None).await {
            eprintln!("Test box preparation failed: {e}");
        }
    });
}

fn spawn_release(app: &App, machine: Uuid) {
    let Some(claim) = Claim::take(machine) else {
        return;
    };
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(e) = release(&app, &claim).await {
            eprintln!("Could not return the test box: {e}");
        }
    });
}

/// The facts a lease's host work needs, read under its claim.
#[derive(sqlx::FromRow)]
pub(super) struct Work {
    pub lease: Uuid,
    queued: bool,
    platform: String,
    snapshots: bool,
    pub run: Option<Uuid>,
    pub project: Option<Uuid>,
    checkout_commit: Option<String>,
    run_alive: bool,
    #[sqlx(flatten)]
    pub target: Target,
    uncertain: bool,
    /// A Ready image was asked for.
    ready: bool,
    /// An image was being written.
    saving: bool,
    blocked: bool,
    capabilities: Vec<String>,
    #[sqlx(json(nullable))]
    release_requirements: Option<Requirements>,
}

/// A lost host or dropped command future may never have set x.uncertain.
pub(super) const UNCERTAIN: &str = "(x.uncertain OR EXISTS(SELECT FROM machine_commands c
    WHERE c.machine_id=x.machine_id AND c.run_id=x.run_id AND c.started_at>=x.taken_at
      AND c.state IN ('running','lost','stopped')))";

pub(super) async fn work(app: &App, machine: Uuid, phase: &str) -> sqlx::Result<Option<Work>> {
    sqlx::query_as(&format!(
        "SELECT x.id AS lease,x.run_id AS run,x.project_id AS project,x.checkout_commit,x.request_id IS NOT NULL AS queued,{LIVE} AS run_alive,
            b.platform,b.account,m.address,b.peer_id,
            {UNCERTAIN} AS uncertain,b.reset='snapshots' AS snapshots,
            coalesce(x.image='ready',false) AS ready,x.saving IS NOT NULL AS saving,b.state='needs_look' AS blocked,
            CASE WHEN q.release_id IS NULL THEN coalesce(q.capabilities,ARRAY[]::text[])
                 ELSE ARRAY[]::text[] END AS capabilities,
            CASE WHEN q.release_id IS NOT NULL AND q.platform IS NOT NULL THEN
                jsonb_build_object('platform',q.platform,'arch',q.arch,
                    'tools',q.capabilities,'user_namespaces',q.user_namespaces)
            END AS release_requirements
         FROM box_leases x JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=x.machine_id
         LEFT JOIN box_queue q ON q.id=x.request_id
         WHERE x.machine_id=$1 AND x.phase=$2",
    ))
    .bind(machine)
    .bind(phase)
    .fetch_optional(&app.db)
    .await
}

// Commands may overlap, but cleanup must not start while a command or a
// send can still create files. Readers recheck the lease under this guard.
pub(super) fn activity(machine: Uuid) -> std::sync::Arc<tokio::sync::RwLock<()>> {
    use std::{collections::HashMap, sync::Arc};
    use tokio::sync::RwLock;
    static ACTIVE: LazyLock<Mutex<HashMap<Uuid, Arc<RwLock<()>>>>> =
        LazyLock::new(Default::default);
    ACTIVE.lock().unwrap().entry(machine).or_default().clone()
}

pub async fn using(machine: Uuid) -> tokio::sync::OwnedRwLockReadGuard<()> {
    activity(machine).read_owned().await
}

/// Only sends share the write side of the guest's Git checkout.
pub(super) async fn sending(machine: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
    use std::sync::Arc;
    static TRANSFERS: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    let one = TRANSFERS.lock().unwrap().entry(machine).or_default().clone();
    one.lock_owned().await
}

/// This includes guest copies made before the shared pool existed.
pub(super) async fn tidy(
    app: &App,
    machine: Uuid,
    target: &Target,
    project: Option<Uuid>,
    keep: Option<Uuid>,
) -> sqlx::Result<Option<String>> {
    let aliases = sqlx::query_scalar::<_, Uuid>(
        "SELECT machine_id FROM box_aliases WHERE box_id=$1 UNION SELECT $1",
    )
    .bind(machine)
    .fetch_all(&app.db)
    .await?;
    match transport::tidy(target, &aliases, project, keep, rules::ROOM_AFTER_MOVE).await {
        Ok(ran) if ran.clean() => {}
        Ok(ran) => return Ok(Some(ran.problem(target, "cleanup"))),
        Err(error) => return Ok(Some(format!("The server could not read the box cleanup result: {error}"))),
    }
    sqlx::query(
        "WITH cleared AS (DELETE FROM test_file_copies WHERE machine_id=ANY($2)
                 AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1 AND l.phase='held'))
                 UPDATE box_leases SET test_files=NULL WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(aliases)
    .execute(&app.db)
    .await?;
    Ok(None)
}

/// After a release of `project`: take its compiled code off the idle rolling
/// boxes. A managed one is reset after each loan. Returns the bytes that went
/// and the boxes that did not answer.
pub(crate) async fn clear(app: &App, project: Uuid) -> sqlx::Result<(u64, Vec<String>)> {
    // One that is off is cleaned when it starts next.
    sqlx::query(
        "UPDATE test_boxes SET to_clear=array_append(array_remove(to_clear,$1),$1)
         WHERE live AND NOT online AND reset='rolling' AND domain IS NOT NULL AND platform<>'windows'",
    )
    .bind(project)
    .execute(&app.db)
    .await?;
    type Idle = (Uuid, String, Option<String>, String, String);
    let boxes: Vec<Idle> = sqlx::query_as(
        "SELECT p.machine_id,p.name,b.peer_id,m.address,b.account FROM box_pool p
         JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=p.machine_id
         WHERE p.live AND p.online AND p.state='idle' AND p.reset='rolling' AND b.platform<>'windows'",
    )
    .fetch_all(&app.db)
    .await?;
    let (mut freed, mut silent) = (0, Vec::new());
    for (machine, name, peer_id, address, account) in boxes {
        // Held or being handed over: its project may be at work there.
        let Some(_claim) = Claim::take(machine) else {
            continue;
        };
        let held: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)")
                .bind(machine)
                .fetch_one(&app.db)
                .await?;
        if held {
            continue;
        }
        let target = Target {
            peer_id,
            address,
            account,
        };
        match transport::clear(&target, project).await {
            Ok(bytes) => freed += bytes,
            Err(_) => silent.push(name),
        }
    }
    Ok((freed, silent))
}

/// Check the connection and tools before handing over the box.
pub(super) async fn prepare(
    app: &App,
    claim: &Claim,
    paired: Option<&exclusion::Check>,
) -> anyhow::Result<()> {
    let machine = claim.0;
    let Some(w) = work(app, machine, "preparing").await? else {
        return Ok(());
    };
    let deny = async |message: &str| -> anyhow::Result<()> {
        refuse(app, machine, &w, message).await?;
        anyhow::ensure!(w.queued, "{message}");
        Ok(())
    };
    if w.snapshots && w.blocked {
        return deny(NEEDS_LOOK).await;
    }
    // A save with no worker is not known to have completed.
    if w.saving {
        interrupt(app, claim, "create").await?;
        return Ok(());
    }
    if !w.run_alive && paired.is_none() {
        if w.snapshots {
            sqlx::query("UPDATE box_leases SET phase='releasing',ending='run_ended' WHERE id=$1")
                .bind(w.lease)
                .execute(&app.db)
                .await?;
            release(app, claim).await?;
            return Ok(());
        }
        finish(app, machine, &w, "dropped").await?;
        return Ok(());
    }
    let mut online = w.snapshots;
    let checked = match transport::status().await {
        Ok(status) => match transport::authorize(&status, &w.target) {
            Ok(_)
                if w.release_requirements
                    .as_ref()
                    .is_some_and(|r| !r.matches_platform(&status, &w.target)) =>
            {
                // The live inventory changed since promotion. Preserve the
                // waiting request without touching a guest for another OS.
                finish(app, machine, &w, "platform").await?;
                inventory::refresh(app).await?;
                return Ok(());
            }
            other => other.map(|up| online |= up),
        },
        Err(_) => Err(transport::STATUS_FAILED),
    };
    if let Err(message) = checked {
        return deny(message).await;
    }
    let device = sqlx::query_as::<_, crate::runner::dev::Machine>(
        "SELECT * FROM dev_machines WHERE id=$1",
    ).bind(machine).fetch_one(&app.db).await?;
    let approved = device.pool_connection(&app.db, &app.cfg.state).await?.is_some();
    match power::wake(app, machine, &w.target).await? {
        Ok(started) if online || started => {}
        Ok(_) if matches!(w.platform.as_str(), "windows" | "macos") => {
            let note: String = sqlx::query_scalar(
                "SELECT box_sleep_note(last_seen, domain IS NOT NULL) FROM test_boxes WHERE machine_id=$1",
            ).bind(machine).fetch_one(&app.db).await?;
            return deny(&note).await;
        }
        Ok(_) => return deny(transport::OFFLINE).await,
        Err(Stop::Unreached(_, problem)) => return deny(&problem).await,
        Err(stop) => return Ok(postpone(app, machine, &w, &stop).await?),
    }
    let (image, generation) = if w.snapshots {
        let Some(start) = prepare_snapshot(app, machine, &w).await? else {
            return Ok(());
        };
        (Some(start.kind), start.base_gen)
    } else {
        (None, None)
    };
    let deny_probe = async |message: &str| {
        if w.snapshots && !reset_after_use(app, machine, &w).await? {
            return Ok(());
        }
        deny(message).await
    };
    if w.platform != "windows" && !approved {
        let _ = tokio::time::timeout(Duration::from_secs(10), tidy(app, machine, &w.target, None, w.project)).await;
    } else {
        clear_native(app, machine, w.project, w.target.peer_id.as_deref()).await;
    }
    clean_checkouts(app, machine, &w, false, None).await;
    // Unknown architecture may reserve a turn to check, never to send
    // files. A healthy mismatch stays available to other projects.
    let mut missing = None;
    if let Some(needs) = &w.release_requirements {
        match needs.probe(&w.target).await {
            Ok(Readiness::Ready) => {}
            Ok(Readiness::Architecture(arch)) => {
                sqlx::query("UPDATE test_boxes b SET os=(
                    SELECT coalesce(jsonb_agg(item),'[]') FROM jsonb_array_elements_text(nullif(b.os,'null')) item
                    WHERE item NOT LIKE 'arch=%') || jsonb_build_array($2::text)
                    WHERE machine_id=$1")
                    .bind(machine).bind(format!("arch={arch}")).execute(&app.db).await?;
                if w.snapshots {
                    release_snapshot(app, machine, &w).await?;
                } else {
                    finish(app, machine, &w, "architecture").await?;
                }
                return Ok(());
            }
            Ok(Readiness::Missing(tool)) => missing = Some(tool),
            Ok(Readiness::Platform) => {
                return deny_probe("The box’s OS differs from the Tailscale inventory.").await;
            }
            Err(problem) => return deny_probe(&problem).await,
        }
    }
    let facts = if w.platform == "windows" || approved && w.release_requirements.is_none() {
        // The broker or paired runner checks its approved connection directly.
        None
    } else {
        if missing.is_none() {
            pack_layer(app, &w).await?;
        }
        match transport::probe(&w.target, "basic").await {
            Ok(facts) => Some(facts),
            Err(problem) => return deny_probe(&problem).await,
        }
    };
    if missing.is_none() && w.platform != "windows" && w.release_requirements.is_some() {
        let empty = Facts::new();
        missing = match missing_capability(
            &w.target,
            &w.capabilities,
            facts.as_ref().unwrap_or(&empty),
        )
        .await
        {
            Ok(tool) => tool.map(str::to_owned),
            Err(message) => return deny_probe(&message).await,
        };
    }
    if let Some(tool) = missing {
        if w.snapshots && !reset_after_use(app, machine, &w).await? {
            return Ok(());
        }
        return Ok(mismatch(app, machine, &w, &tool).await?);
    }
    let mut tx = app.db.begin().await?;
    // Order final admission with a timeout that raced preparation. If the
    // cancellation won, the following LIVE check must see it.
    sqlx::query("SELECT id FROM box_queue WHERE id=(SELECT request_id FROM box_leases WHERE id=$1) FOR UPDATE")
        .bind(w.lease)
        .execute(&mut *tx)
        .await?;
    let granted = sqlx::query(&format!(
        "UPDATE box_leases x SET phase='held',until=now()+(until-taken_at),taken_at=now(),
            heartbeat_until=now()+make_interval(secs=>$2),image=$3,base_gen=$4
         WHERE id=$1 AND phase='preparing' AND ({LIVE} OR ($5 AND x.holder_kind='upkeep'))
            AND EXISTS (SELECT FROM box_admission b WHERE b.machine_id=x.machine_id AND b.live
                   AND (NOT b.paused OR $6) AND (b.state='idle' OR b.reset='rolling'))",
    ))
    .bind(w.lease)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .bind(image)
    .bind(generation)
    .bind(paired.is_some())
    .bind(paired.is_some_and(|check| check.assigned))
    .execute(&mut *tx)
    .await?;
    if granted.rows_affected() == 0 {
        sqlx::query(
            "UPDATE box_leases SET phase='releasing',ending='run_ended'
                     WHERE id=$1 AND phase='preparing'",
        )
        .bind(w.lease)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        release(app, claim).await?;
        return Ok(());
    }
    sqlx::query("UPDATE box_queue SET status='held',problem=NULL WHERE id=(SELECT request_id FROM box_leases WHERE id=$1) AND finished_at IS NULL")
        .bind(w.lease).execute(&mut *tx).await?;
    if let Some(run) = w.run {
        withdraw_satisfied(&mut *tx, run, machine, image).await?;
    }
    if image != Some("ready") {
        sqlx::query(
            "UPDATE test_boxes SET os=CASE WHEN $3='null'::jsonb THEN os ELSE $2 END,checked_at=now(),reference=coalesce(nullif($3,'null'::jsonb),reference),
                state=CASE WHEN reset='rolling' THEN 'idle' ELSE state END,
                look=CASE WHEN reset='rolling' THEN NULL ELSE look END WHERE machine_id=$1",
        )
        .bind(machine)
        .bind(json!(facts.as_ref().and_then(|fp| fp.get("os"))))
        .bind(json!(facts))
        .execute(&mut *tx)
        .await?;
        // Whoever waited for a tool that is there now need not wait longer.
        sqlx::query(
            "UPDATE box_capability_gaps g SET recheck_at=now() FROM test_boxes b
             WHERE b.machine_id=$1 AND g.machine_id=$1 AND g.cause IS NULL AND b.os ? ('tool='||g.tool)",
        )
        .bind(machine)
        .execute(&mut *tx)
        .await?;
    }
    forgiven(&mut tx, machine).await?;
    tx.commit().await?;
    event(
        app,
        machine,
        "taken",
        Some(w.lease),
        w.run,
        json!({"image":image}),
    )
    .await;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

// Only executable names, never a project-supplied command. Confirm tools
// outside the standard census under the same reservation.
pub(super) async fn missing_capability<'a>(
    target: &Target,
    tools: &'a [String],
    facts: &Facts,
) -> Result<Option<&'a str>, String> {
    for tool in tools {
        if facts
            .get("os")
            .is_some_and(|os| os.contains(&format!("tool={tool}")))
        {
            continue;
        }
        if super::repair::missing(target, tool).await? {
            return Ok(Some(tool));
        }
    }
    Ok(None)
}

/// Snapshot mode: reset the VM to the lease's image, boot it and wait for the
/// box to answer. A failure withholds the box. The host never repeats an
/// operation whose result is unknown.
async fn prepare_snapshot(
    app: &App,
    machine: Uuid,
    w: &Work,
) -> anyhow::Result<Option<images::Start>> {
    let (Some(vm), Some(start)) = (
        Vm::load(app, machine).await?,
        images::start(app, machine, w.project, w.ready).await?,
    ) else {
        snapshot::blocked(app, machine, &Stop::Refused("revert")).await?;
        refuse(app, machine, w, snapshot::NO_IMAGE).await?;
        return Ok(None);
    };
    let image = &start.snapshot;
    let lease = Some(w.lease);
    let stop = match snapshot::reset(app, &vm, image, lease).await? {
        Err(stop) => Some(stop),
        Ok(()) => snapshot::boot(app, &vm, &w.target, lease).await?.err(),
    };
    if let Some(stop) = stop {
        if let Stop::Unreached(_, problem) = stop {
            // The rebooted copy never reached the holder. Return it before
            // retrying the same request or offering the VM to another.
            if reset_after_use(app, machine, w).await? {
                refuse(app, machine, w, &problem).await?;
                anyhow::ensure!(w.queued, "{problem}");
            }
            return Ok(None);
        }
        if matches!(stop, Stop::Memory | Stop::Refused("start")) {
            postpone(app, machine, w, &stop).await?;
            return Ok(None);
        }
        snapshot::blocked(app, machine, &stop).await?;
        event(
            app,
            machine,
            "reset_stopped",
            Some(w.lease),
            w.run,
            json!({"reason":stop.reason()}),
        )
        .await;
        refuse(app, machine, w, NEEDS_LOOK).await?;
        return Ok(None);
    }
    Ok(Some(start))
}

/// The holder's add-on components on the box: the browsers when its project
/// uses the Browser add-on here. The server sends a verified tarball; the
/// box checks its SHA-256 and Chrome's libraries. Any failure leaves the box
/// usable without the add-on, and the agent reads one fixed line.
async fn pack_layer(app: &App, w: &Work) -> sqlx::Result<()> {
    use crate::components::browser;
    // The active environment supplies add-ons even to Local-only projects.
    // Preserve explicit pre-pool choices without relying on an assignment.
    let packs = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT unnest(e.packs) FROM project_environments e JOIN projects p ON p.id=e.project_id
         JOIN box_leases l ON l.project_id=p.id JOIN test_boxes b ON b.machine_id=l.machine_id
         WHERE l.id=$1 AND b.platform='linux' AND (e.machine_id IN (l.machine_id,p.machine_id)
             OR e.machine_id IN (SELECT machine_id FROM box_aliases WHERE box_id=l.machine_id)) ORDER BY 1",
    )
    .bind(w.lease)
    .fetch_all(&app.db)
    .await?;
    if !packs.iter().any(|p| p == browser::PACK) {
        return Ok(());
    }
    let pins = sqlx::query_as::<_, (String, String, String)>(
        "SELECT component,version,sha256 FROM component_pins WHERE state='current' AND platform='linux'",
    )
    .fetch_all(&app.db)
    .await?
    .into_iter()
    .filter_map(|(id, version, sha)| {
        let pack = crate::components::catalog::find(&id, "linux")?.pack.clone();
        Some((id, pack, version, sha))
    })
    .collect::<Vec<_>>();
    let hash = browser::packs_hash(&packs, &pins);
    let pin = pins.iter().find(|p| p.0 == browser::ID);
    let mut layer = json!({"hash": hash, "browser": null, "chrome": null, "note": null});
    let usable = browser::component()
        .zip(pin)
        .is_some_and(|(c, p)| !browser::unavailable(c, &p.3));
    let prepared = if usable {
        crate::components::browsers_for_box(app).await
    } else {
        None
    };
    match prepared {
        None if !usable => layer["note"] = json!(browser::NOT_IN_BUILD),
        None => layer["note"] = json!(browser::BOX_FAILED),
        Some((p, path, sha, size)) => {
            let wait = Duration::from_secs(900);
            let present = transport::exec(
                &w.target,
                &browser::box_present(p.version, &p.sha256),
                vec![],
                4096,
                Duration::from_secs(60),
            )
            .await
            .is_ok_and(|r| {
                r.outcome == Outcome::Exited(0) && r.stdout.lines().any(|l| l == "present")
            });
            let ran = if present {
                transport::exec(
                    &w.target,
                    &browser::box_check(p.version, &p.chrome),
                    vec![],
                    4096,
                    wait,
                )
                .await
            } else {
                transport::exec_file(
                    &w.target,
                    &browser::box_install(p.version, &sha, &p.chrome),
                    &path,
                    size,
                    4096,
                    wait,
                )
                .await
            };
            match ran {
                Ok(r) if r.outcome == Outcome::Exited(0) && r.stdout.lines().any(|l| l == "ok") => {
                    layer["browser"] = json!(p.version.to_string());
                    layer["chrome"] = json!(p.chrome);
                    if r.stdout.lines().any(|l| l == "missing") {
                        layer["note"] = json!(browser::LIBRARIES);
                    }
                }
                _ => layer["note"] = json!(browser::BOX_FAILED),
            }
        }
    }
    sqlx::query("UPDATE box_leases SET pack_layer=$2 WHERE id=$1")
        .bind(w.lease)
        .bind(layer)
        .execute(&app.db)
        .await?;
    Ok(())
}

/// Seconds a request waits before the same machine is tried again when the
/// reason stays the same, at first and at the longest. `g.tries` counts.
const AGAIN: (f64, f64) = (300.0, 14400.0);

/// Record the failed match and relinquish the reservation atomically.
/// A cancellation that raced the probe must stay cancelled.
async fn mismatch(app: &App, machine: Uuid, w: &Work, tool: &str) -> sqlx::Result<()> {
    let message = format!("Waiting for a test box with {tool}.");
    event(
        app,
        machine,
        "refused",
        Some(w.lease),
        w.run,
        json!({"message":message}),
    )
    .await;
    sqlx::query(&format!(
        "WITH ended AS (
            DELETE FROM box_leases WHERE id=$1 AND phase='preparing'
            RETURNING request_id,machine_id,image,project_id
         ), waiting AS (
            UPDATE box_queue q SET status='blocked',problem=$2 FROM ended e
            WHERE q.id=e.request_id AND q.status='preparing' AND q.finished_at IS NULL
            RETURNING q.id,e.machine_id,e.image,e.project_id
         ) INSERT INTO box_capability_gaps AS g(queue_id,machine_id,revision,image_id,tool)
            SELECT w.id,w.machine_id,b.revision,i.id,$3 FROM waiting w JOIN test_boxes b USING(machine_id)
            LEFT JOIN box_images i ON i.machine_id=w.machine_id AND i.kind=w.image AND i.state='current'
                AND (w.image='fresh' OR i.project_id=w.project_id)
            ON CONFLICT(queue_id,machine_id) DO UPDATE SET revision=excluded.revision,
                image_id=excluded.image_id,tool=excluded.tool,cause=NULL,
                tries=CASE WHEN {SAME} THEN g.tries+1 ELSE 1 END,
                recheck_at=CASE WHEN {SAME} THEN now()
                    +($4::float8[])[least(g.tries+1,cardinality($4))]*interval '1 second' ELSE excluded.recheck_at END",
        SAME = "g.cause IS NULL AND g.tool=excluded.tool",
    ))
    .bind(w.lease)
    .bind(message)
    .bind(tool)
    .bind(waits(AGAIN.0, AGAIN.1))
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// Snapshot mode: always revert and power off. Nothing to compare.
async fn release_snapshot(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<Released> {
    if !reset_after_use(app, machine, w).await? {
        return Ok(Released::Blocked);
    }
    finish(app, machine, w, "reset").await?;
    Ok(Released::Reset)
}

/// Reset even a guest that failed a capability match. A failed reset
/// withholds the machine and ends the lease through the normal fault path.
async fn reset_after_use(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<bool> {
    let stop = match (
        Vm::load(app, machine).await?,
        snapshot::image(app, machine, "fresh").await?,
    ) {
        (Some(vm), Some(image)) => snapshot::reset(app, &vm, &image, Some(w.lease))
            .await?
            .err(),
        _ => Some(Stop::Refused("revert")),
    };
    match stop {
        None => {
            sqlx::query(
                "WITH cleared AS (DELETE FROM test_file_copies WHERE machine_id=$1)
                 UPDATE test_boxes SET cleanup=jsonb_build_object('result','reset','at',extract(epoch FROM now())::bigint)
                 WHERE machine_id=$1",
            )
            .bind(machine)
            .execute(&app.db)
            .await?;
            Ok(true)
        }
        Some(stop) => {
            snapshot::blocked(app, machine, &stop).await?;
            finish(app, machine, w, stop.reason()).await?;
            Ok(false)
        }
    }
}

/// Withhold an interrupted guest command or end a hypervisor operation.
async fn interrupt(app: &App, claim: &Claim, op: &str) -> sqlx::Result<()> {
    let machine = claim.0;
    if op == "command" {
        return super::manage::lost_command(app, machine).await;
    }
    snapshot::interrupted(app, machine, op).await?;
    let phase = sqlx::query_scalar::<_, String>("SELECT phase FROM box_leases WHERE machine_id=$1")
        .bind(machine)
        .fetch_optional(&app.db)
        .await?;
    if let Some(phase) = phase
        && let Some(w) = work(app, machine, &phase).await?
    {
        if phase == "preparing" {
            refuse(app, machine, &w, NEEDS_LOOK).await?;
        } else {
            finish(app, machine, &w, "unknown").await?;
        }
    }
    Ok(())
}

/// The machine works for somebody, or a person or DevOps put it in order:
/// whoever it refused need not wait longer. The host's own repair says no
/// such thing. Without this wait it goes round with the refusal.
pub(super) async fn forgiven(db: &mut sqlx::PgConnection, machine: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE box_capability_gaps SET recheck_at=now() WHERE machine_id=$1 AND cause IS NOT NULL",
    )
    .bind(machine)
    .execute(db)
    .await?;
    Ok(())
}

/// The machine did not start. The request keeps its place, reads why, and
/// takes the next free machine or waits for this one.
async fn postpone(app: &App, machine: Uuid, w: &Work, stop: &Stop) -> sqlx::Result<()> {
    let request: Option<Uuid> = sqlx::query_scalar("SELECT request_id FROM box_leases WHERE id=$1")
        .bind(w.lease)
        .fetch_optional(&app.db)
        .await?
        .flatten();
    power::failed(app, machine, stop).await?;
    if !matches!(stop, Stop::Memory) {
        sqlx::query(
            "INSERT INTO box_capability_gaps(queue_id,machine_id,revision,image_id,tool,cause,recheck_at)
             SELECT l.request_id,l.machine_id,-1,f.id,'start',$2,now()+interval '1 hour'
             FROM box_leases l LEFT JOIN box_images f ON f.machine_id=l.machine_id
                AND f.kind=l.image AND f.state='current'
                AND (l.image='fresh' OR f.project_id=l.project_id)
             WHERE l.id=$1 AND l.request_id IS NOT NULL
             ON CONFLICT(queue_id,machine_id) DO UPDATE SET revision=-1,image_id=excluded.image_id,
                tool=excluded.tool,cause=excluded.cause,recheck_at=excluded.recheck_at",
        ).bind(w.lease).bind(stop.message()).execute(&app.db).await?;
    }
    finish(app, machine, w, "not_started").await?;
    sqlx::query("UPDATE box_queue SET problem=$2 WHERE id=$1 AND finished_at IS NULL")
        .bind(request)
        .bind(stop.message())
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

async fn refuse(app: &App, machine: Uuid, w: &Work, message: &str) -> sqlx::Result<()> {
    // Keep the request and its diagnostic. A transient access failure does
    // not put the machine on hold for an operator.
    let mut tx = app.db.begin().await?;
    sqlx::query("WITH receipt AS (
            INSERT INTO box_events(machine_id,kind,lease_id,run_id,request_key,project_id,login,detail)
            SELECT machine_id,'refused',id,run_id,request_key,project_id,login,jsonb_build_object('message',$2::text)
            FROM box_leases WHERE id=$1 RETURNING id)
        UPDATE box_blocks SET event_id=receipt.id,ending='refused' FROM receipt
        WHERE machine_id=$3 AND lease_id=$1 AND closed_at IS NULL")
        .bind(w.lease).bind(message).bind(machine).execute(&mut *tx).await?;
    // Retry automatically, with backoff for repeated failures.
    sqlx::query(
        "INSERT INTO box_capability_gaps AS g(queue_id,machine_id,revision,image_id,tool,cause,recheck_at)
         SELECT q.id,b.machine_id,-1,i.id,'',
            $2::text,now()+($3::float8[])[1]*interval '1 second'
         FROM box_leases l JOIN box_queue q ON q.id=l.request_id AND q.status='preparing'
         JOIN test_boxes b ON b.machine_id=l.machine_id
         LEFT JOIN box_images i ON i.machine_id=l.machine_id AND i.kind=l.image AND i.state='current'
            AND (l.image='fresh' OR i.project_id=l.project_id)
         WHERE l.id=$1
         ON CONFLICT(queue_id,machine_id) DO UPDATE SET revision=excluded.revision,
            image_id=excluded.image_id,tool=excluded.tool,cause=excluded.cause,
            tries=CASE WHEN g.cause=excluded.cause THEN g.tries+1 ELSE 1 END,
            recheck_at=CASE WHEN g.cause=excluded.cause THEN now()
                +($3::float8[])[least(g.tries+1,cardinality($3))]*interval '1 second' ELSE excluded.recheck_at END",
    )
    .bind(w.lease)
    .bind(message)
    .bind(waits(2.0, 30.0))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH ended AS (DELETE FROM box_leases WHERE id=$1 RETURNING request_id)
        UPDATE box_queue SET problem=$2,
            status=CASE WHEN status='preparing' THEN 'blocked' ELSE 'finished' END,
            finished_at=CASE WHEN status<>'preparing' THEN clock_timestamp() END
        WHERE id=(SELECT request_id FROM ended) AND finished_at IS NULL",
    )
    .bind(w.lease)
    .bind(message)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

pub enum Released {
    Clean,
    /// Snapshot mode: the VM is back on its image and off.
    Reset,
    /// Snapshot mode: the reset stopped; withhold for diagnosis.
    Blocked,
}

/// A managed probe boots a temporary copy. Complete the return before
/// the same operation reserves the guest for its next step. Interrupted
/// callers still leave a releasing lease for the driver.
pub(crate) async fn finish_probe(app: &App, guest: Option<Claim>) -> anyhow::Result<()> {
    if let Some(claim) = guest {
        anyhow::ensure!(
            matches!(
                release(app, &claim).await?,
                Released::Reset | Released::Clean
            ),
            "The managed dev target could not reset after the runner check."
        );
    }
    Ok(())
}

async fn device_has_native_connection(app: &App, machine: Uuid) -> bool {
    let device = sqlx::query_as::<_, crate::runner::dev::Machine>(
        "SELECT * FROM dev_machines WHERE id=$1",
    ).bind(machine).fetch_optional(&app.db).await.ok().flatten();
    match device {
        Some(device) => device.pool_connection(&app.db, &app.cfg.state).await.ok().flatten().is_some(),
        None => false,
    }
}

async fn clear_native(app: &App, machine: Uuid, keep: Option<Uuid>, peer: Option<&str>) {
    let aliases = sqlx::query_as::<_, crate::runner::dev::Machine>(
        "SELECT d.* FROM dev_machines d WHERE (d.id=$1 OR d.id IN (SELECT machine_id FROM box_aliases WHERE box_id=$1))
         AND EXISTS(SELECT FROM test_file_copies f WHERE f.machine_id=d.id)",
    )
    .bind(machine)
    .fetch_all(&app.db)
    .await
    .unwrap_or_default();
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        for alias in aliases {
            let _ = crate::test_files::clear_native(app, &alias, keep, peer).await;
        }
    })
    .await;
}

const OPEN_WORK: &str = "NOT r.cancel_requested
    AND (r.live_drive IS NULL OR EXISTS(SELECT FROM releases v WHERE v.test_batch=r.live_drive
          AND v.status IN ('waiting','running','held') AND NOT v.cancel_requested))
    AND (r.status IN ('queued','running') OR r.status='blocked'
         AND ((NOT r.question_set_aside AND (r.question IS NOT NULL OR r.reserve_held))
              OR r.resume_at IS NOT NULL OR r.delivery->>'stage'='escalated'))";

/// Release a lease already marked `releasing` under the physical guest claim.
pub async fn release(app: &App, claim: &Claim) -> anyhow::Result<Released> {
    Ok(release_report(app, claim).await?.0)
}

pub(super) async fn release_report(app: &App, claim: &Claim) -> anyhow::Result<(Released, Option<String>)> {
    let machine = claim.0;
    let _exclusive = activity(machine).write_owned().await;
    let Some(w) = work(app, machine, "releasing").await? else {
        return Ok((Released::Clean, None));
    };
    let (incomplete, report) = if w.checkout_commit.is_some() && w.run.is_some() {
        let saved = match preserve_results(app, machine, &w).await {
            Ok(saved) => Ok(saved),
            Err(_) => preserve_results(app, machine, &w).await,
        };
        let (incomplete, report) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                let detail = crate::vault::detect::box_output(&error.to_string());
                (true, Some(format!("Could not copy the working copy results after two attempts. {detail}")))
            }
        };
        if let Some(message) = &report {
            let kind = if incomplete { "result_copy_failed" } else { "result_copied" };
            event(app, machine, kind, Some(w.lease), w.run, json!({"message":message})).await;
            if incomplete && let Some(run) = w.run {
                let scratch = app.cfg.state.join("runner-scratch");
                let name = format!("box-results-{}.md", w.lease.simple());
                if let Err(error) = crate::outputs::save_box_note(app, run, &name, &scratch, message).await {
                    eprintln!("Could not attach the box results notice: {error}");
                }
            }
        }
        if !incomplete {
            sqlx::query("UPDATE box_leases SET checkout_commit=NULL WHERE id=$1")
                .bind(w.lease).execute(&app.db).await?;
        }
        (incomplete, report)
    } else {
        (false, None)
    };
    if w.snapshots {
        if w.blocked {
            finish(app, machine, &w, "needs_look").await?;
            return Ok((Released::Blocked, report));
        }
        return Ok((release_snapshot(app, machine, &w).await?, report));
    }
    // A rolling guest goes back into service even if it is offline or
    // we cannot remove the project's workspace and staged files.
    let active = sqlx::query_scalar::<_, bool>(&format!(
        "SELECT EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE c.project_id=$1 AND {OPEN_WORK})",
    )).bind(w.project).fetch_one(&app.db).await?;
    let keep = w.project.filter(|_| !w.uncertain);
    let remove_work = w.project.filter(|_| !active && !incomplete);
    let native = device_has_native_connection(app, machine).await;
    if native {
        clear_native(app, machine, None, w.target.peer_id.as_deref()).await;
    } else if w.platform != "windows" {
        if let Ok(Ok(Some(note))) = tokio::time::timeout(Duration::from_secs(10),
            tidy(app, machine, &w.target, remove_work, keep)).await {
            eprintln!("Box staging cleanup for {machine} could not finish. {note}");
        }
    }
    clean_checkouts(app, machine, &w, true, remove_work.filter(|_| !native)).await;
    sqlx::query(
        "UPDATE test_boxes SET state='idle',look=NULL,
            cleanup=jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint)
         WHERE machine_id=$1",
    )
    .bind(machine)
    .execute(&app.db)
    .await?;
    finish(app, machine, &w, "clean").await?;
    Ok((Released::Clean, report))
}

async fn checkout_client(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<tokio::process::Command> {
    let device = sqlx::query_as::<_, crate::runner::dev::Machine>(
        "SELECT * FROM dev_machines WHERE id=$1",
    ).bind(machine).fetch_one(&app.db).await?;
    let client = match device.approved_box_client(app, &w.target).await? {
        Some(client) => client,
        None if w.platform != "windows" => transport::connect(&w.target).await
            .map_err(|fault| anyhow::anyhow!(unreached(fault, NO_ANSWER)))?,
        None => anyhow::bail!("No approved SSH connection for the Windows checkout."),
    };
    Ok(client)
}

async fn clean_checkouts(
    app: &App, machine: Uuid, w: &Work, returned: bool, remove_work: Option<Uuid>,
) {
    let cleanup = tokio::time::timeout(Duration::from_secs(8), async {
        let closed = if returned {
            remove_work.into_iter().collect()
        } else {
            closed_checkouts(&app.db, machine, w.project).await?
        };
        let client = checkout_client(app, machine, w).await?;
        transport::clean_over(client, &w.platform, w.lease, returned, &closed).await
    }).await;
    if let Ok(Err(error)) = cleanup {
        let detail = transport::output_tail(&error.to_string(), &[&w.target.address]);
        eprintln!("Box checkout cleanup for {machine} could not finish.{detail}");
    }
}

async fn closed_checkouts(
    db: &sqlx::PgPool, machine: Uuid, current: Option<Uuid>,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(&format!(
        "WITH returns AS (
            SELECT DISTINCT ON (project_id) project_id,lease_id
            FROM box_events WHERE machine_id=$2 AND kind='released'
            ORDER BY project_id,id DESC)
         SELECT p.id FROM projects p WHERE p.id IS DISTINCT FROM $1 AND NOT EXISTS(
            SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
            WHERE c.project_id=p.id AND {OPEN_WORK})
          AND NOT EXISTS(SELECT FROM returns ended JOIN box_events failed USING(lease_id)
            WHERE ended.project_id=p.id AND failed.machine_id=$2 AND failed.kind='result_copy_failed')"
    )).bind(current).bind(machine).fetch_all(db).await
}

async fn preserve_results(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<(bool, Option<String>)> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::{io::Write, path::{Component, Path}};
    let (Some(run), Some(project), Some(commit)) = (w.run, w.project, w.checkout_commit.as_deref()) else {
        return Ok((false, None));
    };
    let client = checkout_client(app, machine, w).await?;
    let limit = crate::scheduler::memory::room().min(64 * 1024 * 1024) as usize;
    let result = transport::recover_over(client, &w.platform, project, commit, limit).await?;
    let patch = result["patch"].as_str().unwrap_or_default();
    let files = result["files"].as_object();
    let mut skipped: Vec<String> = result["skipped"].as_array().into_iter().flatten()
        .filter_map(Value::as_str).take(33).map(|note| crate::vault::detect::box_output(note)).collect();
    let scratch = app.cfg.state.join("runner-scratch");
    let staging = tempfile::tempdir_in(&scratch)?;
    let root = staging.path();
    let mut left = limit;
    let mut stage = |path: &Path, encoded: &str| -> anyhow::Result<()> {
        let bytes = STANDARD.decode(encoded)?;
        left = left.checked_sub(bytes.len()).ok_or_else(|| anyhow::anyhow!("exceeds the output budget"))?;
        let bytes = if path == Path::new("changes.patch") {
            crate::vault::detect::box_patch(&bytes)
        } else {
            crate::vault::detect::box_bytes(&bytes)
        };
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("recovery path in staging"))?;
        std::fs::File::options().write(true).create_new(true).open(path)?.write_all(&bytes)?;
        Ok(())
    };
    let mut saved = 0;
    if !patch.is_empty() {
        match stage(Path::new("changes.patch"), patch) {
            Ok(()) => saved += 1,
            Err(error) => skipped.push(format!("Tracked changes could not be saved: {error}.")),
        }
    }
    for (name, data) in files.into_iter().flatten() {
        let path = Path::new(name);
        if name.is_empty() || name.contains(['\\', ':']) || name.chars().any(char::is_control)
            || !path.components().all(|part| matches!(part, Component::Normal(_))) {
            skipped.push("Skipped an invalid result path.".to_owned());
            continue;
        }
        match data.as_str().ok_or_else(|| anyhow::anyhow!("invalid file data"))
            .and_then(|encoded| stage(&Path::new("files").join(path), encoded)) {
            Ok(()) => saved += 1,
            Err(error) => {
                let name = crate::vault::detect::box_output(name);
                skipped.push(format!("Could not save {name}: {error}."));
            }
        }
    }
    let incomplete = !skipped.is_empty();
    if saved == 0 {
        return Ok((incomplete, incomplete.then(|| format!("No working copy results were copied. {}", skipped.join(" ")))));
    }
    if incomplete {
        std::fs::write(root.join("skipped.txt"), skipped.join("\n"))?;
    }
    let archive = tempfile::NamedTempFile::new_in(&scratch)?;
    let mut tar = crate::runner::process::command(Path::new("/usr/bin/tar"), root);
    tar.args(["--sort=name", "--mtime=@0", "--owner=0", "--group=0", "--numeric-owner", "-czf"])
        .arg(archive.path()).arg(".");
    crate::runner::process::output(&mut tar, 4096).await?;
    let name = format!("box-results-{}.tar.gz", w.lease.simple());
    crate::outputs::save_box_archive(app, run, &name, archive.reopen()?).await?;
    let report = if incomplete {
        format!("Saved available working copy results in {name}. See skipped.txt in the archive. {}", skipped.join(" "))
    } else {
        format!("Saved working copy results in {name}.")
    };
    Ok((incomplete, Some(report)))
}

pub(super) async fn finish(app: &App, machine: Uuid, w: &Work, result: &str) -> sqlx::Result<()> {
    sqlx::query(
        "WITH ended AS (DELETE FROM box_leases WHERE id=$1 AND machine_id=$5
            RETURNING id,request_id,machine_id,run_id,request_key,project_id,login,ending,
                coalesce(end_reason,box_end_reason(project_id,login,grant_id,run_id,release_id,
                    request_id,machine_id,coalesce(ending,$3))) AS reason
        ), recorded AS (
            INSERT INTO box_events(machine_id,kind,lease_id,run_id,request_key,project_id,login,detail)
            SELECT e.machine_id,'released',e.id,e.run_id,e.request_key,e.project_id,e.login,
                jsonb_build_object('result',$3::text,'ending',e.ending,'uncertain',$4::boolean,'end_reason',e.reason)
                || CASE WHEN $3='needs_look' THEN coalesce(b.look - 'note' - 'retry_minutes','{}')
                        ELSE '{}' END
            FROM ended e JOIN test_boxes b USING(machine_id) RETURNING id,lease_id
        ), linked AS (
            UPDATE box_blocks SET event_id=r.id FROM recorded r
            WHERE box_blocks.lease_id=r.lease_id AND closed_at IS NULL)
        UPDATE box_queue q SET
          status=CASE WHEN status='preparing' THEN 'waiting' WHEN $2 THEN 'finished' ELSE 'cancelled' END,
          end_reason=CASE WHEN status<>'preparing' THEN e.reason END,
          finished_at=CASE WHEN status<>'preparing' THEN clock_timestamp() END,problem=$3
        FROM ended e WHERE q.id=e.request_id AND finished_at IS NULL",
    )
    .bind(w.lease)
    .bind(w.run_alive)
    .bind(result)
    .bind(w.uncertain)
    .bind(machine)
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// Only ownership, not a pending goal, expires on heartbeat loss.
pub async fn heartbeat(app: &App, run: Uuid) {
    let seconds = rules::HEARTBEAT_SECONDS as f64;
    let result = sqlx::query(
        "UPDATE box_leases SET heartbeat_until=now()+make_interval(secs=>$2)
            WHERE run_id=$1 AND heartbeat_until>now() AND phase IN ('preparing','held')",
    )
    .bind(run)
    .bind(seconds)
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        eprintln!("Could not renew a test box checkout: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a thread of its own: the fault this guards against hangs.
    #[test]
    fn a_second_claim_is_refused_and_leaves_the_first_in_place() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let machine = Uuid::from_u128(0x5f);
            let first = Claim::take(machine);
            let refused = Claim::take(machine).is_none() && busy(machine);
            drop(first);
            let _ = done.send(refused && !busy(machine) && Claim::take(machine).is_some());
        });
        assert_eq!(wait.recv_timeout(Duration::from_secs(60)), Ok(true));
    }
}
