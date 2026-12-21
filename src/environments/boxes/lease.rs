//! The host's side of every lease: promote the queue, prepare a box for its
//! holder, end leases whose run, heartbeat or time is gone, and release with
//! the cleanup check. One driver per server; restart resumes host work.
use super::rules::{self, Ending, Phase, Settle};
use crate::{
    App,
    runner::boxes::{self as transport, Fingerprint, Target},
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
pub const NEEDS_LOOK: &str = "This test box needs a look. Ask the owner.";

static WAKE: Notify = Notify::const_new();
static BUSY: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

/// Ask the driver to look at leases and queues now.
pub fn poke() {
    WAKE.notify_one();
}

/// Exclusive host work on one box in this process. Released on drop.
pub struct Claim(Uuid);
impl Claim {
    pub fn take(machine: Uuid) -> Option<Self> {
        BUSY.lock()
            .expect("box claims")
            .insert(machine)
            .then_some(Self(machine))
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        BUSY.lock().expect("box claims").remove(&self.0);
        poke();
    }
}
fn busy(machine: Uuid) -> bool {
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
        tokio::select! {
            _ = WAKE.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = stop.changed() => {}
        }
    }
}

async fn tick(app: &App) -> sqlx::Result<()> {
    let now: f64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::float8")
        .fetch_one(&app.db)
        .await?;
    let leases = sqlx::query_as::<_, (Uuid, String, bool, f64, f64)>(
        "SELECT l.machine_id,l.phase,coalesce(r.status='running' AND NOT r.cancel_requested,false),
            extract(epoch FROM l.heartbeat_until)::float8,extract(epoch FROM l.until)::float8
         FROM box_leases l LEFT JOIN runs r ON r.id=l.run_id",
    )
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
    let dropped = sqlx::query_as::<_, (Uuid, Option<Uuid>, Uuid)>(
        "DELETE FROM box_queue q WHERE q.seen_until<clock_timestamp() OR (q.run_id IS NOT NULL
            AND NOT EXISTS(SELECT FROM runs r WHERE r.id=q.run_id AND r.status='running' AND NOT r.cancel_requested))
         RETURNING q.machine_id,q.run_id,q.request_key",
    )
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
            promote(app, head.id).await?;
        }
    }
    if !dropped.is_empty() {
        app.changed();
    }
    Ok(())
}

/// Move the head waiter into the lease. The box's primary key makes a
/// second promotion for the same box a no-op.
async fn promote(app: &App, queued: Uuid) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    let machine = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO box_leases(machine_id,holder_kind,run_id,project_id,login,role,image,why,phase,
            until,heartbeat_until,request_key)
         SELECT machine_id,holder_kind,run_id,project_id,login,role,image,why,'preparing',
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
struct Work {
    lease: Uuid,
    run: Option<Uuid>,
    project: Option<Uuid>,
    run_alive: bool,
    target: Target,
    before: Option<Value>,
    round_done: bool,
    note: Option<String>,
    ending: Option<String>,
    uncertain: bool,
}

async fn work(app: &App, machine: Uuid, phase: &str) -> sqlx::Result<Option<Work>> {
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
    );
    let row = sqlx::query_as::<_, Row>(
        "SELECT l.id,l.run_id,l.project_id,coalesce(r.status='running' AND NOT r.cancel_requested,false),
            b.account,m.address,l.before,l.residue IS NOT NULL,l.note,l.ending,l.uncertain
         FROM box_leases l JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=l.machine_id
         LEFT JOIN runs r ON r.id=l.run_id WHERE l.machine_id=$1 AND l.phase=$2",
    )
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
        )| Work {
            lease,
            run,
            project,
            run_alive,
            target: Target { address, account },
            before,
            round_done,
            note,
            ending,
            uncertain,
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
    if !w.run_alive {
        sqlx::query("DELETE FROM box_leases WHERE id=$1")
            .bind(w.lease)
            .execute(&app.db)
            .await?;
        event(app, machine, "dropped", Some(w.lease), w.run, json!({})).await;
        app.changed();
        return Ok(());
    }
    let checked = match transport::status().await {
        Ok(status) => transport::device(&status, &w.target.address),
        Err(_) => Err("Check Tailscale on the server."),
    };
    if let Err(message) = checked {
        return refuse(app, machine, &w, message).await;
    }
    let Ok(fingerprint) = transport::fingerprint(&w.target).await else {
        return refuse(app, machine, &w, NO_ANSWER).await;
    };
    let credentials = transport::credentials(&fingerprint);
    if !credentials.is_empty() {
        look(app, machine, "credentials", &[], &credentials, None, None).await?;
        return refuse(app, machine, &w, NEEDS_LOOK).await;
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

async fn refuse(app: &App, machine: Uuid, w: &Work, message: &'static str) -> anyhow::Result<()> {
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

/// Mark the box for the owner. It leaves the queue: waiters are told on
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
        "UPDATE test_boxes SET state='needs_look',look=$2||jsonb_build_object('at',extract(epoch FROM now())::bigint),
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

async fn finish(app: &App, machine: Uuid, w: &Work, result: &str) -> sqlx::Result<()> {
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
