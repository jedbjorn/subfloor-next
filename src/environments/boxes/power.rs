//! A test machine that is a VM of this server runs while it is used and is
//! shut down within 15 minutes after. Whoever needs it starts it, under the
//! claim that hands it out. This covers only machines in the pool whose VM is
//! known: no other computer, and no other VM on this server.
use super::{
    exclusion, lease, manage,
    snapshot::{self, SHUTDOWN_WAIT, Stop, Vm, boot_wait},
};
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict,
    runner::boxes::{
        self as transport, Outcome as Ran, Target,
        hypervisor::{Domain, Hypervisor, Outcome, Power, Provider},
    },
};
use serde_json::json;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// Unused for this long, a VM is shut down. The look (30 s) and the shutdown
/// itself (2 min) fit in what is left of 15 minutes. The test suites shorten it.
fn idle() -> Duration {
    let seconds = std::env::var("SF_BOX_IDLE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok());
    Duration::from_secs(seconds.unwrap_or(12 * 60))
}
/// How often the server looks at its VMs.
pub(super) fn every() -> Duration {
    (idle() / 4).min(Duration::from_secs(30))
}
/// Between two looks at the free memory.
pub(super) fn pause() -> Duration {
    boot_wait().min(Duration::from_secs(60))
}
/// How long a check waits for memory before it says so.
pub(super) const PATIENCE: Duration = Duration::from_secs(15 * 60);

pub(super) fn spawn_pass(app: &App) {
    static PASS: Semaphore = Semaphore::const_new(1);
    let app = app.clone();
    tokio::spawn(async move {
        // A hypervisor that hangs holds this look, not the leases.
        let Ok(_one) = PASS.try_acquire() else { return };
        if let Err(e) = pass(&app).await {
            eprintln!("Test box power unavailable: {e}");
        }
    });
}

#[derive(sqlx::FromRow)]
struct Seen {
    machine_id: Uuid,
    revision: i64,
    managed: bool,
    power: Option<String>,
    held: bool,
    /// The host asks a machine it could not repair again and again. That is
    /// no use of it.
    blocked: bool,
    paused: bool,
    /// It did not start: try again, hourly or once it shows up. One that is
    /// online and was tried like that waits its hour.
    retry: bool,
}

async fn pass(app: &App) -> sqlx::Result<()> {
    find(app).await?;
    let boxes = sqlx::query_as::<_, Seen>(
        "SELECT machine_id,b.revision,b.reset='snapshots' AS managed,b.power,p.paused,
            b.operation IS NOT NULL OR EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id) AS held,
            coalesce(b.look->>'repair'='blocked',false) AS blocked,
            coalesce(NOT p.paused AND b.state='needs_look' AND b.look->>'operation'='start'
                AND b.look->>'reason'<>'unknown'
                AND (b.online AND b.power='running' AND b.reset='rolling'
                    AND NOT coalesce((b.look->>'tried_online')::boolean,false)
                    OR (b.look->>'at')::bigint<=extract(epoch FROM now())-3600),false) AS retry
         FROM test_boxes b JOIN box_pool p USING(machine_id) WHERE b.live AND b.domain IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for seen in boxes {
        let machine = seen.machine_id;
        let Some(vm) = Vm::load(app, machine).await? else {
            continue;
        };
        let Outcome::Done(now) = vm.provider.state(&vm.domain).await else {
            continue;
        };
        let used =
            seen.held || exclusion::checking(machine) || (lease::busy(machine) && !seen.blocked);
        // An unconfirmed reset keeps its "unknown" until someone resolves it.
        // A machine that is off the pause list gets its full time again.
        let (after, due) = sqlx::query_as::<_, (String, bool)>(
            "UPDATE test_boxes SET power=CASE WHEN $3 AND power='starting'
                    OR power='unknown' AND state='needs_look' THEN power ELSE $2 END,
                used_at=CASE WHEN $3 OR $5 OR ($2='running' AND power IS DISTINCT FROM 'running'
                                         AND power IS DISTINCT FROM 'unknown')
                             THEN now() ELSE used_at END
             WHERE machine_id=$1
             RETURNING power,$2='running' AND online AND used_at<=now()-make_interval(secs=>$4)",
        )
        .bind(machine)
        .bind(now.as_str())
        .bind(used)
        .bind(idle().as_secs_f64())
        .bind(seen.paused)
        .fetch_one(&app.db)
        .await?;
        if seen.power.as_deref() != Some(&after) {
            app.changed_in(What::about(About::Machines));
        }
        let app = app.clone();
        if seen.retry {
            tokio::spawn(async move {
                let tried = if seen.managed {
                    // Its next loan starts it from the image.
                    manage::reset(&app, machine, seen.revision, &["needs_look"]).await
                } else {
                    retry(&app, machine).await
                };
                if let Err(e) = tried {
                    eprintln!("A test box still does not start: {}", e.1);
                }
            });
        } else if due {
            tokio::spawn(async move {
                if let Err(e) = stop(&app, machine).await {
                    eprintln!("Could not shut down an idle test box: {}", e.1);
                }
            });
        }
    }
    Ok(())
}

/// Shut one idle VM down, under the claim every loan and check needs. A loan
/// that came first keeps its machine; one that comes now waits and starts it.
/// Only while this very machine is online: a guest installed anew in the same
/// VM is another machine. The guest is asked, never cut off or suspended.
/// As the host's own work it forgives no refusal (`lease::forgiven`).
async fn stop(app: &App, machine: Uuid) -> Api<()> {
    let Ok(_claim) = manage::reserve(app, machine).await else {
        return Ok(());
    };
    let still: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND live AND online
            AND operation IS NULL AND used_at<=now()-make_interval(secs=>$2))",
    )
    .bind(machine)
    .bind(idle().as_secs_f64())
    .fetch_one(&app.db)
    .await?;
    let Some(vm) = Vm::load(app, machine)
        .await?
        .filter(|vm| still && !vm.paused)
    else {
        return Ok(());
    };
    let asked = vm.provider.shutdown(&vm.domain, SHUTDOWN_WAIT);
    if vm.change(app, asked).await == Outcome::Done(true) {
        snapshot::power(app, machine, Power::Off).await?;
        lease::event(app, machine, "idle_stop", None, None, json!({})).await;
    } else {
        // Ask again after the same time.
        sqlx::query("UPDATE test_boxes SET used_at=now() WHERE machine_id=$1")
            .bind(machine)
            .execute(&app.db)
            .await?;
    }
    Ok(())
}

/// A machine that did not start and now answers is fine again.
async fn retry(app: &App, machine: Uuid) -> Api<()> {
    let Ok(_claim) = manage::reserve(app, machine).await else {
        return Ok(());
    };
    let target = manage::target(app, machine).await?;
    let Some(vm) = Vm::load(app, machine).await? else {
        return Ok(());
    };
    let well = match wake(app, machine, &target).await? {
        Ok(true) => true,
        Ok(false) => vm.answers(&target, Duration::from_secs(20)).await.is_ok(),
        Err(stop) => {
            eprintln!("A test box still does not start: {}", stop.message());
            false
        }
    };
    let up = !well && online(&target).await;
    sqlx::query(
        "UPDATE test_boxes SET state=CASE WHEN $2 THEN 'idle' ELSE state END,
            look=CASE WHEN NOT $2 THEN look||jsonb_build_object('at',extract(epoch FROM now())::bigint,
                'tried_online',$3::boolean) END,
            revision=revision+$2::int
         WHERE machine_id=$1 AND state='needs_look' AND look->>'operation'='start'",
    )
    .bind(machine)
    .bind(well)
    .bind(up)
    .execute(&app.db)
    .await?;
    if well {
        lease::forgiven(&mut *app.db.acquire().await?, machine).await?;
        app.changed_in(What::about(About::Machines));
        lease::poke();
    }
    Ok(())
}

async fn online(target: &Target) -> bool {
    transport::status()
        .await
        .is_ok_and(|status| transport::authorize(&status, target) == Ok(true))
}

/// Start the machine if its VM is off and wait until it answers. The caller
/// holds its claim or check. True when it was not up yet. Left as it is: a
/// machine without a known VM, a paused one, and one with images, which is
/// started from its image.
pub(crate) async fn wake(
    app: &App,
    machine: Uuid,
    target: &Target,
) -> sqlx::Result<Result<bool, Stop>> {
    let Some(vm) = restartable(app, machine).await? else {
        return Ok(Ok(false));
    };
    let up = match vm.provider.state(&vm.domain).await {
        Outcome::Done(Power::Off) => {
            let booted = snapshot::boot(app, &vm, target, None).await?;
            booted.map(|()| true)
        }
        _ if online(target).await => Ok(false),
        Outcome::Done(Power::Running) => vm.answers(target, boot_wait()).await.map(|()| true),
        _ => Err(Stop::Refused("start")),
    };
    if up.is_ok() {
        // What releases left behind while it was off.
        for project in &vm.to_clear {
            if transport::clear(target, *project).await.is_ok() {
                sqlx::query(
                    "UPDATE test_boxes SET to_clear=array_remove(to_clear,$2) WHERE machine_id=$1",
                )
                .bind(machine)
                .bind(project)
                .execute(&app.db)
                .await?;
            }
        }
    }
    Ok(up)
}

/// The VM of a machine the server may shut down and start again: one of its
/// own that has no images and is not paused.
pub(super) async fn restartable(app: &App, machine: Uuid) -> sqlx::Result<Option<Vm>> {
    let vm = Vm::load(app, machine).await?;
    Ok(vm.filter(|vm| !vm.managed && !vm.paused))
}

/// For a person or an agent who asked for one look at the machine.
pub(super) async fn up(app: &App, machine: Uuid, target: &Target) -> Api<()> {
    wake(app, machine, target)
        .await?
        .map(drop)
        .map_err(|stop| conflict(stop.message()))
}

/// For a check that needs this very machine: it waits here for memory, as a
/// loan does in the queue.
pub(crate) async fn ready(app: &App, machine: Uuid, target: &Target) -> anyhow::Result<bool> {
    let until = Instant::now() + PATIENCE;
    loop {
        match wake(app, machine, target).await? {
            Ok(started) => return Ok(started),
            Err(Stop::Memory) if Instant::now() < until => tokio::time::sleep(pause()).await,
            Err(stop) => {
                failed(app, machine, &stop).await?;
                anyhow::bail!("{}", stop.message());
            }
        }
    }
}

/// The machine did not start: others are used meanwhile. Missing memory is no
/// fault of it. Anything else withholds it until a later try works.
pub(super) async fn failed(app: &App, machine: Uuid, stop: &Stop) -> sqlx::Result<()> {
    if matches!(stop, Stop::Unreached(..)) {
        return Ok(());
    }
    if !matches!(stop, Stop::Memory) {
        return snapshot::blocked(app, machine, stop).await;
    }
    sqlx::query(
        "UPDATE test_boxes SET start_after=now()+make_interval(secs=>$2) WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(pause().as_secs_f64())
    .execute(&app.db)
    .await?;
    Ok(())
}

/// Whether nothing but missing memory keeps the machine from starting now.
pub(super) async fn short(app: &App, machine: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND state='idle' AND start_after>now())",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
}

pub(super) async fn starting(app: &App, machine: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE test_boxes SET power='starting',used_at=now() WHERE machine_id=$1")
        .bind(machine)
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

// ---------- Which VM a machine is ----------

/// The machine ID a Linux guest reads: the UUID its VM has here.
async fn says(target: &Target) -> Option<Uuid> {
    const READ: &str = "sudo -n cat \"${SF_BOX_ROOT:-}/sys/class/dmi/id/product_uuid\"";
    let ran = transport::exec(target, READ, vec![], 1024, Duration::from_secs(20))
        .await
        .ok()?;
    (ran.outcome == Ran::Exited(0)).then(|| Uuid::parse_str(ran.stdout.trim()).ok())?
}

/// Link machines in the pool to the VM they are: a running one with exactly
/// the ID the guest reads. Asked when a machine appears and then hourly. The
/// owner can pick the VM of any other.
async fn find(app: &App) -> sqlx::Result<()> {
    #[derive(sqlx::FromRow)]
    struct Unlinked {
        machine_id: Uuid,
        #[sqlx(flatten)]
        target: Target,
    }
    let Some(provider) = Provider::for_box(crate::environments::HERE) else {
        return Ok(());
    };
    let open = sqlx::query_as::<_, Unlinked>(
        "UPDATE test_boxes b SET vm_checked=now() FROM dev_machines d
         WHERE d.id=b.machine_id AND b.live AND b.online AND b.platform='linux'
            AND b.domain IS NULL AND b.operation IS NULL AND b.vm_checked<=now()-interval '1 hour'
         RETURNING b.machine_id,b.peer_id,b.account,d.address",
    )
    .fetch_all(&app.db)
    .await?;
    let mut found: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for machine in open {
        if let Some(uuid) = says(&machine.target).await {
            found.entry(uuid).or_default().push(machine.machine_id);
        }
    }
    for (uuid, machines) in found {
        // Two machines with one ID are copies: neither is certain.
        let ([machine], Some(id)) = (&machines[..], Domain::parse(&uuid.to_string())) else {
            continue;
        };
        if let Outcome::Done(facts) = provider.facts(&id).await
            && facts.uuid == uuid
            && provider.state(&facts.name).await == Outcome::Done(Power::Running)
        {
            let vm = Some((&facts.name, uuid));
            link(app, *machine, vm, Power::Running, "server").await?;
        }
    }
    Ok(())
}

/// Save which VM a machine is, or that it is none. The guest of a VM that was
/// installed anew takes it over from the machine it was before.
async fn link(
    app: &App,
    machine: Uuid,
    vm: Option<(&Domain, Uuid)>,
    power: Power,
    by: &str,
) -> sqlx::Result<bool> {
    let name = vm.map(|(domain, _)| domain.as_str());
    let mut tx = app.db.begin().await?;
    if power == Power::Running && by != "devops" {
        sqlx::query(
            "UPDATE test_boxes b SET domain=NULL,hypervisor_id=NULL,domain_uuid=NULL,power=NULL
             WHERE domain=$2 AND machine_id<>$1 AND reset='rolling' AND NOT online AND operation IS NULL
                AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
        )
        .bind(machine)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    }
    let linked = sqlx::query(
        "UPDATE test_boxes SET domain=$2,domain_uuid=$3,used_at=now(),
            hypervisor_id=CASE WHEN $2 IS NOT NULL THEN $4 END,
            power=CASE WHEN $2 IS NOT NULL THEN $5 END,
            vm_checked=CASE WHEN $2 IS NULL THEN 'infinity' ELSE vm_checked END
         WHERE machine_id=$1 AND reset='rolling' AND live AND operation IS NULL
            AND NOT EXISTS(SELECT FROM test_boxes o WHERE o.machine_id<>$1
                AND (o.domain=$2 OR o.operation->>'domain'=$2))",
    )
    .bind(machine)
    .bind(name)
    .bind(vm.map(|(_, uuid)| uuid))
    .bind(crate::environments::HERE)
    .bind(power.as_str())
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if linked {
        tx.commit().await?;
        let detail = json!({"vm":name,"by":by});
        lease::event(app, machine, "vm_linked", None, None, detail).await;
        app.changed_in(What::about(About::Machines));
        lease::poke();
    }
    Ok(linked)
}

/// The owner says which VM this machine is. An empty name takes it back.
pub(crate) async fn choose(app: &App, machine: Uuid, name: &str, operated: bool) -> Api<()> {
    let _claim = manage::act(app, machine).await?;
    if name.is_empty() {
        return match link(app, machine, None, Power::Off, "owner").await? {
            true => Ok(()),
            false => Err(conflict(snapshot::REREGISTER)),
        };
    }
    let provider =
        Provider::for_box(crate::environments::HERE).ok_or_else(|| conflict(snapshot::NO_VMS))?;
    let domain = snapshot::picked_domain(&provider, name).await?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE domain=$2 AND machine_id<>$1
            AND ($3 OR reset<>'rolling' OR online))",
    )
    .bind(machine)
    .bind(domain.as_str())
    .bind(operated)
    .fetch_one(&app.db)
    .await?;
    if taken {
        return Err(conflict(snapshot::DOMAIN_TAKEN));
    }
    let target = manage::target(app, machine).await?;
    let (Outcome::Done(mut power), Outcome::Done(facts)) =
        (provider.state(&domain).await, provider.facts(&domain).await)
    else {
        return Err(conflict(snapshot::NO_VMS));
    };
    let reached = online(&target).await;
    if reached != (power == Power::Running) {
        return Err(bad(if reached {
            "This machine is online and that VM is off. Pick another VM."
        } else {
            "This machine is offline and that VM is on. Pick another VM."
        }));
    }
    if !operated && reached
        && manage::shared_route(app, machine).await.is_ok()
        && says(&target).await.is_some_and(|uuid| uuid != facts.uuid)
    {
        return Err(bad("This machine is not that VM. Pick another VM."));
    }
    if operated {
        let started = !reached && power == Power::Off;
        if started {
            let named = transport::status().await.ok().is_some_and(|status| {
                transport::binding(&status, &target.address, target.peer_id.as_deref())
                    .is_ok_and(|peer| ["HostName", "DNSName"].into_iter()
                        .filter_map(|field| peer[field].as_str())
                        .any(|host| host.trim_end_matches('.').split('.').next()
                            .is_some_and(|label| label.eq_ignore_ascii_case(facts.name.as_str()))))
            });
            let linked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND domain_uuid=$2)"
            ).bind(machine).bind(facts.uuid).fetch_one(&app.db).await?;
            if !named && !linked {
                return Err(conflict("The offline box does not match the VM name or a verified link."));
            }
            if provider.start(&domain).await != Outcome::Done(()) {
                return Err(conflict("The candidate VM did not start."));
            }
            power = Power::Running;
        }
        let device = sqlx::query_as::<_, crate::runner::dev::Machine>(
            "SELECT * FROM dev_machines WHERE id=$1",
        ).bind(machine).fetch_one(&app.db).await?;
        let identity = if started {
            tokio::time::timeout(boot_wait(), async {
                loop {
                    if let Some(identity) = guest_uuid(app, &device, &target).await {
                        return identity;
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }).await.ok()
        } else {
            guest_uuid(app, &device, &target).await
        };
        if started && provider.shutdown(&domain, SHUTDOWN_WAIT).await == Outcome::Done(true) {
            power = Power::Off;
        }
        if identity != Some(facts.uuid) {
            return Err(conflict("The guest did not report this VM's UUID. DevOps can link it after verifying the connection."));
        }
    }
    if !link(app, machine, Some((&domain, facts.uuid)), power, if operated { "devops" } else { "owner" }).await? {
        return Err(conflict(snapshot::DOMAIN_TAKEN));
    }
    Ok(())
}

async fn guest_uuid(app: &App, device: &crate::runner::dev::Machine, target: &Target) -> Option<Uuid> {
    use crate::runner::remote;
    let cmd = device.approved_box_client(app, target).await.ok()?;
    let Some(cmd) = cmd else {
        return if device.platform == "linux" { says(target).await } else { None };
    };
    let script = match device.platform.as_str() {
        "windows" => "(Get-CimInstance Win32_ComputerSystemProduct).UUID",
        "macos" => r#"ioreg -rd1 -c IOPlatformExpertDevice | awk -F '"' '/IOPlatformUUID/ {print $4}'"#,
        _ => "cat /sys/class/dmi/id/product_uuid",
    };
    let log = remote::Log::with_keys(&[]).ok()?;
    if remote::run(cmd, &device.platform, script, &log, &[], tokio::time::sleep(Duration::from_secs(20))).await.ok()?
        != remote::End::Exited(0)
    { return None; }
    log.window(None, 1024).ok()?.text.lines().find_map(|line| Uuid::parse_str(line.trim()).ok())
}

#[cfg(test)]
#[path = "power_tests.rs"]
mod tests;
