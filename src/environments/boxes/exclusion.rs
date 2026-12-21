//! A box being reset is never also running a check. Dev runner checks (which
//! carry setup proofs and acceptance checks) register here for as long as
//! they talk to a machine. A test box lease is granted only when none is
//! registered, no setup lease is live and no acceptance check is queued or
//! running; a check is refused while the machine has a lease. One gate
//! orders both sides inside this server.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tokio::sync::{Mutex as Gate, MutexGuard};
use uuid::Uuid;

pub const IN_USE: &str = "This machine is in use as a test box. Try again after it is released.";

static GATE: Gate<()> = Gate::const_new(());
static CHECKS: LazyLock<Mutex<HashMap<Uuid, usize>>> = LazyLock::new(Mutex::default);

/// Held while a check talks to a machine. Dropping it ends the check.
pub struct Check(Uuid);
impl Drop for Check {
    fn drop(&mut self) {
        let mut checks = CHECKS.lock().expect("check registry");
        if let Some(n) = checks.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                checks.remove(&self.0);
            }
        }
        drop(checks);
        super::lease::poke();
    }
}

fn register(machine: Uuid) -> Check {
    *CHECKS
        .lock()
        .expect("check registry")
        .entry(machine)
        .or_default() += 1;
    Check(machine)
}

/// Whether a check is talking to this machine now.
pub fn checking(machine: Uuid) -> bool {
    CHECKS
        .lock()
        .expect("check registry")
        .contains_key(&machine)
}

/// The gate both sides hold while they decide.
pub async fn gate() -> MutexGuard<'static, ()> {
    GATE.lock().await
}

/// Start a check on a machine unless a test box lease holds it.
pub async fn begin(db: &sqlx::PgPool, machine: Uuid) -> Result<Check, &'static str> {
    let _gate = gate().await;
    // Host work on the box (an adoption, a reset) holds it without a lease.
    if super::lease::busy(machine) {
        return Err(IN_USE);
    }
    let leased = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)
            OR EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND operation IS NOT NULL)",
    )
    .bind(machine)
    .fetch_one(db)
    .await
    .map_err(|_| IN_USE)?;
    if leased {
        return Err(IN_USE);
    }
    Ok(register(machine))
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
        let first = register(machine);
        let second = register(machine);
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
