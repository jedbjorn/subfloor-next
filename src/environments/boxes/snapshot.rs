//! Snapshot mode: the host resets a box's VM to its image at every take and
//! every release, and adopts an owner-picked snapshot as the first image.
//! Every hypervisor change is marked in the database while it runs, so a
//! restart in the middle is reported as an unknown outcome, never retried.
use super::lease;
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict,
    runner::{
        boxes::{
            self as transport, Outcome as Ran, Target,
            hypervisor::{Domain, Hypervisor, Outcome, Owned, Power, Provider, Snapshot},
        },
        client::Fault,
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

/// How long a guest gets to shut down by itself before the host powers it
/// off. Only a box that is being reverted anyway is ever powered off.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(60);
/// How long a booted box has to answer over Tailscale SSH. The test suites
/// shorten it.
pub fn boot_wait() -> Duration {
    let seconds = std::env::var("SF_BOX_BOOT_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok());
    Duration::from_secs(seconds.unwrap_or(150))
}
/// The least free space a box needs to be adopted.
const FREE_KIB: u64 = 2 * 1024 * 1024;

pub const PICK_VM: &str = "Pick a VM from the list.";
pub const PICK_SNAPSHOT: &str = "Pick a snapshot from the list.";
pub const SERVER_SNAPSHOT: &str = "Pick a snapshot the server did not make.";
pub const OFFLINE: &str = "Pick a snapshot taken with the VM shut off.";
pub const DOMAIN_TAKEN: &str = "Another test box uses this VM.";
pub const SHUT_DOWN: &str = "Shut down the VM first.";
pub const NO_VMS: &str = "The server could not read its VMs.";
pub(super) const START_MEMORY: &str =
    "The server has too little free memory to start this machine now.";
pub(super) const START_NO_ANSWER: &str = "The machine started but did not answer in time.";
pub(super) const START_FAILED: &str = "The machine did not start.";
pub const RESET_UNKNOWN: &str = "The host could not confirm the VM reset. Check the VM.";
pub const RESET_REFUSED: &str = "The VM refused the reset. Check the VM.";
pub const NO_ANSWER: &str =
    "The test box did not answer. Check its Tailscale SSH rule and account.";
pub const SUDO: &str = "The box account needs passwordless sudo.";
pub const DISK: &str = "The test box needs at least 2 GiB free.";
pub const CREDENTIALS: &str = "Remove the saved credentials first.";
pub const SAVE_FAILED: &str = "The host could not save the Fresh image. Check the VM.";
pub const REREGISTER: &str = "This box already has a managed reset image.";
pub const CHECKING: &str = "A check is running on this machine. Try again shortly.";
pub const NO_IMAGE: &str = "This test box has no image yet. Ask the owner.";

/// The VM behind one test box, from the recorded link only.
pub struct Vm {
    pub machine: Uuid,
    /// Reset to an image at every take and release.
    pub managed: bool,
    /// Someone works on it by hand.
    pub paused: bool,
    windows: bool,
    pub to_clear: Vec<Uuid>,
    pub provider: Provider,
    pub domain: Domain,
    uuid: Option<Uuid>,
}

impl Vm {
    pub async fn load(app: &App, machine: Uuid) -> sqlx::Result<Option<Self>> {
        type Row = (Uuid, String, Option<Uuid>, bool, bool, bool, Vec<Uuid>);
        let row = sqlx::query_as::<_, Row>(
            "SELECT hypervisor_id,domain,domain_uuid,b.reset='snapshots',p.paused,b.platform='windows',to_clear
             FROM test_boxes b JOIN box_pool p USING(machine_id)
             WHERE machine_id=$1 AND domain IS NOT NULL",
        )
        .bind(machine)
        .fetch_optional(&app.db)
        .await?;
        Ok(row.and_then(
            |(hypervisor, domain, uuid, managed, paused, windows, to_clear)| {
                Some(Self {
                    machine,
                    managed,
                    paused,
                    windows,
                    to_clear,
                    provider: Provider::for_box(hypervisor)?,
                    domain: Domain::parse(&domain)?,
                    uuid,
                })
            },
        ))
    }

    // A powered-off peer can be offline, but must still be a test box, and
    // the VM of this name must still be the one that was linked. Recheck
    // even during adoption, before saving a VM binding.
    pub(super) async fn change<T>(
        &self,
        app: &App,
        call: impl std::future::Future<Output = Outcome<T>>,
    ) -> Outcome<T> {
        if super::manage::qualifies(app, self.machine).await.is_err() {
            return Outcome::Refused;
        }
        let Outcome::Done(facts) = self.provider.facts(&self.domain).await else {
            return Outcome::Refused;
        };
        if self.uuid.is_some_and(|uuid| uuid != facts.uuid) {
            return Outcome::Refused;
        }
        if self.uuid.is_none() {
            // Linked before the server kept the ID.
            let saved = sqlx::query(
                "UPDATE test_boxes SET domain_uuid=$3
                 WHERE machine_id=$1 AND domain=$2 AND domain_uuid IS NULL",
            )
            .bind(self.machine)
            .bind(self.domain.as_str())
            .bind(facts.uuid)
            .execute(&app.db)
            .await;
            if saved.is_err() {
                return Outcome::Refused;
            }
        }
        call.await
    }

    /// Wait for the started guest. Windows has no shell to ask: there it is
    /// up when the tailnet sees it.
    pub(super) async fn answers(&self, target: &Target, wait: Duration) -> Result<(), Stop> {
        until(target, wait, !self.windows)
            .await
            .map_err(Stop::Unreached)
    }
}

/// The current image of a kind, as recorded by the server.
pub async fn image(app: &App, machine: Uuid, kind: &str) -> sqlx::Result<Option<Snapshot>> {
    let name = sqlx::query_scalar::<_, String>(
        "SELECT snapshot FROM box_images WHERE machine_id=$1 AND kind=$2 AND state='current'
            AND project_id IS NULL",
    )
    .bind(machine)
    .bind(kind)
    .fetch_optional(&app.db)
    .await?;
    Ok(name.as_deref().and_then(Snapshot::parse))
}

/// Why a reset or a boot stopped. Each names the operation for the owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// The server cannot tell what happened. Never retried by the host.
    Unknown(&'static str),
    /// The hypervisor said no.
    Refused(&'static str),
    /// The box booted but the host could not run a command there in time.
    Unreached(Fault),
    /// The server cannot carry the VM now. Nothing was started.
    Memory,
}

impl Stop {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Unknown(_) => "unknown",
            Self::Refused(_) | Self::Memory => "reset_failed",
            Self::Unreached(Fault::Client) => "no_client",
            Self::Unreached(Fault::Refused) => "not_let_in",
            Self::Unreached(Fault::NoAnswer) => "no_answer",
        }
    }
    fn operation(&self) -> &'static str {
        match self {
            Self::Unknown(op) | Self::Refused(op) => op,
            Self::Unreached(_) | Self::Memory => "start",
        }
    }
    /// Why a start failed, for whoever waits for the machine.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Memory => START_MEMORY,
            Self::Unreached(fault) => lease::unreached(*fault, START_NO_ANSWER),
            _ => START_FAILED,
        }
    }
}

pub(super) async fn power(app: &App, machine: Uuid, power: Power) -> sqlx::Result<()> {
    sqlx::query("UPDATE test_boxes SET power=$2 WHERE machine_id=$1")
        .bind(machine)
        .bind(power.as_str())
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// Run one hypervisor change with the in-flight marker around it. The
/// marker stays until an uncertain result has put the box on hold.
pub(super) async fn guarded<T>(
    app: &App,
    vm: &Vm,
    op: &'static str,
    snapshot: Option<&str>,
    lease: Option<Uuid>,
    call: impl std::future::Future<Output = Outcome<T>>,
) -> sqlx::Result<Outcome<T>> {
    let marker = json!({"op":op,"snapshot":snapshot,"lease":lease,"at":now_seconds()});
    let marked =
        sqlx::query("UPDATE test_boxes SET operation=$2 WHERE machine_id=$1 AND operation IS NULL")
            .bind(vm.machine)
            .bind(marker)
            .execute(&app.db)
            .await?;
    if marked.rows_affected() != 1 {
        return Ok(Outcome::Unknown);
    }
    let outcome = vm.change(app, call).await;
    if !matches!(outcome, Outcome::Unknown) {
        sqlx::query("UPDATE test_boxes SET operation=NULL WHERE machine_id=$1")
            .bind(vm.machine)
            .execute(&app.db)
            .await?;
    }
    Ok(outcome)
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Shut the guest down, and power it off if it does not go in time.
pub async fn power_off(app: &App, vm: &Vm, lease: Option<Uuid>) -> sqlx::Result<Result<(), Stop>> {
    let p = &vm.provider;
    let shut = guarded(
        app,
        vm,
        "shutdown",
        None,
        lease,
        p.shutdown(&vm.domain, SHUTDOWN_WAIT),
    )
    .await?;
    match shut {
        Outcome::Done(true) => {}
        Outcome::Done(false) | Outcome::Refused => {
            match guarded(app, vm, "destroy", None, lease, p.destroy(&vm.domain)).await? {
                Outcome::Done(()) => {}
                Outcome::Refused => return Ok(Err(Stop::Refused("destroy"))),
                Outcome::Unknown => return Ok(Err(Stop::Unknown("destroy"))),
            }
        }
        Outcome::Unknown => return Ok(Err(Stop::Unknown("shutdown"))),
    }
    power(app, vm.machine, Power::Off).await?;
    Ok(Ok(()))
}

/// Power off, revert to the image and leave the VM off. The same steps at
/// every release, at a take, and when the owner asks.
pub async fn reset(
    app: &App,
    vm: &Vm,
    image: &Snapshot,
    lease: Option<Uuid>,
) -> sqlx::Result<Result<(), Stop>> {
    if let Err(stop) = power_off(app, vm, lease).await? {
        return Ok(Err(stop));
    }
    let p = &vm.provider;
    match guarded(
        app,
        vm,
        "revert",
        Some(image.as_str()),
        lease,
        p.revert(&vm.domain, image),
    )
    .await?
    {
        Outcome::Done(()) => {}
        Outcome::Refused => return Ok(Err(Stop::Refused("revert"))),
        Outcome::Unknown => return Ok(Err(Stop::Unknown("revert"))),
    }
    // An offline image reverts to a powered-off VM. Anything else is not a
    // reset the host can vouch for.
    match p.state(&vm.domain).await {
        Outcome::Done(Power::Off) => {}
        Outcome::Done(_) | Outcome::Refused => return Ok(Err(Stop::Refused("revert"))),
        Outcome::Unknown => return Ok(Err(Stop::Unknown("revert"))),
    }
    power(app, vm.machine, Power::Off).await?;
    Ok(Ok(()))
}

/// Start the VM and wait for the box to answer as its account.
pub async fn boot(
    app: &App,
    vm: &Vm,
    target: &Target,
    lease: Option<Uuid>,
) -> sqlx::Result<Result<(), Stop>> {
    let p = &vm.provider;
    if let Outcome::Done(facts) = p.facts(&vm.domain).await
        && !crate::scheduler::carry(facts.memory_mb)
    {
        return Ok(Err(Stop::Memory));
    }
    super::power::starting(app, vm.machine).await?;
    let mut outcome = launch(app, vm, lease).await?;
    if outcome == Outcome::Refused {
        // One more try, for whoever starts it.
        tokio::time::sleep((boot_wait() / 5).min(Duration::from_secs(10))).await;
        outcome = launch(app, vm, lease).await?;
    }
    match outcome {
        Outcome::Done(()) => {}
        Outcome::Refused => {
            power(app, vm.machine, Power::Off).await?;
            return Ok(Err(Stop::Refused("start")));
        }
        Outcome::Unknown => return Ok(Err(Stop::Unknown("start"))),
    }
    let ready = vm.answers(target, boot_wait()).await;
    power(app, vm.machine, Power::Running).await?;
    Ok(ready)
}

/// Only a box with images counts on what a start leaves behind. Another is
/// just looked at again.
async fn launch(app: &App, vm: &Vm, lease: Option<Uuid>) -> sqlx::Result<Outcome<()>> {
    let p = &vm.provider;
    let start = p.start(&vm.domain);
    if vm.managed {
        return guarded(app, vm, "start", None, lease, start).await;
    }
    Ok(match vm.change(app, start).await {
        Outcome::Unknown if p.state(&vm.domain).await == Outcome::Done(Power::Running) => {
            Outcome::Done(())
        }
        Outcome::Unknown => Outcome::Refused,
        known => known,
    })
}

/// How long the same fault may go on before more waiting is no use: a box
/// that is still starting can refuse for a moment, a program on this server
/// that does not start will not get better.
fn patience(fault: Fault, wait: Duration) -> Duration {
    match fault {
        Fault::Client => Duration::from_secs(3),
        Fault::Refused => Duration::from_secs(30),
        Fault::NoAnswer => wait,
    }
}

/// Poll the tailnet and then the box itself until it runs a command.
pub async fn answer(target: &Target, wait: Duration) -> Result<(), Fault> {
    until(target, wait, true).await
}

async fn until(target: &Target, wait: Duration, shell: bool) -> Result<(), Fault> {
    let end = tokio::time::Instant::now() + wait;
    let mut fault = Fault::NoAnswer;
    let mut since = tokio::time::Instant::now();
    loop {
        let online = match transport::status().await {
            Ok(status) => transport::authorize(&status, target) == Ok(true),
            Err(_) => false,
        };
        if online && !shell {
            return Ok(());
        }
        if online
            && let Ok(ran) =
                transport::exec(target, "true", vec![], 1024, Duration::from_secs(20)).await
        {
            if ran.outcome == Ran::Exited(0) {
                return Ok(());
            }
            if ran.fault() != fault {
                fault = ran.fault();
                since = tokio::time::Instant::now();
            }
        }
        if since.elapsed() >= patience(fault, wait) || tokio::time::Instant::now() >= end {
            return Err(fault);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Mark a snapshot box for the owner: one fixed reason and the operation.
pub async fn blocked(app: &App, machine: Uuid, stop: &Stop) -> sqlx::Result<()> {
    let power = if matches!(stop, Stop::Unknown(_)) {
        "unknown"
    } else {
        "known"
    };
    sqlx::query(
        "UPDATE test_boxes SET state='needs_look',operation=NULL,
            power=CASE WHEN $4='unknown' THEN 'unknown' ELSE power END,
            look=jsonb_build_object('reason',$2::text,'operation',$3::text,'at',extract(epoch FROM now())::bigint)
                ||CASE WHEN state='needs_look' AND look ? 'devops' THEN jsonb_build_object('devops',look->'devops') ELSE '{}' END,
            cleanup=jsonb_build_object('result',$2::text,'at',extract(epoch FROM now())::bigint),revision=revision+1
         WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(stop.reason())
    .bind(stop.operation())
    .bind(power)
    .execute(&app.db)
    .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// A change this server started and never saw finish, as after a restart.
/// Its outcome is unknown: the box waits for the owner.
pub async fn interrupted(app: &App, machine: Uuid, op: &str) -> sqlx::Result<()> {
    let op = match op {
        "adopt" => "adopt",
        "shutdown" => "shutdown",
        "destroy" => "destroy",
        "start" => "start",
        "create" => "create",
        "delete" => "delete",
        _ => "revert",
    };
    blocked(app, machine, &Stop::Unknown(op)).await?;
    lease::event(
        app,
        machine,
        "interrupted",
        None,
        None,
        json!({"operation":op}),
    )
    .await;
    Ok(())
}

// ---------- Adoption ----------

/// The VMs on this server for the registration form. Owner only.
pub async fn domains(provider: &Provider) -> Api<Vec<Value>> {
    let Outcome::Done(names) = provider.domains().await else {
        return Err(conflict(NO_VMS));
    };
    let mut out = Vec::new();
    for name in names.iter().take(64) {
        let Some(domain) = Domain::parse(name) else {
            continue;
        };
        let power = match provider.state(&domain).await {
            Outcome::Done(p) => p.as_str(),
            _ => "unknown",
        };
        out.push(json!({"name":name,"power":power}));
    }
    Ok(out)
}

/// A domain the owner picked, checked against the live list.
pub async fn picked_domain(provider: &Provider, name: &str) -> Api<Domain> {
    let domain = Domain::parse(name).ok_or_else(|| bad(PICK_VM))?;
    let Outcome::Done(names) = provider.domains().await else {
        return Err(conflict(NO_VMS));
    };
    if !names.iter().any(|n| n == name) {
        return Err(bad(PICK_VM));
    }
    Ok(domain)
}

/// The snapshots a box can adopt: taken offline, internal, not the server's.
pub async fn adoptable(provider: &Provider, domain: &Domain) -> Api<Vec<Value>> {
    let Outcome::Done(names) = provider.snapshots(domain).await else {
        return Err(conflict(NO_VMS));
    };
    let mut out = Vec::new();
    for name in names.iter().take(64) {
        let Some(snapshot) = Snapshot::parse(name) else {
            continue;
        };
        if snapshot.server_owned() {
            continue;
        }
        if let Outcome::Done(info) = provider.info(domain, &snapshot).await
            && info.offline
            && info.internal
        {
            out.push(json!({"name":name,"created":info.created}));
        }
    }
    Ok(out)
}

pub struct Adoption<'a> {
    pub machine: Uuid,
    pub target: Target,
    pub domain: &'a str,
    pub snapshot: &'a str,
}

fn adoption_stop(stop: Stop) -> crate::ApiError {
    match stop {
        Stop::Unknown(_) => conflict(RESET_UNKNOWN),
        Stop::Refused(_) => conflict(RESET_REFUSED),
        Stop::Memory => conflict(stop.message()),
        Stop::Unreached(fault) => bad(lease::unreached(fault, NO_ANSWER)),
    }
}

/// Adopt an owner-picked snapshot as Fresh generation 1: reset to it, boot,
/// prove the box healthy and free of credentials, reset again and save the
/// server's own copy offline. The adopted snapshot becomes the recovery
/// image, never deleted or overwritten. Never repeat an interrupted change.
pub async fn adopt(app: &App, a: Adoption<'_>) -> Api<()> {
    let provider = Provider::for_box(crate::environments::HERE).ok_or_else(|| conflict(NO_VMS))?;
    let domain = picked_domain(&provider, a.domain).await?;
    let snapshot = Snapshot::parse(a.snapshot).ok_or_else(|| bad(PICK_SNAPSHOT))?;
    if snapshot.server_owned() {
        return Err(bad(SERVER_SNAPSHOT));
    }
    let Outcome::Done(names) = provider.snapshots(&domain).await else {
        return Err(conflict(NO_VMS));
    };
    if !names.iter().any(|n| n == snapshot.as_str()) {
        return Err(bad(PICK_SNAPSHOT));
    }
    let info = match provider.info(&domain, &snapshot).await {
        Outcome::Done(info) => info,
        _ => return Err(conflict(NO_VMS)),
    };
    if !info.offline || !info.internal {
        return Err(bad(OFFLINE));
    }
    let taken = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE hypervisor_id=$1 AND domain=$2 AND machine_id<>$3)",
    )
    .bind(crate::environments::HERE)
    .bind(domain.as_str())
    .bind(a.machine)
    .fetch_one(&app.db)
    .await?;
    if taken {
        return Err(conflict(DOMAIN_TAKEN));
    }
    let status = transport::status()
        .await
        .map_err(|_| bad(transport::STATUS_FAILED))?;
    transport::authorize(&status, &a.target).map_err(bad)?;
    // Before the VM's power is read: a check that goes on after its page was
    // closed runs the VM itself, and nobody should shut it down then.
    let _claim = super::manage::reserve(app, a.machine).await?;
    super::manage::free_to_register(app, a.machine).await?;
    match provider.state(&domain).await {
        Outcome::Done(Power::Off) => {}
        Outcome::Done(_) => return Err(conflict(SHUT_DOWN)),
        _ => return Err(conflict(NO_VMS)),
    }
    // The next free generation: never reuse a name already on the VM.
    let generation = names
        .iter()
        .filter_map(|n| Owned::generation(n, None))
        .max()
        .unwrap_or(0)
        + 1;
    let fresh = Owned::fresh(generation);
    let Outcome::Done(facts) = provider.facts(&domain).await else {
        return Err(conflict(NO_VMS));
    };
    if !crate::scheduler::carry(facts.memory_mb) {
        return Err(conflict(Stop::Memory.message()));
    }
    let vm = Vm {
        machine: a.machine,
        managed: true,
        paused: false,
        windows: false,
        to_clear: vec![],
        provider,
        domain,
        uuid: Some(facts.uuid),
    };
    // Keep an interrupted adoption out of the rolling pool even when
    // the host died between changing the VM and saving the new binding.
    // Two proposed bindings can name one VM. Reserve the domain before
    // either starts a change, not just when saving the finished image.
    let gate = super::exclusion::gate().await;
    let marker = sqlx::query(
        "UPDATE test_boxes SET operation=jsonb_build_object('op','adopt','domain',$2::text)
         WHERE machine_id=$1 AND reset='rolling' AND operation IS NULL AND live
           AND NOT EXISTS(SELECT FROM test_boxes o WHERE o.machine_id<>$1
             AND (o.domain=$2 OR o.operation->>'domain'=$2))",
    )
    .bind(a.machine)
    .bind(vm.domain.as_str())
    .execute(&app.db)
    .await?;
    drop(gate);
    if marker.rows_affected() != 1 {
        return Err(conflict(DOMAIN_TAKEN));
    }
    let p = &vm.provider;
    match vm.change(app, p.revert(&vm.domain, &snapshot)).await {
        Outcome::Done(()) => {}
        Outcome::Refused => return Err(conflict(RESET_REFUSED)),
        Outcome::Unknown => return Err(conflict(RESET_UNKNOWN)),
    }
    match vm.change(app, p.start(&vm.domain)).await {
        Outcome::Done(()) => {}
        Outcome::Refused => return Err(conflict(RESET_REFUSED)),
        Outcome::Unknown => return Err(conflict(RESET_UNKNOWN)),
    }
    let health = health(&a.target).await;
    // Whatever the health check found, the VM goes back off and back to
    // the snapshot: nothing from this boot is kept.
    let off = match vm.change(app, p.shutdown(&vm.domain, SHUTDOWN_WAIT)).await {
        Outcome::Done(true) => Ok(()),
        Outcome::Done(false) | Outcome::Refused => {
            match vm.change(app, p.destroy(&vm.domain)).await {
                Outcome::Done(()) => Ok(()),
                Outcome::Refused => Err(Stop::Refused("destroy")),
                Outcome::Unknown => Err(Stop::Unknown("destroy")),
            }
        }
        Outcome::Unknown => Err(Stop::Unknown("shutdown")),
    };
    off.map_err(adoption_stop)?;
    match vm.change(app, p.revert(&vm.domain, &snapshot)).await {
        Outcome::Done(()) => {}
        Outcome::Refused => return Err(conflict(RESET_REFUSED)),
        Outcome::Unknown => return Err(conflict(RESET_UNKNOWN)),
    }
    // A definite refusal of the image, with the VM safely back off, is
    // not an interrupted operation. The owner can pick a different one.
    if health.is_err() {
        sqlx::query("UPDATE test_boxes SET operation=NULL WHERE machine_id=$1")
            .bind(a.machine)
            .execute(&app.db)
            .await?;
    }
    let fingerprint = health?;
    if vm.change(app, p.create(&vm.domain, &fresh)).await != Outcome::Done(()) {
        return Err(conflict(SAVE_FAILED));
    }
    match p.info(&vm.domain, fresh.snapshot()).await {
        Outcome::Done(saved) if saved.offline && saved.internal => {}
        Outcome::Done(_) => {
            // Not the offline internal image the server asked for: remove
            // the server's own copy. The adopted snapshot is never touched.
            let _ = vm.change(app, p.delete(&vm.domain, &fresh)).await;
            return Err(conflict(SAVE_FAILED));
        }
        _ => return Err(conflict(SAVE_FAILED)),
    }
    let mut tx = app.db.begin().await?;
    let saved = sqlx::query(
        "INSERT INTO test_boxes(machine_id,reset,account,os,checked_at,hypervisor_id,domain,power,domain_uuid)
         VALUES($1,'snapshots',$2,$3,now(),$4,$5,'off',$6)
         ON CONFLICT (machine_id) DO UPDATE SET reset='snapshots',account=$2,os=$3,checked_at=now(),
            hypervisor_id=$4,domain=$5,power='off',domain_uuid=$6,reference=NULL,cleanup=NULL,operation=NULL,revision=test_boxes.revision+1
         WHERE test_boxes.reset='rolling' AND test_boxes.state='idle'
            AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1)",
    )
    .bind(a.machine)
    .bind(&a.target.account)
    .bind(json!(fingerprint.get("os")))
    .bind(crate::environments::HERE)
    .bind(vm.domain.as_str())
    .bind(vm.uuid)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(conflict(REREGISTER));
    }
    // The adopted snapshot's own age is the image's OS age.
    sqlx::query(
        "INSERT INTO box_images(machine_id,kind,gen,snapshot,state,os_checked_at,created_at,proven_at)
         VALUES($1,'recovery',0,$2,'current',to_timestamp($4),coalesce(to_timestamp($4),now()),now()),
               ($1,'fresh',$3,$5,'current',coalesce(to_timestamp($4),now()),now(),now())",
    )
    .bind(a.machine)
    .bind(snapshot.as_str())
    .bind(generation as i32)
    .bind(info.created.map(|c| c as f64))
    .bind(fresh.as_str())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    lease::event(
        app,
        a.machine,
        "registered",
        None,
        None,
        json!({"reset":"snapshots","generation":generation}),
    )
    .await;
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(())
}

/// The adoption health check: the box answers as its account, has
/// passwordless sudo and room to work, and holds no saved credentials.
async fn health(target: &Target) -> Api<transport::Fingerprint> {
    let unreached = |fault| bad(lease::unreached(fault, NO_ANSWER));
    answer(target, boot_wait()).await.map_err(unreached)?;
    let fingerprint = transport::fingerprint(target).await.map_err(unreached)?;
    if let Some(gap) = super::manage::setup_gap(&fingerprint) {
        return Err(bad(gap));
    }
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict(CREDENTIALS));
    }
    // We copy the unmodified snapshot, not this temporary boot. Removing
    // staging here would not remove it from the image.
    if !matches!(transport::no_staging(target).await, Ok(Ran::Exited(0))) {
        return Err(conflict(
            "Choose a snapshot without cached Test files or workspaces.",
        ));
    }
    let free = transport::exec(
        target,
        "df -Pk \"$HOME\" | awk 'NR==2 {print $4}'",
        vec![],
        1024,
        Duration::from_secs(20),
    )
    .await
    .map_err(|_| bad(NO_ANSWER))?;
    if free.outcome != Ran::Exited(0) || free.truncated {
        return Err(bad(NO_ANSWER));
    }
    let kib: u64 = free.stdout.trim().parse().map_err(|_| bad(NO_ANSWER))?;
    if kib < FREE_KIB {
        return Err(bad(DISK));
    }
    Ok(fingerprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_name_a_reason_and_an_operation() {
        assert_eq!(Stop::Unknown("revert").reason(), "unknown");
        assert_eq!(Stop::Unknown("revert").operation(), "revert");
        assert_eq!(Stop::Refused("destroy").reason(), "reset_failed");
        let reasons = [Fault::Client, Fault::Refused, Fault::NoAnswer]
            .map(|fault| Stop::Unreached(fault).reason());
        assert_eq!(reasons, ["no_client", "not_let_in", "no_answer"]);
    }
}
