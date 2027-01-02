//! A box being reset is never also running a check. Dev runner checks (which
//! carry setup proofs and acceptance checks) register here for as long as
//! they talk to a machine. A test box lease is granted only when none is
//! registered, no setup lease is live and no acceptance check is queued or
//! running; a check is refused while the machine has a lease. One gate
//! orders both sides inside this server.
use super::{inventory, lease, power, snapshot::Stop};
use crate::{
    App,
    changes::{About, What},
    runner::{boxes::Target, dev::MachineBusy},
};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as Gate, MutexGuard};
use uuid::Uuid;

pub const IN_USE: &str = "The test box is in use.";
const CHECKING: &str = "A command or check is using this box.";
const HOST_WORK: &str = "The host is preparing or resetting this box.";
const RESERVATION_FAILED: &str = "Could not read the machine reservation. Try again.";

#[derive(Debug)]
pub(crate) enum Denial {
    Waiting(&'static str),
    Unavailable(&'static str),
}

impl From<Denial> for anyhow::Error {
    fn from(denial: Denial) -> Self {
        match denial {
            Denial::Waiting(reason) => MachineBusy(reason).into(),
            Denial::Unavailable(reason) => anyhow::Error::msg(reason),
        }
    }
}

impl Denial {
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Waiting(reason) | Self::Unavailable(reason) => reason,
        }
    }
}

static GATE: Gate<()> = Gate::const_new(());
struct Active {
    users: usize,
    command_run: Option<Uuid>,
    requested: Uuid,
    target: Option<Target>,
}

// Keyed by the physical guest's inventory row, even when the dev target
// is an older name for the same guest. Private Unix checks can overlap.
static CHECKS: LazyLock<Mutex<HashMap<Uuid, Active>>> = LazyLock::new(Mutex::default);

/// Held while a check talks to a machine. Dropping it ends the check.
pub struct Check {
    machine: Uuid,
    shared: bool,
    own_checkout: bool,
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

fn register(machine: Uuid, requested: Uuid, target: Option<Target>, command_run: Option<Uuid>) -> Check {
    let shared = target.is_some();
    CHECKS
        .lock()
        .expect("check registry")
        .entry(machine)
        .or_insert(Active {
            users: 0,
            command_run,
            requested,
            target,
        })
        .users += 1;
    Check {
        machine,
        shared,
        own_checkout: false,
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
        None,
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

/// Start a check on a machine unless a test box lease holds it.
#[cfg(test)]
pub async fn begin(db: &sqlx::PgPool, requested: Uuid) -> Result<Check, &'static str> {
    reserve(db, requested, None)
        .await
        .map_err(|denial| denial.message())
}

pub(crate) async fn reserve(
    db: &sqlx::PgPool,
    requested: Uuid,
    run: Option<Uuid>,
) -> Result<Check, Denial> {
    reserve_use(db, requested, run, None, None).await
}

pub(crate) async fn reserve_command<F: Future<Output = Result<()>> + Send>(
    app: &App,
    requested: Uuid,
    run: Uuid,
    started: bool,
    current: impl Fn() -> F + Send + Sync,
) -> Result<Check> {
    let attempt = || async {
        current().await?;
        Ok(reserve_use(&app.db, requested, Some(run), Some(run), None).await?)
    };
    if started {
        acquire(app, Work::Run(run), attempt).await
    } else {
        brief(attempt).await
    }
}

fn occupied(machine: Uuid, command_run: Option<Uuid>) -> bool {
    CHECKS.lock().expect("check registry").iter().any(|(id, active)| {
        (*id == machine || active.requested == machine)
            && (command_run.is_none() || active.command_run != command_run)
    })
}

async fn reserve_use(
    db: &sqlx::PgPool,
    requested: Uuid,
    run: Option<Uuid>,
    command_run: Option<Uuid>,
    setup: Option<Uuid>,
) -> Result<Check, Denial> {
    use Denial::{Unavailable, Waiting};
    let _gate = gate().await;
    inventory::lift_rolling(db)
        .await
        .map_err(|_| Unavailable(RESERVATION_FAILED))?;
    let shared = sqlx::query_as::<_, (Uuid, Option<String>, String, String, bool, bool, Option<String>)>(&format!(
        "SELECT b.machine_id,b.peer_id,b.account,d.address,job.assigned,
            EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id AND l.run_id=$2),
            CASE WHEN NOT b.live THEN 'unverified'
                 WHEN EXISTS(SELECT FROM machine_maintenance m
                       WHERE (m.machine_id=b.machine_id OR m.machine_id IN
                              (SELECT machine_id FROM box_aliases WHERE box_id=b.machine_id))
                         AND m.paused AND NOT job.assigned AND NOT EXISTS(
                              SELECT FROM box_leases l WHERE l.machine_id=b.machine_id
                                AND l.run_id=$2 AND l.phase='held'
                                AND l.heartbeat_until>statement_timestamp())) THEN 'paused'
                 WHEN b.peer_id IS NULL THEN 'identity'
                 WHEN b.operation IS NOT NULL THEN 'operation'
                 WHEN b.state='needs_look' AND box_in_hand(b.look,false) THEN 'repair'
                 WHEN b.state<>'idle' AND b.reset='snapshots' THEN 'withheld'
                 WHEN EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id
                  AND NOT coalesce(l.run_id=$2 AND l.phase='held'
                         AND l.heartbeat_until>statement_timestamp(),false)) THEN 'checkout'
                 WHEN EXISTS(SELECT FROM machine_maintenance m
                       WHERE (m.machine_id=b.machine_id OR m.machine_id IN
                              (SELECT machine_id FROM box_aliases WHERE box_id=b.machine_id))
                         AND ($3::uuid IS NULL OR m.setup_id IS DISTINCT FROM $3) AND m.setup_until>statement_timestamp()) THEN 'setup'
            END
         FROM test_boxes b JOIN dev_machines d ON d.id=b.machine_id
         CROSS JOIN (SELECT {ASSIGNED} AS assigned) job
         WHERE b.machine_id=coalesce((SELECT box_id FROM box_aliases WHERE machine_id=$1),$1)"
    ))
    .bind(requested)
    .bind(run)
    .bind(setup)
    .fetch_optional(db)
    .await
    .map_err(|_| Unavailable(RESERVATION_FAILED))?;
    match shared {
        None => {
            if lease::busy(requested) {
                return Err(Waiting(HOST_WORK));
            }
            let (windows, setting_up, paused) = sqlx::query_as::<_, (bool, bool, bool)>(&format!(
                "SELECT d.platform='windows',
                        s.setup_until>statement_timestamp() AND ($3::uuid IS NULL OR s.setup_id IS DISTINCT FROM $3),
                        s.paused AND NOT job.assigned
                 FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
                 CROSS JOIN (SELECT {ASSIGNED} AS assigned) job
                 WHERE d.id=$1 AND d.forgotten_at IS NULL"
            ))
            .bind(requested)
            .bind(run)
            .bind(setup)
            .fetch_optional(db)
            .await
            .map_err(|_| Unavailable(RESERVATION_FAILED))?
            .ok_or(Unavailable("The box is no longer available."))?;
            if paused {
                return Err(Unavailable("The box is paused. Resume it to start new work."));
            }
            if setting_up {
                return Err(Waiting("A setup check is using this box."));
            }
            if (windows || setup.is_some()) && occupied(requested, command_run) {
                return Err(Waiting(CHECKING));
            }
            Ok(register(requested, requested, None, command_run))
        }
        Some((machine, peer, account, address, assigned, own_checkout, blocked)) => {
            match blocked.as_deref() {
                Some("unverified") => {
                    return Err(Unavailable("The box is no longer live in the pool."));
                }
                Some("withheld") => return Err(Unavailable(lease::NEEDS_LOOK)),
                Some("repair") => return Err(Waiting("The host is repairing this box.")),
                Some("operation") => return Err(Waiting(HOST_WORK)),
                Some("checkout") => return Err(Waiting(IN_USE)),
                Some("paused") => {
                    return Err(Unavailable("The box is paused. Resume it to start new work."));
                }
                Some("setup") => {
                    return Err(Waiting("A setup check is using this box. Wait for it to finish."));
                }
                Some("identity") => {
                    return Err(Unavailable(
                        "The box has no verified tailnet identity. Check its connection.",
                    ));
                }
                Some(_) => return Err(Unavailable(RESERVATION_FAILED)),
                None => {}
            }
            if lease::busy(machine) || lease::busy(requested) {
                return Err(Waiting(HOST_WORK));
            }
            if occupied(machine, command_run) || occupied(requested, command_run) {
                return Err(Waiting(CHECKING));
            }
            let mut check = register(
                machine,
                requested,
                Some(Target {
                    peer_id: peer,
                    account,
                    address,
                }),
                command_run,
            );
            check.assigned = assigned;
            check.own_checkout = own_checkout;
            Ok(check)
        }
    }
}

impl Check {
    pub(crate) fn own_checkout(&self) -> bool {
        self.own_checkout
    }

    pub(crate) fn shared(&self) -> bool {
        self.shared
    }

    /// The guest this check holds, to start its VM.
    pub(crate) fn guest(&self) -> Option<(Uuid, Target)> {
        let checks = CHECKS.lock().expect("check registry");
        Some((self.machine, checks.get(&self.machine)?.target.clone()?))
    }

    pub(crate) async fn windows_runner(&self, app: &App) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND live
                   AND platform='windows')",
        )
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
        if !self.shared || self.own_checkout {
            return Ok(None);
        }
        let project = project.into();
        let claim = lease::Claim::take(self.machine).ok_or(MachineBusy(HOST_WORK))?;
        if let Some((machine, target)) = self.guest() {
            power::ready(app, machine, &target).await?;
        }
        let until = Instant::now() + power::PATIENCE;
        let mut repaired = false;
        loop {
            let id = sqlx::query_scalar::<_, Uuid>(
                "INSERT INTO box_leases(machine_id,holder_kind,project_id,why,phase,until,heartbeat_until)
                 SELECT machine_id,'upkeep',$2,'Dev check','preparing',now(),now()
                 FROM test_boxes b JOIN machine_maintenance USING(machine_id)
                 WHERE machine_id=$1 AND live AND (b.state='idle' OR b.reset='rolling') AND b.operation IS NULL AND (NOT paused OR $3)
                 ON CONFLICT DO NOTHING RETURNING id",
            )
            .bind(self.machine)
            .bind(project)
            .bind(self.assigned)
            .fetch_optional(&app.db)
            .await?;
            let Some(id) = id else {
                let ready: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM test_boxes b JOIN machine_maintenance USING(machine_id)
                       WHERE machine_id=$1 AND live AND (b.state='idle' OR b.reset='rolling')
                         AND (NOT paused OR $2))",
                )
                .bind(self.machine)
                .bind(self.assigned)
                .fetch_one(&app.db)
                .await?;
                ensure!(ready, "The test box is no longer available.");
                return Err(MachineBusy(IN_USE).into());
            };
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
                "The test box could not be prepared for the saved check."
            );
            repaired = true;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Work {
    Request,
    Run(Uuid),
    Step(Uuid),
    Acceptance(Uuid),
    Setup { run: Option<Uuid>, token: Uuid },
}

impl Work {
    fn row(self) -> Option<(&'static str, Uuid)> {
        match self {
            Self::Request | Self::Setup { run: None, .. } => None,
            Self::Setup { run: Some(run), .. } | Self::Run(run) | Self::Step(run) => Some(("runs", run)),
            Self::Acceptance(check) => Some(("acceptance_checks", check)),
        }
    }

    pub(crate) async fn reserve(
        self,
        db: &sqlx::PgPool,
        machine: Uuid,
        run: Option<Uuid>,
    ) -> Result<Check, Denial> {
        let setup = match self {
            Self::Setup { token, .. } => Some(token),
            _ => None,
        };
        reserve_use(db, machine, run.filter(|_| setup.is_none()), None, setup).await
    }

    async fn clear(self, app: &App) -> sqlx::Result<()> {
        let Some((table, id)) = self.row() else { return Ok(()) };
        let idle = if table == "runs" { "AND cardinality(box_waits)=0" } else { "" };
        let changed = sqlx::query(&format!(
            "UPDATE {table} SET machine_wait_since=NULL WHERE id=$1 AND machine_wait_since IS NOT NULL {idle}"
        )).bind(id).execute(&app.db).await?;
        if changed.rows_affected() != 0 {
            app.changed_in(What::about(About::Work));
        }
        Ok(())
    }
}

/// Each call owns its registration. Closing its channel also cleans up if
/// the call is dropped during the first database write.
struct BoxWait {
    finish: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<sqlx::Result<()>>,
}

impl BoxWait {
    fn start(app: &App, run: Uuid, reason: &str) -> Self {
        let token = Uuid::new_v4();
        let app = app.clone();
        let line = format!("Waiting for a busy box. {reason}");
        let (finish, pending) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            sqlx::query("UPDATE runs SET box_waits=array_append(box_waits,$2),
                machine_wait_since=coalesce(machine_wait_since,now()),progress=$3
                WHERE id=$1 AND status='running' AND NOT cancel_requested")
                .bind(run).bind(token).bind(line).execute(&app.db).await?;
            app.changed_in(What::of(run).on(About::Work));
            let _ = pending.await;
            clear_wait(&app, run, token).await
        });
        Self { finish, task }
    }

    async fn clear(self) -> Result<()> {
        drop(self.finish);
        self.task.await??;
        Ok(())
    }
}

async fn clear_wait(app: &App, run: Uuid, token: Uuid) -> sqlx::Result<()> {
    let changed = sqlx::query("UPDATE runs SET box_waits=array_remove(box_waits,$2),
        machine_wait_since=CASE WHEN cardinality(box_waits)>1 THEN machine_wait_since END,
        progress=CASE WHEN cardinality(box_waits)=1 AND progress LIKE 'Waiting for a busy box.%'
            THEN 'The box is free. Continuing.' ELSE progress END
        WHERE id=$1 AND $2=ANY(box_waits)")
        .bind(run).bind(token).execute(&app.db).await?;
    if changed.rows_affected() != 0 {
        app.changed_in(What::of(run).on(About::Work));
    }
    Ok(())
}

const PAUSE: Duration = Duration::from_secs(2);

/// A request makes a few attempts at a busy reservation. Each operation
/// still owns the deadline for its actual probe or installation.
pub(crate) async fn brief<T, F: Future<Output = Result<T>>>(
    attempt: impl Fn() -> F,
) -> Result<T> {
    for _ in 0..2 {
        let result = attempt().await;
        if !result.as_ref().is_err_and(|e| e.is::<MachineBusy>()) {
            return result;
        }
        tokio::time::sleep(PAUSE).await;
    }
    attempt().await
}

/// A check that needs the box waits for it; whoever only asks for a box gets
/// an answer after about six seconds that says who has it, and can do
/// something else.
///
/// | Path | When the box is busy |
/// | --- | --- |
/// | Saved step check, base comparison and sprint drive | Queue the step and keep its evidence and tries |
/// | Acceptance check and drive | Queue the check and continue from its saved evidence |
/// | Direct Build | Keep the finished candidate and wait |
/// | Maintenance opening | Queue the step |
/// | Other opening and planner readiness | Start planning and development with the busy observation |
/// | Setup, add-on tests, baseline and inspection | Answer after a few seconds. A started setup can wait for its runner |
/// | Environments page Check | Answer within a few seconds, independently for each box |
/// | Release drive, browser, SSH, desktop and box tools | Return the queued request and holder. A started command can wait for its connection |
/// | Pinned targets, own SSH, tagged and Windows boxes | Follow the rule for the work above. Host check slots queue independently |
pub(crate) async fn acquire<T, F: Future<Output = Result<T>> + Send>(
    app: &App,
    work: Work,
    attempt: impl Fn() -> F + Send,
) -> Result<T> {
    let mut wait = None;
    loop {
        let result = attempt().await;
        let Some(busy) = result.as_ref().err().and_then(|e| e.downcast_ref::<MachineBusy>()) else {
            if let Some(wait) = wait {
                BoxWait::clear(wait).await?;
            } else {
                work.clear(app).await?;
            }
            return result;
        };
        if matches!(work, Work::Step(_) | Work::Acceptance(_)) {
            return result;
        }
        if wait.is_none() && let Some(("runs", run)) = work.row() {
            wait = Some(BoxWait::start(app, run, busy.0));
        }
        tokio::time::sleep(PAUSE).await;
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
        let first = register(machine, machine, None, None);
        let second = register(machine, machine, None, None);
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
