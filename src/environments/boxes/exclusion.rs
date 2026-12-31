//! A box being reset is never also running a check. Dev runner checks (which
//! carry setup proofs and acceptance checks) register here for as long as
//! they talk to a machine. A test box lease is granted only when none is
//! registered, no setup lease is live and no acceptance check is queued or
//! running; a check is refused while the machine has a lease. One gate
//! orders both sides inside this server.
use super::{lease, power, snapshot::Stop};
use crate::{App, runner::boxes::Target};
use anyhow::{Context, ensure};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Instant,
};
use tokio::sync::{Mutex as Gate, MutexGuard};
use uuid::Uuid;

pub const IN_USE: &str = "This machine is in use as a test box. Try again after it is released.";

/// A native Windows runner has no POSIX handoff. Its explicit dev
/// checks still reserve the whole guest, including every alias. Neither
/// the runner nor a leftover copy can authorize an ordinary box loan.
pub(super) const WINDOWS_RUNNER: &str = "b.platform='windows' AND EXISTS(
         SELECT FROM box_aliases wa JOIN dev_machines wm ON wm.id=wa.machine_id
         WHERE wa.box_id=b.machine_id AND (wm.runner<>'' OR
             EXISTS(SELECT FROM test_file_copies wc WHERE wc.machine_id=wa.machine_id)))";

static GATE: Gate<()> = Gate::const_new(());
struct Active {
    users: usize,
    requested: Uuid,
    target: Option<Target>,
}

// Keyed by the physical guest's inventory row, even when the dev target
// is an older name for the same guest. Only private checks can overlap.
static CHECKS: LazyLock<Mutex<HashMap<Uuid, Active>>> = LazyLock::new(Mutex::default);

/// Held while a check talks to a machine. Dropping it ends the check.
pub struct Check {
    machine: Uuid,
    shared: bool,
    /// Only saved verification for a build or sprint already admitted here
    /// may finish while the owner pauses new work.
    pub(super) assigned: bool,
}
impl Drop for Check {
    fn drop(&mut self) {
        let mut checks = CHECKS.lock().expect("check registry");
        if let Some(active) = checks.get_mut(&self.machine) {
            active.users -= 1;
            if active.users == 0 {
                checks.remove(&self.machine);
            }
        }
        drop(checks);
        lease::poke();
    }
}

fn register(machine: Uuid, requested: Uuid, target: Option<Target>) -> Check {
    let shared = target.is_some();
    CHECKS
        .lock()
        .expect("check registry")
        .entry(machine)
        .or_insert(Active {
            users: 0,
            requested,
            target,
        })
        .users += 1;
    Check {
        machine,
        shared,
        assigned: false,
    }
}

#[cfg(test)]
pub(crate) fn fixture(machine: Uuid, peer: &str) -> Check {
    register(
        machine,
        machine,
        Some(Target {
            peer_id: Some(peer.into()),
            account: "sf-test".into(),
            address: "fixture".into(),
        }),
    )
}

/// Whether a check is talking to this machine now.
pub fn checking(machine: Uuid) -> bool {
    let checks = CHECKS.lock().expect("check registry");
    checks.contains_key(&machine) || checks.values().any(|a| a.requested == machine)
}

/// The identity reserved by this runner, to compare against live evidence
/// for each new guest operation. Never use as authority on its own.
pub(crate) fn peer(requested: Uuid) -> Option<String> {
    reserved(requested)?.1.peer_id
}

pub(crate) fn reserved(requested: Uuid) -> Option<(Uuid, Target)> {
    let checks = CHECKS.lock().expect("check registry");
    let (machine, active) = checks.iter().find(|(_, a)| a.requested == requested)?;
    Some((*machine, active.target.clone()?))
}

/// The gate both sides hold while they decide.
pub async fn gate() -> MutexGuard<'static, ()> {
    GATE.lock().await
}

// Only a previously admitted job on this exact target can drain during
// maintenance. Another alias's pause still protects the physical guest.
// Both eligibility and reservation use the same live assignment check.
const ASSIGNED: &str = "EXISTS(SELECT FROM runs WHERE machine_id=$1 AND id=$2
        AND status='running' AND kind IN ('build','sprint') AND NOT cancel_requested)
    AND NOT EXISTS(SELECT FROM box_aliases a JOIN box_aliases other USING(box_id)
        JOIN machine_maintenance m ON m.machine_id=other.machine_id
        WHERE a.machine_id=$1 AND other.machine_id<>$1 AND m.paused)";

/// A busy loan or a repair in progress will wake another attempt. Offline,
/// paused and unresolved machines have their own actionable results.
pub(crate) async fn waiting(
    db: &sqlx::PgPool,
    requested: Uuid,
    run: Option<Uuid>,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT FROM box_aliases a JOIN test_boxes b ON b.machine_id=a.box_id
              JOIN box_pool p ON p.machine_id=b.machine_id
              WHERE a.machine_id=$1 AND b.live AND (NOT p.paused OR ({ASSIGNED}))
              AND (b.state='idle' OR (b.state='needs_look' AND box_in_hand(b.look,p.paused))))"
    ))
    .bind(requested)
    .bind(run)
    .fetch_one(db)
    .await
}

/// Start a check on a machine unless a test box lease holds it.
pub async fn begin(db: &sqlx::PgPool, requested: Uuid) -> Result<Check, &'static str> {
    reserve(db, requested, None).await
}

pub(crate) async fn reserve(
    db: &sqlx::PgPool,
    requested: Uuid,
    run: Option<Uuid>,
) -> Result<Check, &'static str> {
    let _gate = gate().await;
    let shared = sqlx::query_as::<_, (Uuid, Option<String>, String, String, bool, bool)>(&format!(
        "SELECT b.machine_id,b.peer_id,b.account,d.address,job.assigned,
            b.live AND b.state='idle' AND b.operation IS NULL
            AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
            AND NOT EXISTS(SELECT FROM machine_maintenance m
                           WHERE (m.machine_id=b.machine_id OR m.machine_id IN
                                 (SELECT machine_id FROM box_aliases WHERE box_id=b.machine_id))
                             AND ((m.paused AND NOT job.assigned) OR (m.machine_id<>$1 AND m.setup_until>statement_timestamp())))
         FROM test_boxes b JOIN dev_machines d ON d.id=b.machine_id
         CROSS JOIN (SELECT {ASSIGNED} AS assigned) job
         WHERE b.machine_id=coalesce((SELECT box_id FROM box_aliases WHERE machine_id=$1),$1)"
    ))
    .bind(requested)
    .bind(run)
    .fetch_optional(db)
    .await
    .map_err(|_| IN_USE)?;
    // Host work on the box (an adoption, a reset) holds it without a lease.
    if lease::busy(requested) {
        return Err(IN_USE);
    }
    match shared {
        None => Ok(register(requested, requested, None)),
        Some((machine, Some(peer), account, address, assigned, true))
            if !lease::busy(machine) && !checking(machine) && !checking(requested) =>
        {
            let mut check = register(
                machine,
                requested,
                Some(Target {
                    peer_id: Some(peer),
                    account,
                    address,
                }),
            );
            check.assigned = assigned;
            Ok(check)
        }
        _ => Err(IN_USE),
    }
}

impl Check {
    pub(crate) fn shared(&self) -> bool {
        self.shared
    }

    /// The guest this check holds, to start its VM.
    pub(crate) fn guest(&self) -> Option<(Uuid, Target)> {
        let checks = CHECKS.lock().expect("check registry");
        Some((self.machine, checks.get(&self.machine)?.target.clone()?))
    }

    pub(crate) async fn windows_runner(&self, app: &App) -> sqlx::Result<bool> {
        sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT FROM test_boxes b WHERE b.machine_id=$1 AND b.live
                   AND b.reset='rolling' AND {WINDOWS_RUNNER})"
        ))
        .bind(self.machine)
        .fetch_one(&app.db)
        .await
    }

    pub(crate) async fn managed(&self, app: &App) -> sqlx::Result<bool> {
        if !self.shared {
            return Ok(false);
        }
        sqlx::query_scalar("SELECT reset='snapshots' FROM test_boxes WHERE machine_id=$1")
            .bind(self.machine)
            .fetch_one(&app.db)
            .await
    }

    /// Runner checks stage a private checkout and Test files too. Use the
    /// box's normal admission and return, not just an in-process lock. If
    /// the check disappears, dropping its claim wakes the release driver.
    pub(crate) async fn paired(
        &self,
        app: &App,
        project: impl Into<Option<Uuid>>,
    ) -> anyhow::Result<Option<lease::Claim>> {
        if !self.shared {
            return Ok(None);
        }
        let project = project.into();
        let claim = lease::Claim::take(self.machine).context(IN_USE)?;
        if let Some((machine, target)) = self.guest() {
            power::ready(app, machine, &target).await?;
        }
        let until = Instant::now() + power::PATIENCE;
        let mut repaired = false;
        loop {
            let id = sqlx::query_scalar::<_, Uuid>(&format!(
                "INSERT INTO box_leases(machine_id,holder_kind,project_id,why,phase,until,heartbeat_until)
                 SELECT machine_id,'upkeep',$2,'Dev check','preparing',now(),now()
                 FROM test_boxes b JOIN machine_maintenance USING(machine_id)
                 WHERE machine_id=$1 AND live AND state='idle' AND operation IS NULL AND (NOT paused OR $3)
                    AND NOT ({WINDOWS_RUNNER})
                 ON CONFLICT DO NOTHING RETURNING id",
            ))
            .bind(self.machine)
            .bind(project)
            .bind(self.assigned)
            .fetch_optional(&app.db)
            .await?
            .context(IN_USE)?;
            lease::prepare(app, &claim, Some(self)).await?;
            // No other holder can use this lease. Mark it for automatic return
            // before any project bytes go to the runner, even on a host restart.
            let ready =
            sqlx::query("UPDATE box_leases SET phase='releasing',ending='released' WHERE id=$1 AND phase='held'")
                .bind(id)
                .execute(&app.db)
                .await?;
            if ready.rows_affected() == 1 {
                return Ok(Some(claim));
            }
            // One with images starts in `prepare`: it waits for memory here.
            if power::short(app, self.machine).await? {
                ensure!(Instant::now() < until, Stop::Memory.message());
                tokio::time::sleep(power::pause()).await;
                continue;
            }
            ensure!(
                !repaired && super::repair::recover(app, &claim).await?,
                "The test box could not be prepared for the dev check."
            );
            repaired = true;
        }
    }
}

/// The grant rule as a plain function: a box goes to its next holder only
/// when nothing else is checking the same machine.
pub fn may_grant(checking: bool, setup_live: bool, acceptance: bool) -> bool {
    !checking && !setup_live && !acceptance
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_register_and_end() {
        let machine = Uuid::from_u128(77);
        assert!(!checking(machine));
        let first = register(machine, machine, None);
        let second = register(machine, machine, None);
        assert!(checking(machine));
        drop(first);
        assert!(checking(machine));
        drop(second);
        assert!(!checking(machine));
    }

    #[test]
    fn a_box_waits_for_every_kind_of_check() {
        assert!(may_grant(false, false, false));
        assert!(!may_grant(true, false, false));
        assert!(!may_grant(false, true, false));
        assert!(!may_grant(false, false, true));
    }
}
