//! The host's side of every lease: promote the queue, prepare a box for its
//! holder, end leases whose run, heartbeat or time is gone, and release with
//! the cleanup check. One driver per server; restart resumes host work.
use super::{
    exclusion, images,
    release::ALIVE,
    rules::{self, Ending, Phase, Settle},
    snapshot::{self, Stop, Vm},
};
use crate::{
    Api, App, conflict,
    runner::{
        boxes::{self as transport, Fingerprint, Outcome, Target},
        client::Fault,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

pub const NO_ANSWER: &str = "The test box did not answer. Try again later.";
pub const NEEDS_LOOK: &str =
    "This test box needs a clean-up first. DevOps is on it; try again later or take another.";
pub const NO_CLIENT: &str =
    "The server could not start its connection to the test box. The server log has the reason.";
pub const NOT_LET_IN: &str =
    "The test box refused the connection. Check its Tailscale SSH rule and account.";

/// What people and agents read when a box could not be used. `silent` is for
/// a box that did not answer at all.
pub fn unreached(fault: Fault, silent: &'static str) -> &'static str {
    match fault {
        Fault::Client => NO_CLIENT,
        Fault::Refused => NOT_LET_IN,
        Fault::NoAnswer => silent,
    }
}

static WAKE: Notify = Notify::const_new();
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
        poke();
    }
}
pub(super) fn busy(machine: Uuid) -> bool {
    BUSY.lock().expect("box claims").contains(&machine)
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

pub async fn driver(app: App, mut stop: watch::Receiver<bool>) {
    while !*stop.borrow() {
        if let Err(e) = tick(&app).await {
            eprintln!("Test box leases unavailable: {e}");
        }
        crate::environments::duty::tick(&app).await;
        tokio::select! {
            _ = WAKE.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = stop.changed() => {}
        }
    }
}

async fn tick(app: &App) -> sqlx::Result<()> {
    // A hypervisor change this process did not see finish: after a restart
    // its outcome is unknown. Report it once and never retry it.
    let interrupted = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT machine_id,coalesce(operation->>'op','') FROM test_boxes WHERE operation IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for (machine, op) in interrupted {
        if let Some(claim) = Claim::take(machine) {
            interrupt(app, &claim, &op).await?;
        }
    }
    let now: f64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::float8")
        .fetch_one(&app.db)
        .await?;
    let leases = sqlx::query_as::<_, (Uuid, String, bool, f64, f64)>(&format!(
        "SELECT x.machine_id,x.phase,coalesce(r.status='running' AND NOT r.cancel_requested,{ALIVE}),
            extract(epoch FROM x.heartbeat_until)::float8,extract(epoch FROM x.until)::float8
         FROM box_leases x LEFT JOIN runs r ON r.id=x.run_id",
    ))
    .fetch_all(&app.db)
    .await?;
    for (machine, phase, run_alive, heartbeat_until, until) in leases {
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
                    end(app, machine, ending).await?;
                }
            }
        }
    }
    let dropped = sqlx::query_as::<_, (Uuid, Option<Uuid>, Uuid)>(&format!(
        "DELETE FROM box_queue x WHERE x.seen_until<clock_timestamp() OR (x.run_id IS NOT NULL
            AND NOT EXISTS(SELECT FROM runs r WHERE r.id=x.run_id AND r.status='running' AND NOT r.cancel_requested))
            OR (x.release_id IS NOT NULL AND NOT {ALIVE})
         RETURNING x.machine_id,x.run_id,x.request_key",
    ))
    .fetch_all(&app.db)
    .await?;
    for (machine, run, key) in &dropped {
        event(
            app,
            *machine,
            "left_queue",
            None,
            *run,
            json!({"request_key":key}),
        )
        .await;
    }
    let waiters = sqlx::query_as::<_, (Uuid, Uuid, i16, f64)>(
        "SELECT q.id,q.machine_id,q.lane,extract(epoch FROM q.created_at)::float8
         FROM box_queue q JOIN test_boxes b USING (machine_id)
         WHERE b.state='idle' AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=q.machine_id)",
    )
    .fetch_all(&app.db)
    .await?
    .into_iter()
    .map(|(id, machine, lane, created)| rules::Waiter {
        id,
        machine,
        lane,
        created,
    })
    .collect::<Vec<_>>();
    let machines: HashSet<_> = waiters.iter().map(|w| w.machine).collect();
    for machine in machines {
        if let Some(head) = rules::ordered(machine, &waiters).first() {
            promote(app, head.id, machine).await?;
        }
    }
    if !dropped.is_empty() {
        app.changed();
    }
    Ok(())
}

/// Move the head waiter into the lease. The box's primary key makes a
/// second promotion for the same box a no-op. A box waits while a dev
/// runner check, a setup proof or an acceptance check uses its machine.
async fn promote(app: &App, queued: Uuid, machine: Uuid) -> sqlx::Result<()> {
    let _gate = exclusion::gate().await;
    let checking = exclusion::checking(machine);
    let mut tx = app.db.begin().await?;
    // The row lock orders this grant with setup proofs and acceptance
    // checks, which hold the same row while they decide.
    let (setup_live, acceptance) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT setup_until>clock_timestamp(),
            EXISTS(SELECT FROM acceptance_checks a WHERE a.machine_id=$1 AND a.status IN ('queued','running'))
         FROM machine_maintenance WHERE machine_id=$1 FOR UPDATE",
    )
    .bind(machine)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or((true, true));
    if !exclusion::may_grant(checking, setup_live, acceptance) {
        return Ok(());
    }
    let machine = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO box_leases(machine_id,holder_kind,run_id,release_id,project_id,login,role,image,why,phase,
            until,heartbeat_until,request_key)
         SELECT machine_id,holder_kind,run_id,release_id,project_id,login,role,image,why,'preparing',
            now()+make_interval(mins=>minutes),now()+make_interval(secs=>$2),request_key
         FROM box_queue WHERE id=$1 ON CONFLICT DO NOTHING RETURNING machine_id",
    )
    .bind(queued)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .fetch_optional(&mut *tx)
    .await?;
    if machine.is_some() {
        sqlx::query("DELETE FROM box_queue WHERE id=$1")
            .bind(queued)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if let Some(machine) = machine {
        app.changed();
        spawn_prepare(app, machine);
    }
    Ok(())
}

/// End a lease for a holder that is gone or out of time. The host releases
/// it with the full cleanup check; nobody needs to ask.
pub async fn end(app: &App, machine: Uuid, ending: Ending) -> sqlx::Result<bool> {
    let Some(claim) = Claim::take(machine) else {
        return Ok(false);
    };
    let ended = sqlx::query(
        "UPDATE box_leases SET phase='releasing',ending=$2 WHERE machine_id=$1 AND phase IN ('held','cleanup')",
    )
    .bind(machine)
    .bind(ending.as_str())
    .execute(&app.db)
    .await?
    .rows_affected()
        == 1;
    if ended {
        app.changed();
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = release(&app, &claim, false).await {
                eprintln!("Test box release failed: {e}");
            }
        });
    }
    Ok(ended)
}

fn spawn_prepare(app: &App, machine: Uuid) {
    let Some(claim) = Claim::take(machine) else {
        return;
    };
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(e) = prepare(&app, &claim).await {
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
pub(super) struct Work {
    pub lease: Uuid,
    snapshots: bool,
    pub run: Option<Uuid>,
    pub project: Option<Uuid>,
    run_alive: bool,
    pub target: Target,
    before: Option<Value>,
    round_done: bool,
    note: Option<String>,
    ending: Option<String>,
    uncertain: bool,
    /// A Ready image was asked for.
    ready: bool,
    /// An image was being written.
    saving: bool,
}

pub(super) async fn work(app: &App, machine: Uuid, phase: &str) -> sqlx::Result<Option<Work>> {
    type Row = (
        Uuid,
        Option<Uuid>,
        Option<Uuid>,
        bool,
        String,
        String,
        Option<Value>,
        bool,
        Option<String>,
        Option<String>,
        bool,
        bool,
        bool,
        bool,
    );
    let row = sqlx::query_as::<_, Row>(&format!(
        "SELECT x.id,x.run_id,x.project_id,coalesce(r.status='running' AND NOT r.cancel_requested,{ALIVE}),
            b.account,m.address,x.before,x.residue IS NOT NULL,x.note,x.ending,x.uncertain,b.reset='snapshots',
            coalesce(x.image='ready',false),x.saving IS NOT NULL
         FROM box_leases x JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=x.machine_id
         LEFT JOIN runs r ON r.id=x.run_id WHERE x.machine_id=$1 AND x.phase=$2",
    ))
    .bind(machine)
    .bind(phase)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(
        |(
            lease,
            run,
            project,
            run_alive,
            account,
            address,
            before,
            round_done,
            note,
            ending,
            uncertain,
            snapshots,
            ready,
            saving,
        )| Work {
            lease,
            snapshots,
            run,
            project,
            run_alive,
            target: Target { address, account },
            before,
            round_done,
            note,
            ending,
            uncertain,
            ready,
            saving,
        },
    ))
}

/// Check the device and fingerprint the box before handing it over. Every
/// refusal is one fixed sentence the waiting agent reads on its next poll.
async fn prepare(app: &App, claim: &Claim) -> anyhow::Result<()> {
    let machine = claim.0;
    let Some(w) = work(app, machine, "preparing").await? else {
        return Ok(());
    };
    // A restart in the middle of a save: its run is gone, the box is reset.
    if w.saving {
        sqlx::query(
            "UPDATE box_leases SET phase='releasing',saving=NULL,ending='run_ended' WHERE id=$1",
        )
        .bind(w.lease)
        .execute(&app.db)
        .await?;
        release(app, claim, false).await?;
        return Ok(());
    }
    if !w.run_alive {
        sqlx::query("DELETE FROM box_leases WHERE id=$1")
            .bind(w.lease)
            .execute(&app.db)
            .await?;
        event(app, machine, "dropped", Some(w.lease), w.run, json!({})).await;
        app.changed();
        return Ok(());
    }
    if w.snapshots {
        return prepare_snapshot(app, machine, &w).await;
    }
    let checked = match transport::status().await {
        Ok(status) => transport::device(&status, &w.target.address),
        Err(_) => Err("Check Tailscale on the server."),
    };
    if let Err(message) = checked {
        return Ok(refuse(app, machine, &w, message).await?);
    }
    // The pack layer goes on before the reference is taken; what it puts
    // under /opt/subfloor is the host's, never the holder's leftover.
    pack_layer(app, &w).await?;
    let fingerprint = match transport::fingerprint(&w.target).await {
        Ok(fingerprint) => fingerprint,
        Err(fault) => {
            return Ok(refuse(app, machine, &w, unreached(fault, NO_ANSWER)).await?);
        }
    };
    let credentials = transport::credentials(&fingerprint);
    if !credentials.is_empty() {
        look(app, machine, "credentials", &[], &credentials, None, None).await?;
        return Ok(refuse(app, machine, &w, NEEDS_LOOK).await?);
    }
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "UPDATE box_leases SET phase='held',before=$2,until=now()+(until-taken_at),taken_at=now(),
            heartbeat_until=now()+make_interval(secs=>$3) WHERE id=$1 AND phase='preparing'",
    )
    .bind(w.lease)
    .bind(json!(fingerprint))
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE test_boxes SET os=$2,checked_at=now() WHERE machine_id=$1")
        .bind(machine)
        .bind(json!(fingerprint.get("os")))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    event(app, machine, "taken", Some(w.lease), w.run, json!({})).await;
    app.changed();
    Ok(())
}

/// Snapshot mode: reset the VM to the lease's image, boot it and wait for the
/// box to answer. Any step that fails leaves the box for the owner; one
/// whose outcome is unknown is never tried again by the host.
async fn prepare_snapshot(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<()> {
    let (Some(vm), Some(start)) = (
        Vm::load(app, machine).await?,
        images::start(app, machine, w.project, w.ready).await?,
    ) else {
        return Ok(refuse(app, machine, w, snapshot::NO_IMAGE).await?);
    };
    let image = start.snapshot;
    let checked = match transport::status().await {
        Ok(status) => transport::tagged(&status, &w.target.address).map(|_| ()),
        Err(_) => Err("Check Tailscale on the server."),
    };
    if let Err(message) = checked {
        return Ok(refuse(app, machine, w, message).await?);
    }
    let lease = Some(w.lease);
    let stop = match snapshot::reset(app, &vm, &image, lease).await? {
        Err(stop) => Some(stop),
        Ok(()) => match snapshot::boot(app, &vm, &w.target, lease).await? {
            Ok(()) => None,
            // A box the host cannot work on goes back to its image, off.
            Err(Stop::Unreached(fault)) => Some(
                snapshot::reset(app, &vm, &image, lease)
                    .await?
                    .err()
                    .unwrap_or(Stop::Unreached(fault)),
            ),
            Err(stop) => Some(stop),
        },
    };
    if let Some(stop) = stop {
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
        return Ok(refuse(app, machine, w, NEEDS_LOOK).await?);
    }
    // The pack layer is checked at every take, whichever image it is.
    pack_layer(app, w).await?;
    sqlx::query(
        "UPDATE box_leases SET phase='held',until=now()+(until-taken_at),taken_at=now(),image=$3,base_gen=$4,
            heartbeat_until=now()+make_interval(secs=>$2) WHERE id=$1 AND phase='preparing'",
    )
    .bind(w.lease)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .bind(start.kind)
    .bind(start.base_gen)
    .execute(&app.db)
    .await?;
    event(
        app,
        machine,
        "taken",
        Some(w.lease),
        w.run,
        json!({"image":start.kind}),
    )
    .await;
    app.changed();
    Ok(())
}

/// The holder's add-on components on the box: the browsers when its project
/// uses the Browser add-on here. The server sends a verified tarball; the
/// box checks its SHA-256 and Chrome's libraries. Any failure leaves the box
/// usable without the add-on, and the agent reads one fixed line.
async fn pack_layer(app: &App, w: &Work) -> sqlx::Result<()> {
    use crate::components::browser;
    let Some(project) = w.project else {
        return Ok(());
    };
    let packs = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT e.packs FROM project_environments e JOIN box_leases l
           ON l.machine_id=e.machine_id AND e.project_id=$2 WHERE l.id=$1",
    )
    .bind(w.lease)
    .bind(project)
    .fetch_optional(&app.db)
    .await?
    .unwrap_or_default();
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

/// Snapshot mode: always revert and power off. Nothing to compare.
async fn release_snapshot(app: &App, machine: Uuid, w: &Work) -> anyhow::Result<Released> {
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
                "UPDATE test_boxes SET cleanup=jsonb_build_object('result','reset','at',extract(epoch FROM now())::bigint)
                 WHERE machine_id=$1",
            )
            .bind(machine)
            .execute(&app.db)
            .await?;
            finish(app, machine, w, "reset").await?;
            Ok(Released::Reset)
        }
        Some(stop) => {
            snapshot::blocked(app, machine, &stop).await?;
            finish(app, machine, w, stop.reason()).await?;
            Ok(Released::Blocked)
        }
    }
}

/// End the lease behind a hypervisor change that never reported back.
async fn interrupt(app: &App, claim: &Claim, op: &str) -> sqlx::Result<()> {
    let machine = claim.0;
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

async fn refuse(app: &App, machine: Uuid, w: &Work, message: &'static str) -> sqlx::Result<()> {
    event(
        app,
        machine,
        "refused",
        Some(w.lease),
        w.run,
        json!({"message":message}),
    )
    .await;
    sqlx::query("DELETE FROM box_leases WHERE id=$1")
        .bind(w.lease)
        .execute(&app.db)
        .await?;
    app.changed();
    Ok(())
}

/// Mark the box for a clean-up, by DevOps (src/environments/duty.rs) and by
/// the owner where it cannot. A box DevOps is already on keeps that. It leaves the queue: waiters are told on
/// their next poll. Residue lines are bounded; values are never included.
async fn look(
    app: &App,
    machine: Uuid,
    reason: &str,
    residue: &[String],
    credentials: &[String],
    note: Option<&str>,
    ending: Option<&str>,
) -> sqlx::Result<()> {
    let shown: Vec<_> = residue.iter().take(100).collect();
    let look = json!({"reason":reason,"residue":shown,"more":residue.len().saturating_sub(100),
        "credentials":credentials.iter().take(20).collect::<Vec<_>>(),"note":note,"ending":ending});
    let result = if reason == "changes" { "left" } else { reason };
    sqlx::query(
        "UPDATE test_boxes SET state='needs_look',look=$2||jsonb_build_object('at',extract(epoch FROM now())::bigint)
                ||CASE WHEN state='needs_look' AND look ? 'devops' THEN jsonb_build_object('devops',look->'devops') ELSE '{}' END,
            cleanup=jsonb_build_object('result',$3::text,'at',extract(epoch FROM now())::bigint),revision=revision+1
         WHERE machine_id=$1",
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
    /// Snapshot mode: the reset stopped; the owner decides.
    Blocked,
    /// The changes the holding agent gets back, once.
    Returned(Vec<String>),
    NeedsLook,
}

/// Release a lease already marked `releasing`: remove what the host put on
/// the box, fingerprint again, compare and settle. A box that cannot be
/// checked is never assumed clean and the check is not retried.
pub async fn release(app: &App, claim: &Claim, voluntary: bool) -> anyhow::Result<Released> {
    let machine = claim.0;
    let Some(w) = work(app, machine, "releasing").await? else {
        return Ok(Released::Clean);
    };
    if w.snapshots {
        return release_snapshot(app, machine, &w).await;
    }
    if let Some(project) = w.project {
        let _ = transport::tidy(&w.target, project).await;
    }
    let ending = w.ending.as_deref();
    let Ok(after) = transport::fingerprint(&w.target).await else {
        look(
            app,
            machine,
            "unreachable",
            &[],
            &[],
            w.note.as_deref(),
            ending,
        )
        .await?;
        finish(app, machine, &w, "needs_look").await?;
        return Ok(Released::NeedsLook);
    };
    let before: Option<Fingerprint> = w
        .before
        .clone()
        .and_then(|b| serde_json::from_value(b).ok());
    // Box observations, never values; still scrubbed like any box output.
    let scrub = |lines: Vec<String>| -> Vec<String> {
        lines
            .into_iter()
            .map(crate::vault::scrub::scrub_owned)
            .collect()
    };
    let residue = scrub(
        before
            .as_ref()
            .map(|b| transport::diff(b, &after))
            .unwrap_or_default(),
    );
    let credentials = scrub(transport::credentials(&after));
    match rules::settle(
        !residue.is_empty(),
        !credentials.is_empty(),
        voluntary,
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
            let mut lines = residue;
            lines.extend(credentials.iter().map(|c| format!("saved credential: {c}")));
            lines.truncate(100);
            sqlx::query(
                "UPDATE box_leases SET phase='cleanup',residue=$2,ending=NULL,
                    until=greatest(until,now()+make_interval(mins=>$3)) WHERE id=$1",
            )
            .bind(w.lease)
            .bind(json!(lines))
            .bind(rules::CLEANUP_MINUTES as i32)
            .execute(&app.db)
            .await?;
            event(
                app,
                machine,
                "returned",
                Some(w.lease),
                w.run,
                json!({"items":lines.len()}),
            )
            .await;
            app.changed();
            Ok(Released::Returned(lines))
        }
        Settle::NeedsLook => {
            let reason = if credentials.is_empty() {
                "changes"
            } else {
                "credentials"
            };
            look(
                app,
                machine,
                reason,
                &residue,
                &credentials,
                w.note.as_deref(),
                ending,
            )
            .await?;
            finish(app, machine, &w, "needs_look").await?;
            Ok(Released::NeedsLook)
        }
    }
}

pub(super) async fn finish(app: &App, machine: Uuid, w: &Work, result: &str) -> sqlx::Result<()> {
    event(
        app,
        machine,
        "released",
        Some(w.lease),
        w.run,
        json!({"result":result,"ending":w.ending,"uncertain":w.uncertain}),
    )
    .await;
    sqlx::query("DELETE FROM box_leases WHERE id=$1")
        .bind(w.lease)
        .execute(&app.db)
        .await?;
    app.changed();
    Ok(())
}

/// Called while a run's agent turn is alive. Leases and queue places of a
/// run that stops calling lapse within a minute.
pub async fn heartbeat(app: &App, run: Uuid) {
    let seconds = rules::HEARTBEAT_SECONDS as f64;
    let result = sqlx::query(
        "WITH lease AS (UPDATE box_leases SET heartbeat_until=now()+make_interval(secs=>$2)
            WHERE run_id=$1 AND phase IN ('preparing','held','cleanup'))
         UPDATE box_queue SET seen_until=now()+make_interval(secs=>$2) WHERE run_id=$1",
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
        assert_eq!(wait.recv_timeout(Duration::from_secs(5)), Ok(true));
    }
}
