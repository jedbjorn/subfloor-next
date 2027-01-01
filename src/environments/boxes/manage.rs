//! Machine operations shared by the owner, DevOps and project ADM.
//! Callers check the role. The host checks the physical guest under a claim.
use super::{exclusion, inventory, lease, power, rules, snapshot};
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
/// How long a recheck or an accept waits for the host's own check. Longer work, such as a
/// package update, is answered with BUSY.
const HOST_CHECK: Duration = Duration::from_secs(120);
pub(crate) const ROLLING: &str =
    "A rolling box has no VM the server runs. Check it, accept it or release it instead.";
/// Windows runs no Tailscale SSH server: none of the shared operations work.
pub(crate) const DEV_ONLY: &str = "This Windows machine is for dev checks only: check its dev runner, which uses the approved connection.";
pub(crate) const UNCONNECTED: &str =
    "This Windows machine first needs a connection the owner approved; DevOps proposes it.";
pub(crate) const LEASED: &str = "A run holds this box. Release it first.";

pub(crate) struct Registration {
    pub reset: String,
    pub account: String,
    pub vm: Option<String>,
    pub snapshot: Option<String>,
}

pub(crate) fn setup_gap(fingerprint: &transport::Fingerprint) -> Option<&'static str> {
    let has = |fact| {
        fingerprint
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
    reserve_guest(app, id, false, true)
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
    let _gate = exclusion::gate().await;
    if let Some(until) = sqlx::query_scalar::<_, String>(
        "SELECT to_char(until AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') FROM box_leases WHERE machine_id=$1"
    ).bind(id).fetch_optional(&app.db).await? {
        return Err(conflict(&format!("A run holds this box until {until} UTC. Wait or have the owner release it.")));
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

/// The guest to recheck or accept, and its revision. Who asks while the host checks the
/// box waits for that check. None: the host has found the box in order since
/// the asked revision, which is the answer.
async fn look(app: &App, id: Uuid, mut revision: i64) -> Api<Option<(lease::Claim, i64)>> {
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
        if let Some(claim) = reserve_guest(app, id, false, true).await? {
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
            OR EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND state<>'idle')",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    if busy {
        return Err(conflict(
            "Wait for active work and cleanup to finish first.",
        ));
    }
    Ok(())
}

/// Configure an automatically discovered box. Neither this route nor a
/// successful census is needed for discovery or a first loan.
pub(crate) async fn register(app: &App, id: Uuid, revision: i64, reg: Registration) -> Api<()> {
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
    }
    power::up(app, id, &target).await?;
    let fingerprint = transport::fingerprint(&target)
        .await
        .map_err(|fault| bad(lease::unreached(fault, snapshot::NO_ANSWER)))?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict(snapshot::CREDENTIALS));
    }
    // A successful login can reveal another missing prerequisite. Leave
    // that for the ordinary host repair before taking the first reference.
    let gap = first.and_then(|_| setup_gap(&fingerprint));
    let saved = sqlx::query(
        "UPDATE test_boxes b SET account=$3,os=$5,checked_at=now(),revision=revision+1,
             reference=CASE WHEN $8::text IS NULL THEN $4 END,
             state=CASE WHEN $8::text IS NULL THEN 'idle' ELSE 'needs_look' END,
             look=CASE WHEN $8::text IS NOT NULL THEN jsonb_build_object('reason','setup','note',$8::text) END
         WHERE machine_id=$1 AND reset=$2 AND live AND peer_id=$6
           AND (($7::bigint IS NULL AND state='idle') OR EXISTS(
               SELECT FROM box_first_login i WHERE i.machine_id=b.machine_id AND i.revision=$7))
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1)",
    )
    .bind(id)
    .bind(&reg.reset)
    .bind(&reg.account)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
    .bind(&target.peer_id)
    .bind(first)
    .bind(gap)
    .execute(&app.db)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(conflict("Release the box and clear its queue first."));
    }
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
    Ok(())
}

/// An old client must not delete a box's binding or history. Tag
/// withdrawal takes effect on dispatch, even before the next refresh.
pub(crate) async fn retire(_app: &App, _id: Uuid, _revision: i64) -> Api<()> {
    Err(conflict(
        "Remove tag:sf-test in Tailscale to stop sharing this machine.",
    ))
}

pub(super) async fn target(app: &App, id: Uuid) -> Api<Target> {
    sqlx::query_as(
        "SELECT b.peer_id,b.account,m.address FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.live"
    ).bind(id).fetch_optional(&app.db).await?.ok_or_else(|| conflict(STALE))
}

async fn cleaned(
    app: &App,
    id: Uuid,
    target: &Target,
    keep: Option<Uuid>,
) -> Api<transport::Fingerprint> {
    if lease::tidy(app, id, target, None, keep).await?.is_some() {
        return Err(conflict(
            "The host could not remove private files from the box.",
        ));
    }
    let fingerprint = transport::fingerprint(target)
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    check_sign_in(&transport::credentials(&fingerprint))?;
    if let Some(gap) = setup_gap(&fingerprint) {
        return Err(conflict(gap));
    }
    Ok(fingerprint)
}

async fn prove_tools(target: &Target, tools: &[String]) -> Api<()> {
    for tool in tools {
        if !super::repair::verified(target, tool).await {
            return Err(conflict(
                "Recheck the failed prerequisite on this box before accepting it.",
            ));
        }
    }
    Ok(())
}

fn check_sign_in(places: &[String]) -> Api<()> {
    places.first().map_or(Ok(()), |place| Err(sign_in(place)))
}

fn sign_in(place: &str) -> crate::ApiError {
    let place = crate::vault::scrub::scrub(place);
    conflict(&format!(
        "Saved sign-in at {place}. The server owner must remove it on the machine, then recheck."
    ))
}

fn review_lines(look: &Value) -> Vec<Value> {
    let mut lines = look["residue"].as_array().cloned().unwrap_or_default();
    if let Some(note) = look["note"].as_str()
        && (look["ending"].is_null() || note == lease::UNKNOWN)
        && !lines.iter().any(|line| line == note)
    {
        lines.push(json!(crate::vault::scrub::scrub(note)));
    }
    lines
}

async fn changed(app: &App, id: Uuid) -> Api<()> {
    let look = sqlx::query_scalar::<_, Value>(
        "SELECT look FROM test_boxes WHERE machine_id=$1 AND state='needs_look'",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(look) = look else {
        return Err(conflict(STALE));
    };
    if let Some(place) = look["credentials"][0].as_str() {
        return Err(sign_in(place));
    }
    Err(conflict(&format!(
        "{STALE} Review the current findings: {}",
        json!(review_lines(&look))
    )))
}

/// The owner route already checked the login. DevOps must supply its own
/// reason and the record its turn saw; never replay a stale acceptance.
pub(super) async fn accept_review(app: &App, id: Uuid, revision: i64, owner: bool) -> Api<()> {
    if !owner {
        return Err(crate::denied());
    }
    accept(app, id, revision).await
}

pub(super) async fn accept(app: &App, id: Uuid, revision: i64) -> Api<()> {
    take(app, id, revision, None).await.map(drop)
}

pub(crate) struct DevOps<'a> {
    pub asked: bool,
    pub reason: &'a str,
    pub review: Option<&'a Value>,
}

/// False: the host found the box in order by itself, so nothing was taken.
pub(crate) async fn take(app: &App, id: Uuid, revision: i64, ops: Option<DevOps<'_>>) -> Api<bool> {
    let reason = ops.as_ref().map(|o| o.reason);
    if reason.is_some_and(|s| s.trim().is_empty() || s.chars().any(char::is_control)) {
        return Err(bad("Give a one-line reason to take this machine as it is."));
    }
    // The revision stays the one that was reviewed: what a check found since
    // is shown before anyone accepts it.
    let Some((_claim, _)) = look(app, id, revision).await? else {
        return Ok(false);
    };
    type Row = (
        String,
        Value,
        Option<sqlx::types::Json<transport::Fingerprint>>,
        Vec<String>,
        Uuid,
        bool,
    );
    let row = sqlx::query_as::<_, Row>(
        "SELECT b.reset,b.look,b.reference,
              ARRAY(SELECT jsonb_array_elements_text(b.look->'residue') WHERE b.look->>'reason'='capability'),
              coalesce(k.lease_id,k.id),
              coalesce(b.look->>'note'=$3 OR b.look->'residue' ? $3,false)
              OR EXISTS(SELECT FROM machine_commands c WHERE c.machine_id=b.machine_id
                  AND c.state IN ('running','lost','stopped') AND c.started_at>=k.opened_at)
         FROM test_boxes b JOIN box_blocks k ON k.machine_id=b.machine_id AND k.closed_at IS NULL
         WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look' AND b.live",
    ).bind(id).bind(revision).bind(lease::UNKNOWN).fetch_optional(&app.db).await?;
    let Some((reset, look, before, tools, loan, uncertain)) = row else {
        return changed(app, id).await.map(|()| false);
    };
    if reset == "snapshots" {
        return Err(conflict("Use Reset now for a snapshot box."));
    }
    if ops.as_ref().is_some_and(|o| o.review != Some(&look)) {
        return changed(app, id).await.map(|()| false);
    }
    if let Some(place) = look["credentials"][0].as_str() {
        return Err(sign_in(place));
    }
    let guest = target(app, id).await?;
    power::up(app, id, &guest).await?;
    // What did not report back may still write to the kept checkout.
    let keep = lease::keeps(app, id).await?.filter(|_| !uncertain);
    let mut after = cleaned(app, id, &guest, keep).await?;
    prove_tools(&guest, &tools).await?;
    let mut receipt = json!({
        "who": if ops.is_some() {"DevOps"} else {"owner"},
        "asked":ops.as_ref().is_none_or(|o| o.asked),
        "reason":reason.map(crate::vault::scrub::scrub),
        "lines":review_lines(&look),
        "more":look["more"].as_u64().unwrap_or_default(), "reviewed_revision":revision,
        "moved":[], "left_in_place":[]
    });
    if uncertain {
        receipt["processes"] = json!(programs(&guest).await);
    }
    if let Some(before) = before.as_ref().filter(|_| look["reason"] == "unreachable") {
        // An unanswered return did not inventory the workspace. Now that
        // contact is back, show its findings before accepting any of them.
        let lines = transport::rolling_diff(before, &after)
            .into_iter()
            .filter(|line| rules::clearing(line, &after) != rules::Clearing::Stay)
            .collect::<Vec<_>>();
        if !lines.is_empty() {
            let findings = lease::findings("changes", &lines, &[]);
            return Err(conflict(&format!(
                "The workspace now answers. Recheck before taking it: {}",
                findings["residue"]
            )));
        }
    }
    let paths = before
        .as_ref()
        .map(|b| movable(b, &after))
        .unwrap_or_default();
    if let Some(before) = before
        && !paths.is_empty()
    {
        let (moved, reported) =
            transport::move_paths(&guest, loan, &paths, rules::ROOM_AFTER_MOVE, false).await;
        after = cleaned(app, id, &guest, keep).await?;
        let left = movable(&before, &after);
        receipt["moved"] = json!(
            moved
                .into_iter()
                .map(crate::vault::scrub::scrub_owned)
                .collect::<Vec<_>>()
        );
        receipt["left_in_place"] = json!(
            left.into_iter()
                .map(crate::vault::scrub::scrub_owned)
                .collect::<Vec<_>>()
        );
        receipt["move_reported"] = json!(reported);
    }
    let saved = sqlx::query(
        "WITH taken AS (
            UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
                cleanup=jsonb_build_object('result','accepted','at',extract(epoch FROM now())::bigint)
            WHERE machine_id=$1 AND revision=$2 AND state='needs_look' AND look=$5
                AND live AND operation IS NULL AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)
            RETURNING machine_id)
         INSERT INTO box_events(machine_id,kind,detail)
            SELECT machine_id,'accepted',$6::jsonb||jsonb_build_object('at',extract(epoch FROM now())::bigint) FROM taken",
    ).bind(id).bind(revision).bind(json!(after)).bind(json!(after.get("os"))).bind(look)
    .bind(receipt).execute(&app.db).await?;
    if saved.rows_affected() != 1 {
        return changed(app, id).await.map(|()| false);
    }
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(true)
}

fn movable(before: &transport::Fingerprint, after: &transport::Fingerprint) -> Vec<String> {
    transport::rolling_diff(before, after)
        .into_iter()
        .filter(|line| rules::clearing(line, after) == rules::Clearing::Move)
        .filter_map(|line| line.split_once(": ").map(|(_, path)| path.to_owned()))
        .collect()
}

// Never ask for arguments or the environment. The simulated guest has
// no process table of its own; do not inspect the test runner's account.
async fn programs(guest: &Target) -> Option<Vec<String>> {
    let ran = transport::exec(
        guest,
        r#"uid=$(id -u) || exit 1
           if test -n "$SF_BOX_ROOT"; then PATH="$SF_BOX_ROOT/fakebin"; fi
           ps -U "$uid" -o comm="#,
        vec![],
        16384,
        std::time::Duration::from_secs(15),
    )
    .await
    .ok()?;
    if ran.outcome != transport::Outcome::Exited(0) {
        return None;
    }
    Some(
        ran.stdout
            .lines()
            .map(|name| name.trim().rsplit('/').next().unwrap_or_default())
            .filter(|name| !name.is_empty() && *name != "ps")
            .take(20)
            .map(|name| crate::vault::scrub::scrub(name).into_owned())
            .collect(),
    )
}

/// Whether the host itself works on this machine now.
pub(crate) fn working(id: Uuid) -> bool {
    lease::busy(id) || exclusion::checking(id)
}

/// Check both the recorded finding and the guest before dispatch. A
/// sign-in may have appeared since the last return, even on an idle box.
async fn command_target(
    app: &App,
    id: Uuid,
    revision: i64,
) -> Api<(Target, Option<transport::Fingerprint>)> {
    let (reset, idle, places) = sqlx::query_as::<_, (String, bool, Vec<String>)>(
        "SELECT reset,state='idle',ARRAY(SELECT jsonb_array_elements_text(look->'credentials'))
         FROM test_boxes WHERE machine_id=$1 AND revision=$2 AND live",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(REFUSED))?;
    if reset == "snapshots" {
        return Err(conflict("Reset a snapshot box to its Fresh image instead."));
    }
    check_sign_in(&places)?;
    let guest = target(app, id).await?;
    power::up(app, id, &guest).await?;
    let before = transport::fingerprint(&guest)
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    let places = transport::credentials(&before);
    if !places.is_empty() {
        withhold(app, id, lease::findings("credentials", &[], &places)).await?;
        check_sign_in(&places)?;
    }
    Ok((guest, idle.then_some(before)))
}

// The claim dies with the server. Keep loans and checks waiting until
// the new picture is saved, or the driver sees an interrupted command.
async fn hold_command(
    app: &App,
    id: Uuid,
    record: i64,
    before: &transport::Fingerprint,
) -> Api<()> {
    let held = sqlx::query(
        "UPDATE test_boxes SET reference=coalesce(reference,$2),
            operation=jsonb_build_object('op','command','command_id',$3::bigint)
         WHERE machine_id=$1 AND state='idle' AND live AND operation IS NULL",
    )
    .bind(id)
    .bind(json!(before))
    .bind(record)
    .execute(&app.db)
    .await?;
    if held.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    Ok(())
}

async fn withhold(app: &App, id: Uuid, finding: Value) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE test_boxes SET state='needs_look',revision=revision+1,operation=NULL,
        look=(coalesce(look,'{}')-'retry_minutes'-'note')||coalesce(operation-'op','{}')||$2::jsonb
            ||jsonb_build_object('at',extract(epoch FROM now())::bigint)
        WHERE machine_id=$1 AND (operation IS NULL OR operation->>'op'='command')",
    )
    .bind(id)
    .bind(finding)
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

pub(super) async fn lost_command(app: &App, id: Uuid) -> sqlx::Result<()> {
    withhold(
        app,
        id,
        json!({"reason":"changes","note":lease::UNKNOWN,"command_lost":true}),
    )
    .await
}

async fn refresh_reference(app: &App, id: Uuid, guest: &Target, record: i64) -> Api<()> {
    let after = match transport::fingerprint(guest).await {
        Ok(after) => after,
        Err(fault) => {
            let why = lease::unreached(fault, lease::NO_ANSWER);
            withhold(app, id, json!({"reason":"unreachable","note":why})).await?;
            return Err(conflict(why));
        }
    };
    let places = transport::credentials(&after);
    if !places.is_empty() {
        withhold(app, id, lease::findings("credentials", &[], &places)).await?;
        return check_sign_in(&places);
    }
    if let Some(gap) = setup_gap(&after) {
        withhold(app, id, json!({"reason":"access","note":gap})).await?;
        return Err(conflict(gap));
    }
    let saved = sqlx::query(
        "UPDATE test_boxes SET operation=NULL,reference=$2,os=$3,checked_at=now(),revision=revision+1
        WHERE machine_id=$1 AND operation->>'command_id'=$4 AND live AND state='idle'",
    )
    .bind(id)
    .bind(json!(after))
    .bind(json!(after.get("os")))
    .bind(record.to_string())
    .execute(&app.db)
    .await?;
    if saved.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    app.changed_in(What::about(About::Machines));
    Ok(())
}

pub(crate) struct Command {
    /// How it ended, in a few words.
    pub how: String,
    pub stdout: String,
    pub stderr: String,
}

/// Run one ADM or DevOps command under the guest reservation.
/// It is recorded like every agent's command on a machine.
pub(crate) async fn command(
    app: &App,
    id: Uuid,
    revision: i64,
    run: Uuid,
    name: &str,
    command: &str,
) -> Api<Command> {
    use crate::environments::broker;
    shared_route(app, id).await?;
    // Ours before it is read: nobody accepts it or hands it out meanwhile.
    let claim = act(app, id).await?;
    let (target, before) = command_target(app, id, revision).await?;
    let kept = crate::vault::scrub::scrub(command);
    let record = broker::record(app, run, id, name, &kept).await?;
    // Dropped with the turn: what it started ends, its effect is unknown.
    let mut open = Open(Some((app.clone(), record, claim)));
    if let Some(before) = &before
        && let Err(error) = hold_command(app, id, record, before).await
    {
        broker::finish(app, record, "refused", None).await;
        open.0 = None;
        return Err(error);
    }
    let ran = transport::run(&target, command, 64 * 1024, COMMAND).await;
    let (state, code, mut how) = match &ran {
        Ok(ran) => match ran.outcome {
            transport::Outcome::Exited(0) => ("exited", Some(0), "Done.".to_owned()),
            transport::Outcome::Exited(code) => {
                ("exited", Some(code), format!("Exit code {code}."))
            }
            transport::Outcome::NotStarted(fault) => (
                "refused",
                None,
                lease::unreached(fault, lease::NO_ANSWER).to_owned(),
            ),
            transport::Outcome::TimedOut => (
                "stopped",
                None,
                "Timed out. The outcome is unknown.".to_owned(),
            ),
            transport::Outcome::Uncertain => {
                ("lost", None, "The command outcome is unknown.".to_owned())
            }
        },
        Err(_) => ("lost", None, "The command outcome is unknown.".to_owned()),
    };
    broker::finish(app, record, state, code).await;
    if matches!(state, "lost" | "stopped") {
        lost_command(app, id).await?;
        how.push_str(
            " The box is withheld. Recheck it or have DevOps or the owner take it as it is.",
        );
    } else if before.is_some()
        && let Err(e) = refresh_reference(app, id, &target, record).await
    {
        how.push_str(&format!(" Recheck the box: {}", e.1));
    }
    open.0 = None;
    let (stdout, stderr) = ran.map(|r| (r.stdout, r.stderr)).unwrap_or_default();
    Ok(Command {
        how,
        stdout,
        stderr,
    })
}

/// The longest one clean-up command runs.
const COMMAND: std::time::Duration = std::time::Duration::from_secs(3600);

struct Open(Option<(App, i64, lease::Claim)>);
impl Drop for Open {
    fn drop(&mut self) {
        if let Some((app, record, claim)) = self.0.take() {
            tokio::spawn(async move {
                crate::environments::broker::finish(&app, record, "lost", None).await;
                if let Err(e) = lost_command(&app, claim.0).await {
                    eprintln!("Could not withhold the box after an interrupted command: {e}");
                }
                drop(claim);
            });
        }
    }
}

/// Compare a rolling box that needs a look with how it was before its last
/// run. With nothing left it is idle again; otherwise say what is.
pub(crate) async fn recheck(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    let Some((claim, revision)) = look(app, id, revision).await? else {
        return Ok(vec![]);
    };
    check_asked(app, claim, revision, false, false, STALE).await
}

pub(crate) async fn recheck_for_admin(
    app: &App,
    id: Uuid,
    revision: i64,
    project: Uuid,
) -> Api<Vec<String>> {
    let Some((claim, revision)) = look(app, id, revision).await? else {
        return Ok(vec![]);
    };
    // Check attribution under the same reservation as the look. An idle
    // result closes the record; a later loan must not decide visibility.
    let (own, loan) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT coalesce(k.project_id,c.project_id) IS NOT DISTINCT FROM $2, k.lease_id IS NOT NULL
         FROM test_boxes b LEFT JOIN box_blocks k ON k.machine_id=b.machine_id AND k.closed_at IS NULL
         LEFT JOIN machine_commands c ON c.machine_id=b.machine_id AND c.id=(b.look->>'command_id')::bigint
         WHERE b.machine_id=$1",
    ).bind(id).bind(project).fetch_one(&app.db).await?;
    let lines = check_asked(app, claim, revision, true, true, REFUSED).await?;
    if lines.is_empty() || own {
        return Ok(lines);
    }
    let mut summary = if loan {
        format!(
            "Withheld for another project's loan ({} findings).",
            lines.len()
        )
    } else {
        format!("The machine is withheld ({} findings).", lines.len())
    };
    if let Some(unknown) = lines.iter().find(|line| line.starts_with(lease::UNKNOWN)) {
        summary.push(' ');
        summary.push_str(unknown);
    }
    Ok(vec![summary])
}

pub(crate) async fn recheck_for_ops(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    let Some((claim, revision)) = look(app, id, revision).await? else {
        return Ok(vec![]);
    };
    check_asked(app, claim, revision, false, true, REFUSED).await
}

/// Someone asked. The check goes on when their page or turn ends first: the
/// machine may be off at that moment.
async fn check_asked(
    app: &App,
    claim: lease::Claim,
    revision: i64,
    require_reference: bool,
    require_quiescence: bool,
    refused: &'static str,
) -> Api<Vec<String>> {
    let app = app.clone();
    tokio::spawn(async move {
        check_guest(
            &app,
            &claim,
            revision,
            require_reference,
            require_quiescence,
            refused,
        )
        .await
    })
    .await
    .map_err(|_| conflict(refused))?
}

pub(super) async fn recheck_guest(
    app: &App,
    claim: &lease::Claim,
    revision: i64,
    require_reference: bool,
    require_quiescence: bool,
) -> Api<Vec<String>> {
    check_guest(
        app,
        claim,
        revision,
        require_reference,
        require_quiescence,
        STALE,
    )
    .await
}

async fn check_guest(
    app: &App,
    claim: &lease::Claim,
    revision: i64,
    require_reference: bool,
    require_quiescence: bool,
    refused: &str,
) -> Api<Vec<String>> {
    let id = claim.0;
    let (reset, reference, look, initial, tools, uncertain, repair, loan) =
        sqlx::query_as::<_, (String, Option<Value>, Value, bool, Vec<String>, bool, Option<Vec<String>>, Uuid)>(
        "SELECT b.reset,b.reference,coalesce(b.look,'{}'),
              b.reference IS NULL AND NOT EXISTS(SELECT FROM box_events WHERE machine_id=b.machine_id AND kind='taken'),
              ARRAY(SELECT jsonb_array_elements_text(b.look->'residue') WHERE b.look->>'reason'='capability'),
              coalesce(b.look->>'note'=$3, false) OR coalesce((
                 SELECT kind='released' AND detail->>'result'='needs_look' AND detail->>'uncertain'='true'
                 FROM box_events WHERE machine_id=b.machine_id
                   AND kind IN ('released','accepted','cleaned','registered') ORDER BY id DESC LIMIT 1
              ), false) OR EXISTS(SELECT FROM machine_commands c
                 WHERE c.machine_id=b.machine_id AND c.state IN ('running','lost','stopped')
                   AND (c.state='running' OR c.started_at >= coalesce(
                       (SELECT opened_at FROM box_blocks WHERE machine_id=b.machine_id AND closed_at IS NULL),
                       b.checked_at))),
              (SELECT coalesce(action, ARRAY[]::text[]) FROM box_repairs r WHERE r.machine_id=b.machine_id AND r.revision=b.revision
                   AND r.verified_at IS NULL AND r.outcome IN ('started','uncertain','timed_out')),
              coalesce((SELECT coalesce(lease_id,id) FROM box_blocks WHERE machine_id=b.machine_id AND closed_at IS NULL),gen_random_uuid())
             FROM test_boxes b
             WHERE b.machine_id=$1 AND b.revision=$2 AND b.live
               AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
    )
    .bind(id)
    .bind(revision)
    .bind(lease::UNKNOWN)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(refused))?;
    if reset == "snapshots" {
        return Err(conflict("Reset a snapshot box to its Fresh image instead."));
    }
    let before = reference.and_then(|r| serde_json::from_value(r).ok());
    let setup = matches!(
        look["reason"].as_str(),
        Some("access" | "setup" | "capability")
    );
    if before.is_none() && require_reference {
        return Err(conflict(
            "The host has no earlier picture of this box to compare with. DevOps or the server owner can recheck it to take today’s picture.",
        ));
    };
    let guest = target(app, id).await?;
    if require_quiescence
        && repair
            .as_ref()
            .is_some_and(|actions| actions.iter().any(|a| a == "reboot"))
    {
        return Ok(vec![lease::UNKNOWN.to_owned()]);
    }
    power::up(app, id, &guest).await?;
    let uncertain = uncertain || repair.is_some();
    let (found, log) = lease::Return {
        machine: id,
        loan,
        target: &guest,
        before: before.as_ref(),
        uncertain: uncertain && !(initial && setup),
        stopped: look["ending"] == "run_ended" && look["command_lost"] != true,
        work: None,
        keep: lease::keeps(app, id).await?,
    }
    .clear(app, false)
    .await?;
    // A failed probe is not a new return. The fixed repair still needs
    // its original reason and, for a capability, its list of tools.
    if setup && found.credentials.is_empty() {
        if found.reason() == "unreachable" {
            return Err(conflict(lease::NO_ANSWER));
        }
        if let Some(gap) = setup_gap(&found.after) {
            return Err(conflict(gap));
        }
    }
    // Before the first loan there is no inventory against which to stop
    // work. Verify an interrupted setup by observation, as on first contact.
    if initial && setup && uncertain && found.credentials.is_empty() && found.residue.is_empty() {
        let supported = transport::quiescence_supported(&found.after);
        if (supported && !transport::quiescent(&guest).await) || (!supported && require_quiescence)
        {
            return Ok(vec![lease::UNKNOWN.to_owned()]);
        }
    }
    if found.credentials.is_empty() && found.reason() != "unreachable" {
        prove_tools(&guest, &tools).await?;
    }
    let reason = found.reason();
    let lease::Inspection {
        after,
        residue,
        credentials,
        ..
    } = found;
    let clean = residue.is_empty() && credentials.is_empty();
    let updated = if clean {
        let saved = sqlx::query(
            "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
                cleanup=jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint)
             WHERE machine_id=$1 AND revision=$2 AND live AND operation IS NULL
               AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
        )
        .bind(id)
        .bind(revision)
        .bind(json!(after))
        .bind(json!(after.get("os")))
        .execute(&app.db)
        .await?;
        if saved.rows_affected() == 1 {
            lease::event(app, id, "cleaned", None, None, log.detail()).await;
        }
        saved
    } else {
        // What is there now replaces what the last look found.
        let detail = lease::findings(reason, &residue, &credentials);
        let saved = sqlx::query(
            "UPDATE test_boxes SET state='needs_look',
                revision=revision+CASE WHEN (look || $3::jsonb)=look THEN 0 ELSE 1 END,
                look=(coalesce(look,'{}')-'temporary_removals'
                -CASE WHEN $4 THEN 'retry_minutes' ELSE '' END) || $3::jsonb
             WHERE machine_id=$1 AND revision=$2 AND live AND operation IS NULL
               AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
        )
        .bind(id)
        .bind(revision)
        .bind(&detail)
        .bind(!credentials.is_empty())
        .execute(&app.db)
        .await?;
        if saved.rows_affected() == 1 {
            let mut receipt = log.detail();
            receipt
                .as_object_mut()
                .unwrap()
                .extend(detail.as_object().unwrap().clone());
            lease::event(app, id, "rechecked", None, None, receipt).await;
        }
        saved
    };
    if updated.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(credentials
        .into_iter()
        .map(|c| format!("Saved sign-in, for the owner to remove: {c}"))
        .chain(residue.into_iter().map(|line| {
            if line == lease::UNKNOWN {
                format!("{line} DevOps or the server owner can take this box as it is.")
            } else {
                line
            }
        }))
        .collect())
}

/// End the current lease now, with the full cleanup check.
pub(crate) async fn release(app: &App, id: Uuid) -> Api<()> {
    if !lease::end(app, id, super::rules::Ending::Owner).await? {
        return Err(conflict("Nothing to release on this box right now."));
    }
    Ok(())
}

/// A snapshot box with no lease, in one of the given states, and its VM.
async fn unheld(app: &App, id: Uuid, revision: i64, states: &[&str]) -> Api<()> {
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
    if row.0 != "snapshots" {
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
    unheld(app, id, revision, states).await?;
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
    unheld(app, id, revision, &["idle"]).await?;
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
    unheld(app, id, revision, &["idle", "needs_look"])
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
        if let Err(stop) = snapshot::power_off(app, &vm, None).await? {
            snapshot::blocked(app, id, &stop).await?;
            return Err(conflict("The VM did not confirm it stopped. Check the VM."));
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
        Err(snapshot::Stop::Unreached(fault)) => Err(conflict(lease::unreached(
            fault,
            "The VM started but the box did not answer in time. Check its Tailscale SSH rule.",
        ))),
        Err(stop @ snapshot::Stop::Memory) => Err(conflict(stop.message())),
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
    let fingerprint = transport::fingerprint(&target(app, id).await?)
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    if let Some(gap) = setup_gap(&fingerprint) {
        return Err(conflict(gap));
    }
    let os = fingerprint
        .get("os")
        .map(|s| s.iter().cloned().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "an unknown OS".into());
    let saved = transport::credentials(&fingerprint).len();
    let credentials = match saved {
        0 => "no saved credentials".to_owned(),
        1 => "1 place with saved credentials (not read)".to_owned(),
        n => format!("{n} places with saved credentials (not read)"),
    };
    Ok(format!(
        "Tagged tag:sf-test, online, answers as its account. Runs {}; {credentials}.",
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
        let mut fp = transport::Fingerprint::new();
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
