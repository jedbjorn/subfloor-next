//! The owner's actions on test boxes, shared by the owner's routes and by
//! server DevOps. Callers establish that the owner asked; these apply the box
//! rules. Every name that reaches a hypervisor was picked from its live list
//! or recorded at adoption, and every address and account comes from the
//! owner's records.
use super::{exclusion, inventory, lease, snapshot};
use crate::{
    Api, App, bad, conflict,
    runner::boxes::{
        self as transport, Target,
        hypervisor::{Hypervisor, Outcome, Power as State, Provider},
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

// Only the initial revision check may be repeated by operations. In
// particular, losing the final write after cleanup is NOT a refusal.
pub(crate) const REFUSED: &str = "The test box revision changed before the operation started.";
pub(crate) const STALE: &str = "The test box changed. Refresh the server inventory.";
pub(crate) const BUSY: &str = "The host is already checking this box.";
pub(crate) const ROLLING: &str =
    "A rolling box has no VM the server runs. Check it, accept it or release it instead.";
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

/// Hold the physical guest, including its dev aliases, through the whole
/// operation. The host checks lease and cleanup state under this claim.
pub(super) async fn reserve(app: &App, id: Uuid) -> Api<lease::Claim> {
    reserve_guest(app, id, false).await
}

/// A fault may arise after an integration check started, including between
/// its named checks. It can wait for host repair without holding the guest.
/// Only the repair worker may take this route. It rechecks the finding
/// under the claim, and the same gate, runner guard and lease still apply.
pub(super) async fn reserve_repair(app: &App, id: Uuid) -> Api<lease::Claim> {
    reserve_guest(app, id, true).await
}

async fn reserve_guest(app: &App, id: Uuid, repair: bool) -> Api<lease::Claim> {
    let _gate = exclusion::gate().await;
    if lease::busy(id) {
        return Err(conflict(BUSY));
    }
    if exclusion::checking(id) {
        return Err(conflict(snapshot::CHECKING));
    }
    // Serialize the decision with setup and acceptance on *every* alias.
    // Take the claim only after the predicates pass. Dropping a refused
    // claim would wake the driver in a tight loop on a busy machine.
    let mut tx = app.db.begin().await?;
    let conflicts = sqlx::query_scalar::<_, bool>(
        "SELECT paused OR setup_until>clock_timestamp() OR
             (NOT $2 AND EXISTS(SELECT FROM acceptance_checks c
                                 WHERE c.machine_id=m.machine_id AND c.status='running'))
         FROM machine_maintenance m WHERE machine_id=$1 OR machine_id IN
           (SELECT machine_id FROM box_aliases WHERE box_id=$1)
         ORDER BY machine_id FOR UPDATE",
    )
    .bind(id)
    .bind(repair)
    .fetch_all(&mut *tx)
    .await?;
    if conflicts.is_empty() || conflicts.contains(&true) {
        return Err(conflict(BUSY));
    }
    let (leased, busy) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT EXISTS(SELECT FROM box_leases WHERE machine_id=$1),
                EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND operation IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if leased {
        return Err(conflict(LEASED));
    }
    if busy {
        return Err(conflict(BUSY));
    }
    let claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    tx.commit().await?;
    Ok(claim)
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
    if !transport::valid_account(&reg.account) {
        return Err(bad("Use a Linux account name such as sf-test."));
    }
    inventory::refresh(app).await?;
    let status = transport::status()
        .await
        .map_err(|_| bad("Check Tailscale on the server."))?;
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
    app.changed();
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

async fn target(app: &App, id: Uuid) -> Api<Target> {
    sqlx::query_as(
        "SELECT b.peer_id,b.account,m.address FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.live"
    ).bind(id).fetch_optional(&app.db).await?.ok_or_else(|| conflict(STALE))
}

async fn cleaned(app: &App, id: Uuid, target: &Target) -> Api<transport::Fingerprint> {
    if lease::tidy(app, id, target, None, None).await?.is_some() {
        return Err(conflict(
            "The host could not remove private files from the box.",
        ));
    }
    let fingerprint = transport::fingerprint(target)
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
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

/// Accept a rolling box that needs a look as it is now, after a census
/// proves it answers and holds no saved credentials.
pub(crate) async fn accept(app: &App, id: Uuid, revision: i64) -> Api<()> {
    accept_review(app, id, revision, false).await
}

/// Only the direct owner route can accept system drift or confirm reviewed
/// temporary removals. DevOps still needs proof of a system update.
pub(super) async fn accept_review(app: &App, id: Uuid, revision: i64, owner: bool) -> Api<()> {
    let _claim = reserve(app, id).await?;
    type Row = (
        String,
        Value,
        Option<sqlx::types::Json<transport::Fingerprint>>,
        Vec<String>,
    );
    let (reset, look, before, tools) = sqlx::query_as::<_, Row>(
        "SELECT b.reset,b.look,b.reference,
              ARRAY(SELECT jsonb_array_elements_text(b.look->'residue') WHERE b.look->>'reason'='capability')
         FROM test_boxes b
         WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(if owner { STALE } else { REFUSED }))?;
    if reset == "snapshots" {
        return Err(conflict("Use Reset now for a snapshot box."));
    }
    let target = target(app, id).await?;
    let fingerprint = cleaned(app, id, &target).await?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict(snapshot::CREDENTIALS));
    }
    prove_tools(&target, &tools).await?;
    let mut receipt = json!({});
    if !look["ending"].is_null() {
        let refuse = || conflict("Remove private workspace changes before accepting the box.");
        let baseline = before.ok_or_else(refuse)?;
        if owner && look["temporary_removals"] == true {
            let seen: Vec<String> =
                serde_json::from_value(look["residue"].clone()).map_err(|_| refuse())?;
            if look["reason"] != "changes"
                || look["more"] != 0
                || look["credentials"] != json!([])
                || !transport::temporary_removals(&baseline, &fingerprint, &seen)
            {
                return Err(refuse());
            }
            // The owner inventory alone exposes cleanup details. Use the
            // validated server observations, never a list from the client.
            receipt = json!({"temporary_removals":seen,"reviewed_revision":revision});
        } else if !transport::workspace_unchanged(&baseline, &fingerprint, owner)
            && (owner
                || transport::Update::prove(&target, &baseline, &fingerprint)
                    .await
                    .is_none())
        {
            return Err(refuse());
        }
    }
    let saved = sqlx::query(
        "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
            cleanup=jsonb_build_object('result','accepted','at',extract(epoch FROM now())::bigint)||$6::jsonb
         WHERE machine_id=$1 AND revision=$2 AND state='needs_look' AND look=$5
            AND live AND operation IS NULL AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
    )
    .bind(id)
    .bind(revision)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
    .bind(look)
    .bind(&receipt)
    .execute(&app.db)
    .await?;
    if saved.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    lease::event(app, id, "accepted", None, None, receipt).await;
    app.changed();
    lease::poke();
    Ok(())
}

/// Whether the host itself works on this machine now.
pub(crate) fn working(id: Uuid) -> bool {
    lease::busy(id) || exclusion::checking(id)
}

/// A rolling box that needs a look, with no lease, and how it was before.
async fn left(app: &App, id: Uuid, revision: i64) -> Api<(Target, Option<Value>)> {
    let (reset, credentials, reference, leased, current) =
        sqlx::query_as::<_, (String, bool, Option<Value>, bool, bool)>(
            "SELECT b.reset,jsonb_array_length(coalesce(b.look->'credentials','[]'))>0,b.reference,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id), b.revision=$2
             FROM test_boxes b
             WHERE b.machine_id=$1 AND b.state='needs_look'",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict(STALE))?;
    if !current {
        return Err(conflict(REFUSED));
    }
    if reset == "snapshots" {
        return Err(conflict("Reset a snapshot box to its Fresh image instead."));
    }
    if leased {
        return Err(conflict(LEASED));
    }
    // Agents never handle credentials, not even to remove them.
    if credentials {
        return Err(conflict(
            "Someone's sign-in is saved on this box. The owner removes it on the box, then DevOps can go on.",
        ));
    }
    Ok((target(app, id).await?, reference))
}

pub(crate) struct Command {
    /// How it ended, in a few words.
    pub how: String,
    pub stdout: String,
    pub stderr: String,
}

/// Run one of DevOps's clean-up commands on a rolling box that needs a look.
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
    // Ours before it is read: nobody accepts it or hands it out meanwhile.
    let _claim = reserve(app, id).await?;
    let (target, _) = left(app, id, revision).await?;
    let kept = crate::vault::scrub::scrub(command);
    let record = broker::record(app, run, id, name, &kept).await?;
    // Dropped with the turn: what it started ends, its effect is unknown.
    let mut open = Open(Some((app.clone(), record)));
    let ran = transport::run(&target, command, 64 * 1024, COMMAND).await;
    open.0 = None;
    let (state, code, how) = match &ran {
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
    let (stdout, stderr) = ran.map(|r| (r.stdout, r.stderr)).unwrap_or_default();
    Ok(Command {
        how,
        stdout,
        stderr,
    })
}

/// The longest one clean-up command runs.
const COMMAND: std::time::Duration = std::time::Duration::from_secs(3600);

struct Open(Option<(App, i64)>);
impl Drop for Open {
    fn drop(&mut self) {
        if let Some((app, record)) = self.0.take() {
            tokio::spawn(async move {
                crate::environments::broker::finish(&app, record, "lost", None).await;
            });
        }
    }
}

/// Compare a rolling box that needs a look with how it was before its last
/// run. With nothing left it is idle again; otherwise say what is.
pub(crate) async fn recheck(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    recheck_guest(app, &reserve(app, id).await?, revision, false, false).await
}

pub(crate) async fn recheck_for_admin(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    check_guest(app, &reserve(app, id).await?, revision, true, true, REFUSED).await
}

pub(crate) async fn recheck_for_ops(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    check_guest(
        app,
        &reserve(app, id).await?,
        revision,
        false,
        true,
        REFUSED,
    )
    .await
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
    let (reset, reference, initial, tools, uncertain, repair) =
        sqlx::query_as::<_, (String, Option<Value>, bool, Vec<String>, bool, Option<Vec<String>>)>(
        "SELECT b.reset,b.reference,
              b.reference IS NULL AND b.look->>'reason' IN ('access','setup','capability')
                AND NOT EXISTS(SELECT FROM box_events WHERE machine_id=b.machine_id AND kind='taken'),
              ARRAY(SELECT jsonb_array_elements_text(b.look->'residue') WHERE b.look->>'reason'='capability'),
              coalesce(b.look->>'note'=$3, false) OR coalesce((
                 SELECT kind='released' AND detail->>'result'='needs_look' AND detail->>'uncertain'='true'
                 FROM box_events WHERE machine_id=b.machine_id
                   AND kind IN ('released','accepted','cleaned','registered') ORDER BY id DESC LIMIT 1
              ), false) OR EXISTS(SELECT FROM machine_commands c
                 WHERE c.machine_id=b.machine_id AND c.state IN ('running','lost','stopped')
                   AND (c.state='running' OR b.look->>'at' IS NULL
                        OR c.started_at>=to_timestamp((b.look->>'at')::bigint - 1))),
              (SELECT coalesce(action, ARRAY[]::text[]) FROM box_repairs r WHERE r.machine_id=b.machine_id AND r.revision=b.revision
                   AND r.verified_at IS NULL AND r.outcome IN ('started','uncertain','timed_out'))
             FROM test_boxes b
             WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'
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
    if before.is_none() && (require_reference || !initial) {
        return Err(conflict(
            "The host has no earlier picture of this box to compare with. Accept it as it is once it is clean.",
        ));
    };
    let guest = target(app, id).await?;
    let uncertain = uncertain || repair.is_some();
    let mut process_check = false;
    if uncertain {
        if require_quiescence
            && repair
                .as_ref()
                .is_some_and(|actions| actions.iter().any(|a| a == "reboot"))
        {
            return Ok(vec![lease::UNKNOWN.to_owned()]);
        }
        process_check = before.as_ref().is_some_and(transport::quiescence_supported);
        if !process_check {
            let current = transport::fingerprint(&guest)
                .await
                .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
            process_check = transport::quiescence_supported(&current);
        }
        if (process_check && !transport::quiescent(&guest).await)
            || (!process_check && require_quiescence)
        {
            return Ok(vec![lease::UNKNOWN.to_owned()]);
        }
    }
    let after = cleaned(app, id, &guest).await?;
    prove_tools(&guest, &tools).await?;
    let scrub = |lines: Vec<String>| -> Vec<String> {
        lines
            .into_iter()
            .map(crate::vault::scrub::scrub_owned)
            .collect()
    };
    let residue = match before.as_ref() {
        Some(b)
            if !tools.is_empty() && transport::Update::prove(&guest, b, &after).await.is_some() =>
        {
            vec![]
        }
        Some(b) if uncertain && !process_check => scrub(transport::diff(b, &after)),
        Some(b) => scrub(transport::rolling_diff(b, &after)),
        None => vec![],
    };
    let credentials = scrub(transport::credentials(&after));
    let clean = residue.is_empty() && credentials.is_empty();
    let updated = if clean {
        let saved = sqlx::query(
            "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
                cleanup=jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint)
             WHERE machine_id=$1 AND revision=$2 AND state='needs_look' AND live AND operation IS NULL
               AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
        )
        .bind(id)
        .bind(revision)
        .bind(json!(after))
        .bind(json!(after.get("os")))
        .execute(&app.db)
        .await?;
        if saved.rows_affected() == 1 {
            lease::event(app, id, "cleaned", None, None, json!({})).await;
        }
        saved
    } else {
        // What is there now replaces what the last look found.
        let reason = if credentials.is_empty() {
            "changes"
        } else {
            "credentials"
        };
        // Each eligible review gets its own revision. A stale browser must
        // never approve a different list after a second check.
        let removed = !uncertain
            && before
                .as_ref()
                .is_some_and(|b| transport::temporary_removals(b, &after, &residue));
        let detail = lease::findings(reason, &residue, &credentials);
        let saved = sqlx::query(
            "UPDATE test_boxes SET revision=revision+($4 AND look->>'ending' IS NOT NULL)::int,
                look=(look-'temporary_removals') || $3::jsonb
                    ||CASE WHEN $4 AND look->>'ending' IS NOT NULL THEN jsonb_build_object('temporary_removals',true) ELSE '{}'::jsonb END
             WHERE machine_id=$1 AND revision=$2 AND state='needs_look' AND live AND operation IS NULL
               AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
        )
        .bind(id)
        .bind(revision)
        .bind(&detail)
        .bind(removed)
        .execute(&app.db)
        .await?;
        if saved.rows_affected() == 1 {
            lease::event(app, id, "rechecked", None, None, detail).await;
        }
        saved
    };
    if updated.rows_affected() != 1 {
        return Err(conflict(STALE));
    }
    app.changed();
    lease::poke();
    Ok(credentials
        .into_iter()
        .map(|c| format!("Saved sign-in, for the owner to remove: {c}"))
        .chain(residue)
        .take(120)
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
        .map_err(|_| conflict("Check Tailscale on the server."))?;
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
            app.changed();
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
        Err(stop) => {
            snapshot::blocked(app, id, &stop).await?;
            Err(conflict("The VM did not confirm it started. Check the VM."))
        }
    }
}

/// A read-only look: the tailnet tags, and when the box is up and free a
/// census that proves it answers as its account. Nothing is recorded.
pub(crate) async fn census(app: &App, id: Uuid) -> Api<String> {
    let (reset, power, leased) = sqlx::query_as::<_, (String, Option<String>, bool)>(
        "SELECT b.reset,b.power,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
             FROM test_boxes b WHERE b.machine_id=$1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    let online = qualifies(app, id).await?;
    if !online {
        return Ok(if reset == "snapshots" && power.as_deref() == Some("off") {
            "Tagged tag:sf-test. The VM is off; start it to check the box itself.".into()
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
