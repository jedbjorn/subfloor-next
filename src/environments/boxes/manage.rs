//! Machine operations shared by the owner, DevOps and project ADM.
//! Callers check the role. The host checks the physical guest under a claim.
use super::{exclusion, inventory, lease, power, snapshot};
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict,
    runner::boxes::{
        self as transport, Target,
        hypervisor::{Hypervisor, Outcome, Power as State, Provider},
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

// Only the initial revision check may be repeated by operations. In
// particular, losing the final write after cleanup is NOT a refusal.
pub(crate) const REFUSED: &str = "The test box revision changed before the operation started.";
pub(crate) const STALE: &str = "The test box changed. Refresh the server inventory.";
pub(crate) const BUSY: &str =
    "The host is already checking this box. It will be free when that finishes.";
/// How long a recheck waits for the host's own check. Longer work, such as a
/// package update, is answered with BUSY.
const HOST_CHECK: Duration = Duration::from_secs(120);
pub(crate) const ROLLING: &str =
    "A rolling box has no VM the server runs. Check or return it.";
/// Windows runs no Tailscale SSH server: none of the shared operations work.
pub(crate) const DEV_ONLY: &str =
    "Use the approved Windows connection with run_on_machine or windows_desktop.";
pub(crate) const UNCONNECTED: &str =
    "This Windows box first needs a connection the server owner approved. DevOps proposes it.";
pub(crate) const LEASED: &str = "A run has this box checked out. Return it first.";

pub(crate) struct Registration {
    pub reset: String,
    pub account: String,
    pub vm: Option<String>,
    pub snapshot: Option<String>,
}

pub(crate) fn setup_gap(facts: &transport::Facts) -> Option<&'static str> {
    let has = |fact| {
        facts
            .get("access")
            .is_some_and(|set| set.contains(fact))
    };
    if !has("admin") {
        return Some(snapshot::SUDO);
    }
    if !has("startup") {
        return Some("Check that Tailscale starts automatically at boot for unattended access.");
    }
    if !has("headless") && !has("desktop") {
        return Some("Set up automatic desktop login for the box account and check its session.");
    }
    if !has("tools") {
        return Some("The box needs working Git, tar and a writable home directory.");
    }
    None
}

/// Before anything goes over the shared Tailscale SSH route or changes.
pub(super) async fn shared_route(app: &App, id: Uuid) -> Api<()> {
    let windows = sqlx::query_as::<_, crate::runner::dev::Machine>(
        "SELECT d.* FROM dev_machines d JOIN test_boxes b ON b.machine_id=$1 AND b.platform='windows'
         WHERE d.id=$1 OR d.id IN (SELECT machine_id FROM box_aliases WHERE box_id=$1)",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    if windows.is_empty() {
        return Ok(());
    }
    let connected = windows.iter().any(|m| m.connected(&app.cfg.state));
    Err(conflict(if connected { DEV_ONLY } else { UNCONNECTED }))
}

/// Hold the physical guest, including its dev aliases, through the whole
/// operation. The host checks lease and cleanup state under this claim.
pub(super) async fn reserve(app: &App, id: Uuid) -> Api<lease::Claim> {
    reserve_guest(app, id, false, false)
        .await?
        .ok_or_else(|| conflict(BUSY))
}

/// A fault may arise after an integration check started, including between
/// its named checks. It can wait for host repair without holding the guest.
/// Only the repair worker may take this route. It rechecks the finding
/// under the claim, and the same gate, runner guard and lease still apply.
pub(super) async fn reserve_repair(app: &App, id: Uuid) -> Api<lease::Claim> {
    reserve_guest(app, id, true, false)
        .await?
        .ok_or_else(|| conflict(BUSY))
}

// Pause closes admission, not a person's or role's repair work.
pub(super) async fn act(app: &App, id: Uuid) -> Api<lease::Claim> {
    act_for(app, id, None).await
}

pub(super) async fn act_for(app: &App, id: Uuid, run: Option<Uuid>) -> Api<lease::Claim> {
    reserve_guest_for(app, id, false, true, run)
        .await?
        .ok_or_else(|| conflict(BUSY))
}

/// None: the host is at work on the box and lets it go by itself.
async fn reserve_guest(
    app: &App,
    id: Uuid,
    repair: bool,
    manual: bool,
) -> Api<Option<lease::Claim>> {
    reserve_guest_for(app, id, repair, manual, None).await
}

async fn reserve_guest_for(
    app: &App, id: Uuid, repair: bool, manual: bool, run: Option<Uuid>,
) -> Api<Option<lease::Claim>> {
    let _gate = exclusion::gate().await;
    if let Some(until) = sqlx::query_scalar::<_, String>(
        "SELECT to_char(taken_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') FROM box_leases WHERE machine_id=$1
         AND NOT coalesce(run_id=$2 AND phase='held' AND heartbeat_until>now(),false)"
    ).bind(id).bind(run).fetch_optional(&app.db).await? {
        return Err(conflict(&format!("A run has held this box since {until} UTC.")));
    }
    if lease::busy(id) {
        return Ok(None);
    }
    if exclusion::checking(id) {
        return Err(conflict(snapshot::CHECKING));
    }
    // Serialize the decision with setup and acceptance on *every* alias.
    // Take the claim only after the predicates pass. Dropping a refused
    // claim would wake the driver in a tight loop on a busy machine.
    let mut tx = app.db.begin().await?;
    let conflicts = sqlx::query_scalar::<_, bool>(
        "SELECT (paused AND NOT $3) OR setup_until>clock_timestamp() OR
             (NOT $2 AND EXISTS(SELECT FROM acceptance_checks c
                                 WHERE c.machine_id=m.machine_id AND c.status='running'))
         FROM machine_maintenance m WHERE machine_id=$1 OR machine_id IN
           (SELECT machine_id FROM box_aliases WHERE box_id=$1)
         ORDER BY machine_id FOR UPDATE",
    )
    .bind(id)
    .bind(repair)
    .bind(manual)
    .fetch_all(&mut *tx)
    .await?;
    if conflicts.is_empty() || conflicts.contains(&true) {
        return Err(conflict(BUSY));
    }
    let busy = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND operation IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if busy {
        return Err(conflict(BUSY));
    }
    if manual {
        // A person or DevOps is at the machine.
        lease::forgiven(&mut tx, id).await?;
    }
    let claim = lease::Claim::take(id);
    tx.commit().await?;
    Ok(claim)
}

/// The guest to recheck and its revision. Who asks while the host checks the
/// box waits for that check. None: the host has found the box in order since
/// the asked revision, which is the answer.
async fn look(app: &App, id: Uuid, mut revision: i64, run: Option<Uuid>) -> Api<Option<(lease::Claim, i64)>> {
    shared_route(app, id).await?;
    let until = tokio::time::Instant::now() + HOST_CHECK;
    let mut waited = false;
    loop {
        let (current, idle) = sqlx::query_as::<_, (i64, bool)>(
            "SELECT revision,live AND state='idle'
                AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
             FROM test_boxes b WHERE machine_id=$1",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .unwrap_or((revision, false));
        if idle && current != revision {
            return Ok(None);
        }
        if waited {
            revision = current;
        }
        if let Some(claim) = reserve_guest_for(app, id, false, true, run).await? {
            return Ok(Some((claim, revision)));
        }
        waited = tokio::time::timeout_at(until, lease::freed(id))
            .await
            .is_ok();
        if !waited {
            return Err(conflict(BUSY));
        }
    }
}

pub(super) async fn free_to_register(app: &App, id: Uuid) -> Api<()> {
    let busy = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM machine_work WHERE machine_id=$1)
            OR EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND operation IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    if busy {
        return Err(conflict(
            "Wait for the active check, checkout or host operation to finish.",
        ));
    }
    Ok(())
}

/// Configure an automatically discovered box. Neither this route nor a
/// successful census is needed for discovery or a first loan.
pub(crate) async fn register(app: &App, id: Uuid, revision: i64, reg: Registration) -> Api<Vec<&'static str>> {
    let (kind, address) = sqlx::query_as::<_, (String, String)>(
        "SELECT kind,address FROM dev_machines WHERE id=$1 AND revision=$2",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict("The machine changed. Refresh the server inventory."))?;
    if kind != "tailscale" {
        return Err(bad("Only tagged Tailscale devices can be test boxes."));
    }
    shared_route(app, id).await?;
    if !transport::valid_account(&reg.account) {
        return Err(bad("Use a Linux account name such as sf-test."));
    }
    inventory::refresh(app).await?;
    let status = transport::status()
        .await
        .map_err(|_| bad(transport::STATUS_FAILED))?;
    let current = target(app, id).await;
    match &current {
        Ok(guest) => transport::authorize(&status, guest),
        Err(_) => transport::tagged(&status, &address),
    }
    .map_err(bad)?;
    let mut target = current?;
    let new_account = target.account != reg.account;
    target.account.clone_from(&reg.account);
    let registered =
        sqlx::query_scalar::<_, String>("SELECT reset FROM test_boxes WHERE machine_id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    // Never switch a managed guest back to rolling.
    if registered.as_deref() == Some("snapshots") {
        return Err(conflict(snapshot::REREGISTER));
    }
    match reg.reset.as_str() {
        "rolling" if reg.vm.is_none() && reg.snapshot.is_none() => {}
        "snapshots" => {
            let (Some(vm), Some(picked)) = (reg.vm.as_deref(), reg.snapshot.as_deref()) else {
                return Err(bad(snapshot::PICK_SNAPSHOT));
            };
            let (app, vm, picked) = (app.clone(), vm.to_owned(), picked.to_owned());
            return lease::whole(async move {
                let adoption = snapshot::Adoption {
                    machine: id,
                    target,
                    domain: &vm,
                    snapshot: &picked,
                };
                snapshot::adopt(&app, adoption).await
            })
            .await;
        }
        _ => return Err(bad("Choose snapshots or rolling.")),
    }
    let _claim = reserve(app, id).await?;
    // A waiting request is the reason to correct the first account.
    // This exception is rolling-only. Snapshot adoption still requires idle.
    let first =
        sqlx::query_scalar::<_, i64>("SELECT revision FROM box_first_login WHERE machine_id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    if first.is_none() {
        free_to_register(app, id).await?;
        if new_account && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM box_queue WHERE (machine_id=$1 OR last_machine=$1)
             AND finished_at IS NULL)",
        ).bind(id).fetch_one(&app.db).await? {
            return Err(conflict("Return the box and clear its queue first."));
        }
    }
    power::up(app, id, &target).await?;
    let facts = transport::probe(&target, "basic").await.map_err(|problem| bad(&problem))?;
    let mut tx = app.db.begin().await?;
    let saved = sqlx::query(
        "UPDATE test_boxes b SET account=$3,os=$5,checked_at=now(),revision=revision+1,
             reference=$4,state='idle',look=NULL
         WHERE machine_id=$1 AND reset=$2 AND live AND peer_id=$6
           AND (($7::bigint IS NULL AND reset='rolling') OR EXISTS(
               SELECT FROM box_first_login i WHERE i.machine_id=b.machine_id AND i.revision=$7))
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1)",
    )
    .bind(id)
    .bind(&reg.reset)
    .bind(&reg.account)
    .bind(json!(facts))
    .bind(json!(facts.get("os")))
    .bind(&target.peer_id)
    .bind(first)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(conflict("Return the box and clear its queue first."));
    }
    lease::forgiven(&mut tx, id).await?;
    tx.commit().await?;
    lease::event(
        app,
        id,
        "registered",
        None,
        None,
        json!({"reset":reg.reset}),
    )
    .await;
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(Vec::new())
}

/// Retire the pool entry after the person withdraws its tailnet tag.
pub(crate) async fn retire(app: &App, id: Uuid, revision: i64) -> Api<()> {
    let _gate = exclusion::gate().await;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    if exclusion::checking(id) {
        return Err(conflict(BUSY));
    }
    let mut tx = app.db.begin().await?;
    let (peer, retired) = sqlx::query_as::<_, (Option<String>, bool)>(
        "SELECT b.peer_id,b.retired_at IS NOT NULL FROM test_boxes b
         JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND m.revision=$2 AND m.forgotten_at IS NULL FOR UPDATE OF b,m",
    )
    .bind(id).bind(revision).fetch_optional(&mut *tx).await?
    .ok_or_else(|| conflict(STALE))?;
    if retired {
        return Ok(());
    }
    let peer = peer.ok_or_else(|| conflict(transport::WRONG_ID))?;
    let status = transport::status().await.map_err(|_| conflict(transport::STATUS_FAILED))?;
    let peers = status["Peer"].as_object()
        .filter(|_| status["BackendState"] == "Running"
            && status["Self"]["ID"].as_str().is_some_and(|id| !id.is_empty()))
        .ok_or_else(|| conflict(transport::STATUS_FAILED))?;
    if peers.values().any(|device| device["ID"] == peer
        && device["Tags"].as_array().is_some_and(|tags| tags.iter().any(|tag| tag == "tag:sf-test"))) {
        return Err(conflict("Remove tag:sf-test in Tailscale before retiring this box."));
    }
    let retired = sqlx::query(
        "UPDATE test_boxes b SET retired_at=now(),live=false,online=false,revision=revision+1
         WHERE machine_id=$1 AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1)",
    ).bind(id).execute(&mut *tx).await?;
    if retired.rows_affected() == 0 {
        return Err(conflict("Wait for the current box work to finish before retiring it."));
    }
    tx.commit().await?;
    lease::event(app, id, "retired", None, None, json!({})).await;
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(())
}

pub(crate) async fn forget_machine(tx: &mut crate::environments::Tx<'_>, id: Uuid) -> sqlx::Result<()> {
    let forgotten = sqlx::query(
        "UPDATE dev_machines SET forgotten_at=now(),revision=revision+1 WHERE id=$1
         AND EXISTS(SELECT FROM test_boxes b WHERE b.retired_at IS NOT NULL
           AND (b.machine_id=$1 OR EXISTS(SELECT FROM box_aliases a WHERE a.machine_id=$1 AND a.box_id=b.machine_id)))",
    ).bind(id).execute(&mut **tx).await?;
    if forgotten.rows_affected() == 0 {
        sqlx::query("DELETE FROM dev_machines WHERE id=$1").bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}

pub(super) async fn target(app: &App, id: Uuid) -> Api<Target> {
    sqlx::query_as(
        "SELECT b.peer_id,b.account,m.address FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.live"
    ).bind(id).fetch_optional(&app.db).await?.ok_or_else(|| conflict(STALE))
}

pub(crate) fn working(id: Uuid) -> bool {
    lease::busy(id) || exclusion::checking(id)
}

pub(super) async fn lost_command(app: &App, id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE test_boxes SET operation=NULL,revision=revision+1
                 WHERE machine_id=$1 AND operation->>'op'='command'",
    )
    .bind(id)
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// Refresh a rolling box under the same reservation as any other guest work.
pub(crate) async fn recheck(app: &App, id: Uuid, revision: i64, run: Option<Uuid>) -> Api<Vec<String>> {
    let Some((claim, revision)) = look(app, id, revision, run).await? else {
        return Ok(Vec::new());
    };
    check_guest(app, &claim, revision, REFUSED).await
}

async fn check_guest(
    app: &App,
    claim: &lease::Claim,
    revision: i64,
    refused: &str,
) -> Api<Vec<String>> {
    let id = claim.0;
    let finding: Option<Value> = sqlx::query_scalar(
        "SELECT look FROM test_boxes
         WHERE machine_id=$1 AND revision=$2 AND live AND reset='rolling'",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(refused))?;
    let guest = target(app, id).await?;
    power::up(app, id, &guest).await?;
    let level = if finding.as_ref().is_some_and(|look| look["reason"] == "setup") {
        "upkeep"
    } else {
        "basic"
    };
    let after = transport::probe(&guest, level).await.map_err(|problem| conflict(&problem))?;
    if let Some(finding) = finding {
        if let Some(before) = finding["before_boot"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            && !super::upkeep::boot(&guest)
                .await
                .is_some_and(|now| now != before)
        {
            return Err(conflict(
                "No new Linux boot ID was seen. Check the guest's power and Tailscale connection.",
            ));
        }
        if finding["reason"] == "setup"
            && let Some(gap) = setup_gap(&after)
        {
            return Err(conflict(gap));
        }
        if finding["reason"] == "capability" {
            for tool in finding["residue"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !super::repair::verified(&guest, tool).await {
                    return Err(conflict(&format!(
                        "Check the installation and PATH for {tool}."
                    )));
                }
            }
        }
    }
    let mut tx = app.db.begin().await?;
    let saved = sqlx::query(
        "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1
         WHERE machine_id=$1 AND revision=$2 AND live AND operation IS NULL",
    )
    .bind(id)
    .bind(revision)
    .bind(json!(after))
    .bind(json!(after.get("os")))
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    sqlx::query("UPDATE box_repairs SET verified_at=now() WHERE machine_id=$1 AND revision=$2")
        .bind(id)
        .bind(revision)
        .execute(&mut *tx)
        .await?;
    lease::forgiven(&mut tx, id).await?;
    tx.commit().await?;
    app.changed_in(What::about(About::Machines));
    Ok(Vec::new())
}

/// End the current lease now, with the full cleanup check.
pub(crate) async fn release(app: &App, id: Uuid) -> Api<()> {
    if !lease::end(app, id, super::rules::Ending::Owner).await? {
        return Err(conflict("This box has no checkout to return."));
    }
    Ok(())
}

/// A snapshot box with no lease, in one of the given states, and its VM.
async fn unheld(app: &App, id: Uuid, revision: i64, states: &[&str], managed: bool) -> Api<()> {
    let row = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT b.reset,b.state,
            EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
         FROM test_boxes b
         WHERE b.machine_id=$1 AND b.revision=$2",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    if managed && row.0 != "snapshots" {
        return Err(conflict(ROLLING));
    }
    if row.2 {
        return Err(conflict(LEASED));
    }
    if !states.contains(&row.1.as_str()) {
        return Err(conflict(STALE));
    }
    Ok(())
}

/// DevOps never touches a machine the tailnet tags as production, even one
/// adopted before the tag changed. Ok(online) when it still qualifies.
pub(crate) async fn qualifies(app: &App, id: Uuid) -> Api<bool> {
    let target = target(app, id).await?;
    let status = transport::status()
        .await
        .map_err(|_| conflict(transport::STATUS_FAILED))?;
    transport::authorize(&status, &target).map_err(conflict)
}

/// Reset a snapshot box to its Fresh image and leave the VM off. The owner
/// route offers this for a box that needs a look; DevOps may also reset an
/// idle one.
pub(crate) async fn reset(
    app: &App,
    id: Uuid,
    revision: i64,
    states: &'static [&'static str],
) -> Api<()> {
    let app = app.clone();
    lease::whole(async move { to_fresh(&app, id, revision, states).await }).await
}

async fn to_fresh(app: &App, id: Uuid, revision: i64, states: &[&str]) -> Api<()> {
    let _claim = reserve(app, id).await?;
    unheld(app, id, revision, states, true).await?;
    let (Some(vm), Some(image)) = (
        snapshot::Vm::load(app, id).await?,
        snapshot::image(app, id, "fresh").await?,
    ) else {
        return Err(conflict(snapshot::NO_IMAGE));
    };
    lease::event(app, id, "owner_reset", None, None, json!({})).await;
    match snapshot::reset(app, &vm, &image, None).await? {
        Ok(()) => {
            sqlx::query(
                "UPDATE test_boxes SET state='idle',look=NULL,revision=revision+1,
                    cleanup=jsonb_build_object('result','reset','at',extract(epoch FROM now())::bigint)
                 WHERE machine_id=$1",
            )
            .bind(id)
            .execute(&app.db)
            .await?;
            lease::forgiven(&mut *app.db.acquire().await?, id).await?;
            app.changed_in(What::about(About::Machines));
            lease::poke();
            Ok(())
        }
        Err(stop) => {
            snapshot::blocked(app, id, &stop).await?;
            Err(conflict(match stop {
                snapshot::Stop::Unknown(_) => snapshot::RESET_UNKNOWN,
                _ => snapshot::RESET_REFUSED,
            }))
        }
    }
}

/// Go back to the Fresh image before the current one. The next take starts
/// from it.
pub(crate) async fn previous(app: &App, id: Uuid, revision: i64) -> Api<()> {
    let _claim = reserve(app, id).await?;
    unheld(app, id, revision, &["idle"], true).await?;
    super::images::previous(app, id).await
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Power {
    Start,
    Stop,
    Restart,
}

/// Start, stop or restart a snapshot box's VM while no run holds it. The
/// next take resets the box to its image anyway, so nothing on it is kept.
pub(crate) async fn power(app: &App, id: Uuid, revision: i64, want: Power) -> Api<&'static str> {
    let app = app.clone();
    lease::whole(async move { switch(&app, id, revision, want).await }).await
}

async fn switch(app: &App, id: Uuid, revision: i64, want: Power) -> Api<&'static str> {
    let _claim = reserve(app, id).await?;
    unheld(app, id, revision, &["idle", "needs_look"], false)
        .await
        .map_err(|e| if e.1 == STALE { conflict(REFUSED) } else { e })?;
    let vm = snapshot::Vm::load(app, id)
        .await?
        .ok_or_else(|| conflict(snapshot::NO_VMS))?;
    let now = match vm.provider.state(&vm.domain).await {
        Outcome::Done(state) => state,
        _ => return Err(conflict(snapshot::NO_VMS)),
    };
    let running = matches!(now, State::Running | State::Paused);
    if want == Power::Start && running {
        return Ok("was already running");
    }
    if want == Power::Stop && !running {
        return Ok("was already off");
    }
    if running {
        lease::event(app, id, "owner_stop", None, None, json!({})).await;
        if vm.managed {
            if let Err(stop) = snapshot::power_off(app, &vm, None).await? {
                snapshot::blocked(app, id, &stop).await?;
                return Err(conflict("The VM did not confirm it stopped. Check the VM."));
            }
        } else {
            let shutdown = vm.provider.shutdown(&vm.domain, snapshot::SHUTDOWN_WAIT);
            if vm.change(app, shutdown).await != Outcome::Done(true) {
                return Err(conflict("The rolling VM did not confirm it stopped."));
            }
            snapshot::power(app, id, State::Off).await?;
        }
        if want == Power::Stop {
            return Ok("stopped");
        }
    }
    lease::event(app, id, "owner_start", None, None, json!({})).await;
    match snapshot::boot(app, &vm, &target(app, id).await?, None).await? {
        Ok(()) => Ok(if want == Power::Restart {
            "restarted and answers"
        } else {
            "started and answers"
        }),
        Err(stop @ (snapshot::Stop::Unreached(..) | snapshot::Stop::Memory)) => {
            Err(conflict(stop.message()))
        }
        Err(stop) => {
            snapshot::blocked(app, id, &stop).await?;
            Err(conflict("The VM did not confirm it started. Check the VM."))
        }
    }
}

/// A read-only look: the tailnet tags, and when the box is up and free a
/// census that proves it answers as its account. Nothing is recorded.
pub(crate) async fn census(app: &App, id: Uuid) -> Api<String> {
    shared_route(app, id).await?;
    let (power, leased) = sqlx::query_as::<_, (Option<String>, bool)>(
        "SELECT b.power,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
             FROM test_boxes b WHERE b.machine_id=$1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    let online = qualifies(app, id).await?;
    if !online {
        return Ok(if power.as_deref() == Some("off") {
            "Tagged tag:sf-test. The VM is off and starts when needed.".into()
        } else {
            "Tagged tag:sf-test but offline on the tailnet.".into()
        });
    }
    if leased {
        return Ok(
            "Tagged tag:sf-test and online. A run holds it, so only the tailnet was checked."
                .into(),
        );
    }
    let _claim = reserve(app, id).await?;
    let facts = transport::probe(&target(app, id).await?, "basic")
        .await
        .map_err(|problem| conflict(&problem))?;
    let os = facts
        .get("os")
        .map(|s| s.iter().cloned().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "an unknown OS".into());
    Ok(format!(
        "Tagged tag:sf-test, online, answers as its account. Runs {}.",
        crate::vault::scrub::scrub_owned(os.chars().take(80).collect())
    ))
}

/// The server's VMs and, for each, the snapshots a box could adopt.
pub(crate) async fn listing(app: &App) -> Api<Vec<Value>> {
    let provider =
        Provider::for_box(crate::environments::HERE).ok_or_else(|| conflict(snapshot::NO_VMS))?;
    let used = sqlx::query_as::<_, (String, String)>(
        "SELECT b.domain,m.name FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.domain IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    let mut out = Vec::new();
    for mut vm in snapshot::domains(&provider).await? {
        let name = vm["name"].as_str().unwrap_or_default().to_owned();
        if let Some((_, by)) = used.iter().find(|(d, _)| *d == name) {
            vm["box"] = json!(by);
        } else if let Ok(domain) = snapshot::picked_domain(&provider, &name).await {
            vm["snapshots"] = json!(
                snapshot::adoptable(&provider, &domain)
                    .await
                    .unwrap_or_default()
                    .iter()
                    .map(|s| s["name"].clone())
                    .collect::<Vec<_>>()
            );
        }
        out.push(vm);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_requires_positive_evidence_even_without_a_reported_limit() {
        let mut fp = transport::Facts::new();
        assert_eq!(setup_gap(&fp), Some(snapshot::SUDO));
        for (proof, next) in [
            ("admin", "Tailscale starts"),
            ("startup", "automatic desktop login"),
            ("desktop", "Git"),
        ] {
            fp.entry("access".into()).or_default().insert(proof.into());
            assert!(setup_gap(&fp).unwrap().contains(next));
        }
        let access = fp.get_mut("access").unwrap();
        access.insert("tools".into());
        assert_eq!(setup_gap(&fp), None);
        let access = fp.get_mut("access").unwrap();
        access.remove("desktop");
        access.insert("headless".into());
        assert_eq!(setup_gap(&fp), None);
    }
}
