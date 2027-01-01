//! The host's side of every lease: promote the queue, prepare a box for its
//! holder, end leases whose run, heartbeat or time is gone, and release with
//! the cleanup check. One driver per server; restart resumes host work.
use super::{
    exclusion, images, inventory, power,
    release::{Readiness, Requirements},
    rules::{self, Ending, Phase, Settle},
    snapshot::{self, Stop, Vm},
};
use crate::{
    Api, App,
    changes::{About, What},
    conflict,
    loops::{On, REST, run_loop, waits},
    runner::{
        boxes::{self as transport, Fingerprint, Outcome, Target},
        client::Fault,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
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
pub(crate) const NOT_LENT: &str = "Windows machines are for dev checks only and are never lent as test boxes. Use one as this project's dev target.";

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
        Instant::now(),
        |app, _, look| {
            Box::pin(async move {
                if *look <= Instant::now() {
                    *look = Instant::now() + power::every();
                    power::spawn_pass(app);
                }
                let next = look.saturating_duration_since(Instant::now());
                let open = if tick(app).await? { OPEN } else { REST };
                Ok(next.clamp(Duration::from_millis(100), open))
            })
        },
    );
    tokio::select! {
        _ = loans => {}
        () = seen => {}
    }
}

/// Whether a loan, or a request for one, is open.
async fn tick(app: &App) -> sqlx::Result<bool> {
    // A guest operation this process did not see finish: after a restart
    // its outcome is unknown. Report it once and never retry it.
    let interrupted = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT machine_id,coalesce(operation->>'op','') FROM test_boxes WHERE operation IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for (machine, op) in interrupted {
        let Some(claim) = Claim::take(machine) else {
            continue;
        };
        // A live worker could have finished between the scan and our claim.
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND operation IS NOT NULL)",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await?;
        if pending {
            interrupt(app, &claim, &op).await?;
        }
    }
    let now: f64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::float8")
        .fetch_one(&app.db)
        .await?;
    let leases = sqlx::query_as::<_, (Uuid, Uuid, String, bool, f64, f64)>(&format!(
        "SELECT x.machine_id,x.id,x.phase,{LIVE} AND p.live,
            extract(epoch FROM x.heartbeat_until)::float8,extract(epoch FROM x.until)::float8
         FROM box_leases x JOIN box_pool p USING(machine_id)",
    ))
    .fetch_all(&app.db)
    .await?;
    for (machine, id, phase, run_alive, heartbeat_until, until) in leases {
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
                    until,
                };
                if let Some(ending) = rules::verdict(&facts, now)
                    && !busy(machine)
                {
                    let seen = (id, heartbeat_until, until);
                    end_if(app, machine, ending, None, Some(seen)).await?;
                }
            }
        }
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
    // Only a Windows machine could meet these, and none is ever lent.
    let unmet = sqlx::query(
        "UPDATE box_queue q SET status='cancelled',finished_at=now(),problem=$1,end_reason=$1
         WHERE status IN ('waiting','blocked') AND (platform='windows'
            OR EXISTS(SELECT FROM test_boxes b WHERE b.machine_id=q.machine_id AND b.platform='windows'))",
    )
    .bind(NOT_LENT)
    .execute(&app.db)
    .await?;
    if unmet.rows_affected() > 0 {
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

pub(super) async fn candidates(db: &sqlx::PgPool) -> sqlx::Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as(&format!(
        "SELECT t.queue_id,t.machine_id FROM box_turns t JOIN box_queue x ON x.id=t.queue_id
         JOIN test_boxes b ON b.machine_id=t.machine_id JOIN dev_machines d ON d.id=t.machine_id
         WHERE t.position=1 AND b.state='idle' AND b.operation IS NULL AND b.start_after<=now() AND {LIVE}
           AND b.platform<>'windows'
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=t.machine_id)
         ORDER BY x.lane,x.created_at,x.id,(t.reachable OR b.domain IS NOT NULL) DESC,t.equipped DESC,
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
            EXISTS(SELECT FROM acceptance_checks a WHERE a.machine_id=m.machine_id AND a.status IN ('queued','running'))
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
            'preparing',now()+make_interval(mins=>x.minutes),now()+make_interval(secs=>$2),x.request_key,x.id,
            x.grant_id,x.environment_revision
         FROM box_queue x JOIN box_turns m ON m.queue_id=x.id
         JOIN test_boxes b ON b.machine_id=m.machine_id
         WHERE x.id=$1 AND m.machine_id=$3 AND m.position=1 AND b.state='idle' AND b.operation IS NULL
           AND b.start_after<=now() AND b.platform<>'windows' AND x.status IN ('waiting','blocked') AND {LIVE} FOR UPDATE OF x,b ON CONFLICT DO NOTHING RETURNING machine_id",
    ))
    .bind(queued)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .bind(machine)
    .fetch_optional(&mut *tx)
    .await?;
    if machine.is_some() {
        sqlx::query(
            "UPDATE box_queue SET status='preparing',last_machine=$2,problem=NULL WHERE id=$1",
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
            if let Err(e) = release(&app, &claim, false).await {
                eprintln!("Test box release failed: {e}");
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
    // A replacement loan, heartbeat or extension after the scan wins.
    Ok(sqlx::query(
        "UPDATE box_leases SET phase='releasing',ending=$2,
            end_reason=box_end_reason(project_id,login,grant_id,run_id,release_id,request_id,machine_id,$2)
         WHERE machine_id=$1 AND phase IN ('held','cleanup') AND ($3::uuid IS NULL OR release_id=$3)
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
        if let Err(e) = release(&app, &claim, false).await {
            eprintln!("Test box release failed: {e}");
        }
    });
}

/// The facts a lease's host work needs, read under its claim.
#[derive(sqlx::FromRow)]
pub(super) struct Work {
    pub lease: Uuid,
    platform: String,
    snapshots: bool,
    pub run: Option<Uuid>,
    pub project: Option<Uuid>,
    run_alive: bool,
    #[sqlx(flatten)]
    pub target: Target,
    before: Option<Value>,
    round_done: bool,
    #[sqlx(json)]
    return_log: ReturnLog,
    note: Option<String>,
    ending: Option<String>,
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
        "SELECT x.id AS lease,x.run_id AS run,x.project_id AS project,{LIVE} AS run_alive,
            b.platform,b.account,m.address,b.peer_id,x.before,x.return_log,x.residue IS NOT NULL AS round_done,x.note,x.ending,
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

const STAGING: &str = "Check ~/work, ~/.cache/subfloor/test-files, ~/.cache/subfloor/scratch and any former runner's .sf-tests and drive-workspaces. The host could not verify removal of private guest copies.";
pub(super) const UNKNOWN: &str = "A command on this box did not report back. Verify it and its children are no longer running, and check its changes.";

/// This includes guest copies made before the shared pool existed. A
/// fingerprint alone cannot prove that the private copies are gone.
pub(super) async fn tidy(
    app: &App,
    machine: Uuid,
    target: &Target,
    project: Option<Uuid>,
    keep: Option<Uuid>,
) -> sqlx::Result<Option<&'static str>> {
    let aliases = sqlx::query_scalar::<_, Uuid>(
        "SELECT machine_id FROM box_aliases WHERE box_id=$1 UNION SELECT $1",
    )
    .bind(machine)
    .fetch_all(&app.db)
    .await?;
    match transport::tidy(target, &aliases, project, keep, rules::ROOM_AFTER_MOVE).await {
        Ok(Outcome::Exited(0)) => {}
        Ok(Outcome::NotStarted(fault)) => return Ok(Some(unreached(fault, NO_ANSWER))),
        _ => return Ok(Some(NEEDS_LOOK)),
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

/// Whose compiled code can be on a rolling box: the last holder's.
pub(super) async fn keeps(app: &App, machine: Uuid) -> sqlx::Result<Option<Uuid>> {
    let last = sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT project_id FROM box_events WHERE machine_id=$1 AND kind='taken'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(machine)
    .fetch_optional(&app.db)
    .await?;
    Ok(last.flatten())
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

/// Check the device and fingerprint the box before handing it over. Every
/// refusal is one fixed sentence the waiting agent reads on its next poll.
pub(super) async fn prepare(
    app: &App,
    claim: &Claim,
    paired: Option<&exclusion::Check>,
) -> anyhow::Result<()> {
    let machine = claim.0;
    let Some(w) = work(app, machine, "preparing").await? else {
        return Ok(());
    };
    if w.blocked {
        return Ok(refuse(app, machine, &w, NEEDS_LOOK).await?);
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
            release(app, claim, false).await?;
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
        return Ok(refuse(app, machine, &w, message).await?);
    }
    match power::wake(app, machine, &w.target).await? {
        Ok(started) if online || started => {}
        Ok(_) => return Ok(refuse(app, machine, &w, transport::OFFLINE).await?),
        // It runs and does not let the server in: a repair, not a start.
        Err(Stop::Unreached(fault)) if fault != Fault::NoAnswer => {
            return Ok(refuse(app, machine, &w, unreached(fault, NO_ANSWER)).await?);
        }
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
    if let Some(message) = tidy(app, machine, &w.target, None, w.project).await? {
        if message == NEEDS_LOOK || w.snapshots {
            let gap = transport::fingerprint(&w.target)
                .await
                .ok()
                .as_ref()
                .and_then(super::manage::setup_gap);
            look(
                app,
                machine,
                if gap.is_some() { "setup" } else { "changes" },
                &[],
                &[],
                Some(gap.unwrap_or(STAGING)),
                None,
            )
            .await?;
        }
        return Ok(refuse(app, machine, &w, message).await?);
    }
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
                return Ok(refuse(
                    app,
                    machine,
                    &w,
                    "The guest OS differs from the Tailscale inventory.",
                )
                .await?);
            }
            Err(fault) => return Ok(refuse(app, machine, &w, unreached(fault, NO_ANSWER)).await?),
        }
    }
    // The pack layer goes on before the reference is taken; what it puts
    // under /opt/subfloor is the host's, never the holder's leftover.
    if missing.is_none() {
        pack_layer(app, &w).await?;
    }
    let fingerprint = match transport::fingerprint(&w.target).await {
        Ok(fingerprint) => fingerprint,
        Err(fault) => {
            if w.snapshots {
                snapshot::blocked(app, machine, &Stop::Unreached(fault)).await?;
            }
            return Ok(refuse(app, machine, &w, unreached(fault, NO_ANSWER)).await?);
        }
    };
    let credentials = transport::credentials(&fingerprint);
    if !credentials.is_empty() {
        look(app, machine, "credentials", &[], &credentials, None, None).await?;
        return Ok(refuse(app, machine, &w, NEEDS_LOOK).await?);
    }
    if let Some(gap) = super::manage::setup_gap(&fingerprint) {
        look(app, machine, "setup", &[], &[], Some(gap), None).await?;
        return Ok(refuse(app, machine, &w, NEEDS_LOOK).await?);
    }
    if missing.is_none() {
        missing = match missing_capability(&w.target, &w.capabilities, &fingerprint).await {
            Ok(tool) => tool.map(str::to_owned),
            Err(message) => return Ok(refuse(app, machine, &w, message).await?),
        };
    }
    if let Some(tool) = missing {
        // A confirmed absence on a clean, reachable machine is a fit
        // problem only when the host has no supported setup operation.
        // All uncertain results and machine faults still go to repair.
        if !w.uncertain && !super::repair::installable(&w.platform, &tool) {
            if w.snapshots && !reset_after_use(app, machine, &w).await? {
                return Ok(());
            }
            return Ok(mismatch(app, machine, &w, &tool).await?);
        }
        let note = format!("Check the required executable: {tool}.");
        look(app, machine, "capability", &[tool], &[], Some(&note), None).await?;
        return Ok(refuse(app, machine, &w, NEEDS_LOOK).await?);
    }
    let mut tx = app.db.begin().await?;
    // Order final admission with a timeout that raced preparation. If the
    // cancellation won, the following LIVE check must see it.
    sqlx::query("SELECT id FROM box_queue WHERE id=(SELECT request_id FROM box_leases WHERE id=$1) FOR UPDATE")
        .bind(w.lease)
        .execute(&mut *tx)
        .await?;
    let granted = sqlx::query(&format!(
        "UPDATE box_leases x SET phase='held',before=$2,until=now()+(until-taken_at),taken_at=now(),
            heartbeat_until=now()+make_interval(secs=>$3),image=$4,base_gen=$5
         WHERE id=$1 AND phase='preparing' AND ({LIVE} OR ($6 AND x.holder_kind='upkeep'))
            AND EXISTS (SELECT FROM box_admission b WHERE b.machine_id=x.machine_id AND b.live
                   AND (NOT b.paused OR $7) AND b.state='idle')",
    ))
    .bind(w.lease)
    .bind(json!(fingerprint))
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .bind(image)
    .bind(generation)
    .bind(paired.is_some())
    .bind(paired.is_some_and(|check| check.assigned))
    .execute(&mut *tx)
    .await?;
    if granted.rows_affected() == 0 {
        sqlx::query(
            "UPDATE box_leases SET phase='releasing',before=$2,ending='run_ended'
                     WHERE id=$1 AND phase='preparing'",
        )
        .bind(w.lease)
        .bind(json!(fingerprint))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        release(app, claim, false).await?;
        return Ok(());
    }
    sqlx::query("UPDATE box_queue SET status='held' WHERE id=(SELECT request_id FROM box_leases WHERE id=$1) AND finished_at IS NULL")
        .bind(w.lease).execute(&mut *tx).await?;
    if image != Some("ready") {
        sqlx::query(
            "UPDATE test_boxes SET os=$2,checked_at=now(),reference=$3 WHERE machine_id=$1",
        )
        .bind(machine)
        .bind(json!(fingerprint.get("os")))
        .bind(json!(fingerprint))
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
    fingerprint: &Fingerprint,
) -> Result<Option<&'a str>, &'static str> {
    for tool in tools {
        if fingerprint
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
        if matches!(
            stop,
            Stop::Memory | Stop::Refused("start") | Stop::Unreached(Fault::NoAnswer)
        ) {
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
    finish(app, machine, w, "not_started").await?;
    sqlx::query("UPDATE box_queue SET problem=$2 WHERE id=$1 AND finished_at IS NULL")
        .bind(request)
        .bind(stop.message())
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

async fn refuse(app: &App, machine: Uuid, w: &Work, message: &'static str) -> sqlx::Result<()> {
    // Never lose a failed first contact. One machine finding is enough
    // for duty; each requester retains its own original place and fit.
    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE test_boxes SET state='needs_look',revision=revision+1,
            look=jsonb_build_object('reason','access','note',$2::text,'at',extract(epoch FROM now())::bigint)
        WHERE machine_id=$1 AND state='idle' AND platform<>'windows'")
        .bind(machine).bind(message).execute(&mut *tx).await?;
    sqlx::query("WITH receipt AS (
            INSERT INTO box_events(machine_id,kind,lease_id,run_id,request_key,project_id,login,detail)
            SELECT machine_id,'refused',id,run_id,request_key,project_id,login,jsonb_build_object('message',$2::text)
            FROM box_leases WHERE id=$1 RETURNING id)
        UPDATE box_blocks SET event_id=receipt.id,ending='refused' FROM receipt
        WHERE machine_id=$3 AND lease_id=$1 AND closed_at IS NULL")
        .bind(w.lease).bind(message).bind(machine).execute(&mut *tx).await?;
    // A request comes back once the machine is repaired. When that did not
    // change what it was refused for, it waits longer each time.
    sqlx::query(
        "INSERT INTO box_capability_gaps AS g(queue_id,machine_id,revision,image_id,tool,cause,recheck_at)
         SELECT q.id,b.machine_id,-1,i.id,'',
            concat_ws(' ',$2::text,b.look->>'reason',b.look->>'note',b.look->>'residue'),now()
         FROM box_leases l JOIN box_queue q ON q.id=l.request_id AND q.status='preparing'
         JOIN test_boxes b ON b.machine_id=l.machine_id
         LEFT JOIN box_images i ON i.machine_id=l.machine_id AND i.kind=l.image AND i.state='current'
            AND (l.image='fresh' OR i.project_id=l.project_id)
         WHERE l.id=$1
         ON CONFLICT(queue_id,machine_id) DO UPDATE SET revision=excluded.revision,
            image_id=excluded.image_id,tool=excluded.tool,cause=excluded.cause,
            tries=CASE WHEN g.cause=excluded.cause THEN g.tries+1 ELSE 1 END,
            recheck_at=CASE WHEN g.cause=excluded.cause THEN now()
                +($3::float8[])[least(g.tries,cardinality($3))]*interval '1 second' ELSE now() END",
    )
    .bind(w.lease)
    .bind(message)
    .bind(waits(AGAIN.0, AGAIN.1))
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

pub(super) fn findings(reason: &str, residue: &[String], credentials: &[String]) -> Value {
    let shown: Vec<_> = residue.iter().take(100).map(|line| display(line)).collect();
    json!({"reason":reason,"residue":shown,
        "more":residue.len().saturating_sub(100),
        "credentials":credentials.iter().take(20).collect::<Vec<_>>()})
}

/// Withhold the box for host repair or owner review. Preserve any active
/// legacy cleanup turn. Residue lines are bounded and omit values. On
/// Windows nothing was seen, only the shared route failed: no mark.
async fn look(
    app: &App,
    machine: Uuid,
    reason: &str,
    residue: &[String],
    credentials: &[String],
    note: Option<&str>,
    ending: Option<&str>,
) -> sqlx::Result<()> {
    let mut look = findings(reason, residue, credentials);
    look["note"] = json!(note);
    look["ending"] = json!(ending);
    if ending.is_some() && credentials.is_empty() {
        look["retry_minutes"] = json!(1);
    }
    let result = if reason == "changes" { "left" } else { reason };
    sqlx::query(
        "UPDATE test_boxes SET state='needs_look',look=$2||jsonb_build_object('at',extract(epoch FROM now())::bigint)
                ||CASE WHEN state='needs_look' AND look ? 'devops' THEN jsonb_build_object('devops',look->'devops') ELSE '{}' END,
            cleanup=jsonb_build_object('result',$3::text,'at',extract(epoch FROM now())::bigint),revision=revision+1
         WHERE machine_id=$1 AND platform<>'windows'",
    )
    .bind(machine)
    .bind(look)
    .bind(result)
    .execute(&app.db)
    .await?;
    Ok(())
}

pub enum Released {
    Clean,
    /// Snapshot mode: the VM is back on its image and off.
    Reset,
    /// Snapshot mode: the reset stopped; withhold for diagnosis.
    Blocked,
    /// The changes the holding agent gets back, once.
    Returned(Vec<String>),
    NeedsLook,
}

/// A managed probe boots a temporary copy. Complete the return before
/// the same operation reserves the guest for its next step. Interrupted
/// callers still leave a releasing lease for the driver.
pub(crate) async fn finish_probe(app: &App, guest: Option<Claim>) -> anyhow::Result<()> {
    if let Some(claim) = guest {
        anyhow::ensure!(
            matches!(release(app, &claim, false).await?, Released::Reset),
            "The managed dev target could not reset after the runner check."
        );
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Inspection {
    pub after: Fingerprint,
    pub residue: Vec<String>,
    pub credentials: Vec<String>,
    moves: Vec<String>,
    ends: Vec<String>,
}

impl Inspection {
    pub fn reason(&self) -> &'static str {
        if !self.credentials.is_empty() {
            "credentials"
        } else if self.residue.iter().any(|line| line == NO_ANSWER) {
            "unreachable"
        } else {
            "changes"
        }
    }

    // A failed private cleanup is not a request to move those copies.
    // The host has already tried twice; leave it for a later recheck.
    fn can_clear(&self) -> bool {
        self.credentials.is_empty()
            && !self
                .residue
                .iter()
                .any(|line| matches!(line.as_str(), STAGING | NO_ANSWER))
    }

    fn only_tmp(&self) -> bool {
        !self.moves.is_empty()
            && self.moves.len() == self.residue.len()
            && self.moves.iter().all(|path| path.starts_with("/tmp/"))
    }

    /// What only a boot starts has ended a minute later.
    fn booted(&self) -> bool {
        let uptime = self.after.get("uptime").and_then(|s| s.first());
        uptime.is_some_and(|s| s.parse().is_ok_and(|seconds: u64| seconds < 180))
    }

    fn headless(after: &Fingerprint) -> bool {
        after.get("access").is_some_and(|access| {
            access.contains("admin") && access.contains("headless") && !access.contains("desktop")
        })
    }
}

// One journal per return, including the first pass when a live holder gets
// a cleanup round. Only scrubbed display lines are durable.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ReturnLog {
    stay: BTreeSet<String>,
    moved: BTreeSet<String>,
    ended: BTreeSet<String>,
    leftovers: BTreeSet<String>,
    failures: BTreeSet<String>,
    tried: Vec<Value>,
    /// So many of `tried` are in the machine's open record already.
    #[serde(skip)]
    saved: usize,
}

// Cron and Serve contain settings. Keep user and group names, not account details.
fn display(line: &str) -> String {
    let name = match line.split_once(": ") {
        Some((kind, _)) if kind.starts_with("cron ") || kind.starts_with("tailscale serve ") => {
            kind
        }
        Some((kind, value)) if kind.starts_with("user ") || kind.starts_with("group ") => {
            &line[..kind.len() + 2 + value.find([' ', ':']).unwrap_or(value.len())]
        }
        _ => line,
    };
    crate::vault::scrub::scrub(name).into_owned()
}

impl ReturnLog {
    fn tried(&mut self, line: String) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        self.tried.push(json!({"who":"engine","at":at,"line":line}));
    }

    pub fn detail(&self) -> Value {
        let mut detail = json!({"tried":self.tried,"failures":self.failures});
        for (name, lines) in [
            ("may_stay", &self.stay),
            ("moved", &self.moved),
            ("ended", &self.ended),
        ] {
            detail[name] = json!(lines.iter().take(100).collect::<Vec<_>>());
            detail[format!("{name}_more")] = json!(lines.len().saturating_sub(100));
        }
        detail
    }

    fn sort(&mut self, after: Fingerprint, lines: Vec<String>) -> Inspection {
        use rules::Clearing::*;
        let mut found = Inspection {
            after,
            ..Default::default()
        };
        for raw in lines {
            let rule = rules::clearing(&raw, &found.after);
            let line = display(&raw);
            if rule == Stay {
                self.stay.insert(line);
                continue;
            }
            self.leftovers.insert(line.clone());
            match rule {
                Move => found.moves.push(raw.split_once(": ").unwrap().1.to_owned()),
                End => found.ends.push(line.clone()),
                Person if raw.starts_with("saved credential: ") => {
                    found
                        .credentials
                        .push(display(&raw["saved credential: ".len()..]));
                    continue;
                }
                _ => {}
            }
            found.residue.push(line);
        }
        self.tried(format!(
            "Look: {} findings, {} sign-in places",
            found.residue.len(),
            found.credentials.len()
        ));
        found
    }

    // One writer holds the physical claim. Count each drift line once per
    // return, not once per settling look. Keep the 500 most recent lines.
    async fn save(
        &self,
        app: &App,
        machine: Uuid,
        loan: Uuid,
        recheck: bool,
        found: &Inspection,
    ) -> sqlx::Result<()> {
        let mut tx = app.db.begin().await?;
        if recheck {
            sqlx::query(
                "UPDATE box_blocks SET tried=tried||$2 WHERE machine_id=$1 AND closed_at IS NULL",
            )
            .bind(machine)
            .bind(json!(self.tried[self.saved..]))
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query("UPDATE box_leases SET return_log=$2 WHERE id=$1")
                .bind(loan)
                .bind(json!(self))
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO box_drift(machine_id,line)
            SELECT $1,unnest($2::text[]) ON CONFLICT(machine_id,line)
            DO UPDATE SET last_seen=now(),sightings=box_drift.sightings+1",
        )
        .bind(machine)
        .bind(self.stay.iter().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM box_drift WHERE machine_id=$1 AND line IN
            (SELECT line FROM box_drift WHERE machine_id=$1 ORDER BY last_seen DESC,line OFFSET 500)")
            .bind(machine).execute(&mut *tx).await?;
        // An item may also end during the quiet period or the borrower's
        // cleanup. Do not claim the engine stopped it in the event.
        let remaining: BTreeSet<_> = found
            .residue
            .iter()
            .cloned()
            .chain(
                found
                    .credentials
                    .iter()
                    .map(|path| format!("saved credential: {path}")),
            )
            .collect();
        let unreachable = found.reason() == "unreachable";
        let outcomes: Vec<_> = self
            .leftovers
            .iter()
            .map(|line| {
                if remaining.contains(line) {
                    "still there"
                } else if line
                    .split_once(": ")
                    .is_some_and(|(_, path)| self.moved.contains(path))
                {
                    "moved"
                } else if unreachable {
                    "still there"
                } else {
                    "ended"
                }
            })
            .collect();
        sqlx::query("INSERT INTO box_leftovers(machine_id,project_id,lease_id,line,outcome)
            SELECT $1,p.project_id,$2,l.line,l.outcome FROM
                (SELECT project_id FROM box_leases WHERE id=$2 UNION
                 SELECT project_id FROM box_blocks WHERE machine_id=$1 AND lease_id=$2 AND closed_at IS NULL) p,
                unnest($3::text[],$4::text[]) l(line,outcome) WHERE p.project_id IS NOT NULL
            ON CONFLICT(lease_id,line) DO UPDATE SET outcome=excluded.outcome,at=now()")
            .bind(machine).bind(loan).bind(self.leftovers.iter().collect::<Vec<_>>())
            .bind(outcomes).execute(&mut *tx).await?;
        tx.commit().await
    }
}

pub(super) struct Return<'a> {
    pub machine: Uuid,
    pub loan: Uuid,
    pub target: &'a Target,
    pub before: Option<&'a Fingerprint>,
    pub uncertain: bool,
    pub stopped: bool,
    pub work: Option<&'a Work>,
    /// Whose compiled code waits here for its next loan. It is no leftover.
    pub keep: Option<Uuid>,
}

impl Return<'_> {
    async fn inspect(&self, app: &App, log: &mut ReturnLog) -> sqlx::Result<Inspection> {
        let project = self.work.and_then(|w| w.project);
        // What did not report back may still write there.
        let keep = self.keep.filter(|_| !self.uncertain);
        let mut lines = Vec::new();
        if tidy(app, self.machine, self.target, project, keep)
            .await?
            .is_some()
            && tidy(app, self.machine, self.target, project, keep)
                .await?
                .is_some()
        {
            lines.push(STAGING.to_owned());
        }
        let after = match transport::fingerprint(self.target).await {
            Ok(fp) => fp,
            Err(_) => match transport::fingerprint(self.target).await {
                Ok(fp) => fp,
                Err(_) => {
                    lines.push(NO_ANSWER.to_owned());
                    return Ok(log.sort(Fingerprint::new(), lines));
                }
            },
        };
        lines.extend(
            transport::credentials(&after)
                .into_iter()
                .map(|c| format!("saved credential: {c}")),
        );
        if let Some(gap) = super::manage::setup_gap(&after) {
            lines.push(gap.to_owned());
        }
        // A stopped run alone is not residue. Where we cannot stop
        // processes, compare the full inventory instead, also on recheck.
        let strict = self.uncertain && self.stopped && !Inspection::headless(&after);
        match self.before {
            Some(b) if strict => lines.extend(transport::diff(b, &after)),
            Some(b) => lines.extend(transport::rolling_diff(b, &after)),
            None if self.work.is_some() => {
                lines.push("The pre-run inventory is missing.".to_owned())
            }
            None => (),
        }
        if self.uncertain && !strict {
            lines.push(UNKNOWN.to_owned());
        }
        Ok(log.sort(after, lines))
    }

    async fn wait(
        &self,
        app: &App,
        log: &ReturnLog,
        found: &Inspection,
        seconds: u64,
    ) -> sqlx::Result<()> {
        if let Some(w) = self.work {
            sqlx::query("UPDATE box_leases SET return_log=$2 WHERE id=$1")
                .bind(w.lease)
                .bind(json!(log))
                .execute(&app.db)
                .await?;
            let mut detail = findings(found.reason(), &found.residue, &found.credentials);
            detail["seconds"] = json!(seconds);
            event(
                app,
                self.machine,
                "settling_session",
                Some(w.lease),
                w.run,
                detail,
            )
            .await;
        }
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        Ok(())
    }

    /// Keep the claim throughout. Moving opens one connection *before* the
    /// quiet interval. Rechecks use the same clearing steps, and wait only
    /// for a machine that has just started.
    pub async fn clear(
        mut self,
        app: &App,
        holder_round: bool,
    ) -> sqlx::Result<(Inspection, ReturnLog)> {
        let mut log = self.work.map(|w| w.return_log.clone()).unwrap_or_default();
        let mut found = self.inspect(app, &mut log).await?;
        let mut waits = self.work.is_some() || found.booted();
        let settle = waits && found.can_clear() && !found.residue.is_empty();
        let can_move = found.can_clear() && !found.moves.is_empty();
        if can_move {
            self.put_aside(&mut log, &found, !holder_round).await;
        }
        if settle {
            self.wait(app, &log, &found, 15).await?;
        }
        if settle || can_move {
            found = self.inspect(app, &mut log).await?;
        }
        let offer = holder_round && found.can_clear() && !found.residue.is_empty();
        if !offer
            && found.can_clear()
            && Inspection::headless(&found.after)
            && !found.ends.is_empty()
            && let Some(before) = self.before
        {
            found = self.stop(app, &mut log, found, before).await?;
        }
        let mut restarted = false;
        while !offer && found.can_clear() && !found.residue.is_empty() {
            if waits {
                self.wait(app, &log, &found, 45).await?;
            }
            if !found.moves.is_empty() {
                self.put_aside(&mut log, &found, true).await;
            }
            if waits || !found.moves.is_empty() {
                found = self.inspect(app, &mut log).await?;
            }
            // Only a boot clears the rest: a mount, or a program that writes on.
            if restarted || !found.only_tmp() || !self.restart(app, &mut log, &found).await? {
                break;
            }
            (restarted, waits) = (true, true);
            found = self.inspect(app, &mut log).await?;
        }
        if !offer {
            log.save(app, self.machine, self.loan, self.work.is_none(), &found)
                .await?;
        }
        Ok((found, log))
    }

    async fn put_aside(&self, log: &mut ReturnLog, found: &Inspection, last: bool) {
        // What did not report back may still use its files.
        let discard = last && !self.uncertain;
        let room = rules::ROOM_AFTER_MOVE;
        let (moved, reported) =
            transport::move_paths(self.target, self.loan, &found.moves, room, discard).await;
        log.tried(format!(
            "Moved {} of {} paths",
            moved.len(),
            found.moves.len()
        ));
        if !reported || moved.len() != found.moves.len() {
            log.failures
                .insert("Move failed or did not report back".into());
        }
        log.moved.extend(moved.iter().map(|path| display(path)));
    }

    /// Once for each time the machine is withheld. That, and when to look
    /// again, is saved first: whatever stops this half way or keeps the machine
    /// from starting, an open return or the next of the usual retries goes on.
    async fn restart(
        &mut self,
        app: &App,
        log: &mut ReturnLog,
        found: &Inspection,
    ) -> sqlx::Result<bool> {
        const LINE: &str = "Restarting the machine to clear /tmp";
        let before: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM box_blocks WHERE machine_id=$1 AND closed_at IS NULL
                AND tried @> jsonb_build_array(jsonb_build_object('line',$2::text)))",
        )
        .bind(self.machine)
        .bind(LINE)
        .fetch_one(&app.db)
        .await?;
        if before || log.tried.iter().any(|entry| entry["line"] == LINE) {
            return Ok(false);
        }
        let Some(vm) = power::restartable(app, self.machine).await? else {
            return Ok(false);
        };
        log.tried(LINE.into());
        if let Some(w) = self.work {
            sqlx::query("UPDATE box_leases SET return_log=$2 WHERE id=$1")
                .bind(w.lease)
                .bind(json!(log))
                .execute(&app.db)
                .await?;
        } else {
            let mut look = findings("changes", &found.residue, &[]);
            look["retry_minutes"] = json!(1);
            let mut tx = app.db.begin().await?;
            sqlx::query(
                "UPDATE test_boxes SET state='needs_look',look=coalesce(look,'{}')||$2
                    ||jsonb_build_object('at',extract(epoch FROM now())::bigint) WHERE machine_id=$1",
            )
            .bind(self.machine)
            .bind(look)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE box_blocks SET tried=tried||$2 WHERE machine_id=$1 AND closed_at IS NULL",
            )
            .bind(self.machine)
            .bind(json!(log.tried))
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            log.saved = log.tried.len();
        }
        match power::restart(app, &vm, self.target).await? {
            None => return Ok(false),
            Some(Err(stop)) => log.tried(stop.message().into()),
            Some(Ok(())) => {}
        }
        // No command survives it.
        self.uncertain = false;
        Ok(true)
    }

    async fn stop(
        &mut self,
        app: &App,
        log: &mut ReturnLog,
        found: Inspection,
        before: &Fingerprint,
    ) -> sqlx::Result<Inspection> {
        let reported =
            transport::stop_work(self.target, before, &found.after, rules::STOP_GRACE).await;
        if !reported {
            log.failures
                .insert("Stop failed or did not report back".into());
            log.tried("Stop failed or did not report back".into());
        }
        if reported && self.uncertain {
            self.uncertain = transport::quiescence_supported(&found.after)
                && !transport::quiescent(self.target).await;
        }
        if reported {
            log.tried(format!(
                "Stopped account work; checking {} findings",
                found.ends.len()
            ));
        }
        let next = self.inspect(app, log).await?;
        if next.reason() != "unreachable" && reported {
            let ended: Vec<_> = found
                .ends
                .into_iter()
                .filter(|line| !next.ends.contains(line))
                .collect();
            log.ended.extend(ended);
        }
        Ok(next)
    }
}

/// Release a lease already marked `releasing` under the physical guest claim.
pub async fn release(app: &App, claim: &Claim, voluntary: bool) -> anyhow::Result<Released> {
    let machine = claim.0;
    let _exclusive = activity(machine).write_owned().await;
    let Some(mut w) = work(app, machine, "releasing").await? else {
        return Ok(Released::Clean);
    };
    // A crash after blocking but before finishing the lease does not
    // authorize a second reset (or another attempt at rolling cleanup).
    if w.blocked {
        finish(app, machine, &w, "needs_look").await?;
        return Ok(Released::NeedsLook);
    }
    if w.snapshots {
        return release_snapshot(app, machine, &w).await;
    }
    // Someone may have shut it down during the loan. The look at what is left
    // needs it up, and says so itself when it does not come.
    let _ = power::wake(app, machine, &w.target).await?;
    let ending = w.ending.as_deref();
    let before = w
        .before
        .clone()
        .and_then(|b| serde_json::from_value(b).ok());
    let (found, log) = Return {
        machine,
        loan: w.lease,
        target: &w.target,
        before: before.as_ref(),
        uncertain: w.uncertain,
        stopped: ending == Some(Ending::RunEnded.as_str()),
        work: Some(&w),
        keep: w.project,
    }
    .clear(app, voluntary && !w.round_done)
    .await?;
    w.return_log = log;
    let reason = found.reason();
    let can_clear = found.can_clear();
    let Inspection {
        after,
        residue,
        credentials,
        ..
    } = found;
    match rules::settle(
        !residue.is_empty(),
        !credentials.is_empty(),
        voluntary && can_clear,
        w.round_done,
    ) {
        Settle::Clean => {
            sqlx::query(
                "UPDATE test_boxes SET reference=$2,os=$3,checked_at=now(),
                    cleanup=jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint)
                 WHERE machine_id=$1",
            )
            .bind(machine)
            .bind(json!(after))
            .bind(json!(after.get("os")))
            .execute(&app.db)
            .await?;
            finish(app, machine, &w, "clean").await?;
            Ok(Released::Clean)
        }
        Settle::ReturnToAgent => {
            let mut detail = findings(reason, &residue, &credentials);
            let mut lines = residue;
            lines.truncate(100);
            detail["items"] = json!(lines.len());
            sqlx::query(
                "UPDATE box_leases SET phase='cleanup',residue=$2,ending=NULL,return_log=$4,
                    until=greatest(until,now()+make_interval(mins=>$3)) WHERE id=$1",
            )
            .bind(w.lease)
            .bind(json!(lines))
            .bind(rules::CLEANUP_MINUTES as i32)
            .bind(json!(w.return_log))
            .execute(&app.db)
            .await?;
            event(app, machine, "returned", Some(w.lease), w.run, detail).await;
            app.changed_in(What::about(About::Machines));
            Ok(Released::Returned(lines))
        }
        Settle::NeedsLook => {
            look(
                app,
                machine,
                reason,
                &residue,
                &credentials,
                if residue.iter().any(|line| line == UNKNOWN) {
                    Some(UNKNOWN)
                } else {
                    w.note.as_deref()
                },
                ending,
            )
            .await?;
            finish(app, machine, &w, "needs_look").await?;
            Ok(Released::NeedsLook)
        }
    }
}

pub(super) async fn finish(app: &App, machine: Uuid, w: &Work, result: &str) -> sqlx::Result<()> {
    let extra = if !w.snapshots && matches!(result, "clean" | "needs_look") {
        w.return_log.detail()
    } else {
        json!({})
    };
    sqlx::query(
        "WITH ended AS (DELETE FROM box_leases WHERE id=$1 AND machine_id=$5
            RETURNING id,request_id,machine_id,retry_tool,run_id,request_key,project_id,login,ending,
                coalesce(end_reason,box_end_reason(project_id,login,grant_id,run_id,release_id,
                    request_id,machine_id,coalesce(ending,$3))) AS reason,
                retry_tool IS NOT NULL AND $2 AND $3 IN ('clean','reset') AS resume
        ), recorded AS (
            INSERT INTO box_events(machine_id,kind,lease_id,run_id,request_key,project_id,login,detail)
            SELECT e.machine_id,'released',e.id,e.run_id,e.request_key,e.project_id,e.login,
                jsonb_build_object('result',$3::text,'ending',e.ending,'uncertain',$4::boolean,'end_reason',e.reason)
                || $6::jsonb
                || CASE WHEN $3='needs_look' THEN coalesce(b.look - 'note' - 'retry_minutes','{}')
                        ELSE '{}' END
            FROM ended e JOIN test_boxes b USING(machine_id) RETURNING id,lease_id
        ), linked AS (
            UPDATE box_blocks SET event_id=r.id FROM recorded r
            WHERE box_blocks.lease_id=r.lease_id AND closed_at IS NULL)
        UPDATE box_queue q SET
          status=CASE WHEN status='preparing' THEN 'waiting' WHEN e.resume THEN 'blocked'
                      WHEN $2 THEN 'finished' ELSE 'cancelled' END,
          machine_id=CASE WHEN e.resume THEN e.machine_id ELSE q.machine_id END,
          image=CASE WHEN e.resume AND $3='reset' THEN 'fresh' ELSE q.image END,
          capabilities=CASE WHEN e.resume THEN array_append(q.capabilities,e.retry_tool) ELSE q.capabilities END,
          created_at=CASE WHEN e.resume THEN clock_timestamp() ELSE q.created_at END,
          end_reason=CASE WHEN status<>'preparing' AND NOT e.resume THEN e.reason END,
          finished_at=CASE WHEN status<>'preparing' AND NOT e.resume THEN clock_timestamp() END,problem=$3
        FROM ended e WHERE q.id=e.request_id AND finished_at IS NULL",
    )
    .bind(w.lease)
    .bind(w.run_alive)
    .bind(result)
    .bind(w.uncertain)
    .bind(machine)
    .bind(extra)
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
            WHERE run_id=$1 AND heartbeat_until>now() AND phase IN ('preparing','held','cleanup')",
    )
    .bind(run)
    .bind(seconds)
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        eprintln!("Could not renew a test box lease: {e}");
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
