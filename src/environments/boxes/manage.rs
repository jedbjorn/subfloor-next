//! The owner's actions on test boxes, shared by the owner's routes and by
//! server DevOps. Callers establish that the owner asked; these apply the box
//! rules. Every name that reaches a hypervisor was picked from its live list
//! or recorded at adoption, and every address and account comes from the
//! owner's records.
use super::{exclusion, lease, snapshot};
use crate::{
    Api, App, bad, conflict,
    runner::boxes::{
        self as transport, Target,
        hypervisor::{Hypervisor, Outcome, Power as State, Provider},
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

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

/// Mark a registered tailnet machine as a test box: rolling after a first
/// census, or snapshots by adopting a snapshot picked from the live list.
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
    let registered =
        sqlx::query_scalar::<_, String>("SELECT reset FROM test_boxes WHERE machine_id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    // A snapshot box keeps its images until the owner stops using it.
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
                    address,
                    account: reg.account,
                    domain: &vm,
                    snapshot: &picked,
                };
                snapshot::adopt(&app, adoption).await
            })
            .await;
        }
        _ => return Err(bad("Choose snapshots or rolling.")),
    }
    let status = transport::status()
        .await
        .map_err(|_| bad("Check Tailscale on the server."))?;
    transport::device(&status, &address).map_err(bad)?;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    // The first census proves the SSH rule and account work, and that the
    // box holds no saved credentials, before any agent can take it.
    let target = Target {
        address,
        account: reg.account.clone(),
    };
    let fingerprint = transport::fingerprint(&target)
        .await
        .map_err(|fault| bad(lease::unreached(fault, snapshot::NO_ANSWER)))?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict(snapshot::CREDENTIALS));
    }
    let saved = sqlx::query(
        "INSERT INTO test_boxes(machine_id,reset,account,reference,os,checked_at) VALUES($1,$2,$3,$4,$5,now())
         ON CONFLICT (machine_id) DO UPDATE SET reset=$2,account=$3,reference=$4,os=$5,checked_at=now(),
            revision=test_boxes.revision+1
         WHERE NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1) AND test_boxes.state='idle'",
    )
    .bind(id)
    .bind(&reg.reset)
    .bind(&reg.account)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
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

/// Stop using a machine as a test box. Only the records go: the VM and
/// every snapshot on it stay as they are.
pub(crate) async fn retire(app: &App, id: Uuid, revision: i64) -> Api<()> {
    sqlx::query("SELECT id FROM dev_machines WHERE id=$1 AND revision=$2")
        .bind(id)
        .bind(revision)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict("The machine changed. Refresh the server inventory."))?;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    let removed = sqlx::query(
        "DELETE FROM test_boxes b WHERE machine_id=$1 AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
            AND NOT EXISTS(SELECT FROM box_queue q WHERE q.machine_id=b.machine_id)",
    )
    .bind(id)
    .execute(&app.db)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(conflict("Release the box and clear its queue first."));
    }
    app.changed();
    Ok(())
}

/// Accept a rolling box that needs a look as it is now, after a census
/// proves it answers and holds no saved credentials.
pub(crate) async fn accept(app: &App, id: Uuid, revision: i64) -> Api<()> {
    let (account, address, reset) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT b.account,m.address,b.reset FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    if reset == "snapshots" {
        return Err(conflict("Use Reset now for a snapshot box."));
    }
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    let fingerprint = transport::fingerprint(&Target { address, account })
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict(snapshot::CREDENTIALS));
    }
    sqlx::query(
        "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
            cleanup=jsonb_build_object('result','accepted','at',extract(epoch FROM now())::bigint)
         WHERE machine_id=$1 AND revision=$2 AND state='needs_look'",
    )
    .bind(id)
    .bind(revision)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
    .execute(&app.db)
    .await?;
    lease::event(app, id, "accepted", None, None, json!({})).await;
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
    let (account, address, reset, credentials, reference, leased) =
        sqlx::query_as::<_, (String, String, String, bool, Option<Value>, bool)>(
            "SELECT b.account,m.address,b.reset,jsonb_array_length(coalesce(b.look->'credentials','[]'))>0,b.reference,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
             FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
             WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict(STALE))?;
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
    Ok((Target { address, account }, reference))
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
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    let (target, _) = left(app, id, revision).await?;
    if !qualifies(app, id).await? {
        return Err(conflict("The test box is offline."));
    }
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
            _ => (
                "lost",
                None,
                lease::unreached(ran.fault(), lease::NO_ANSWER).to_owned(),
            ),
        },
        Err(_) => ("refused", None, lease::NO_CLIENT.to_owned()),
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
                crate::environments::broker::finish(&app, record, "stopped", None).await;
            });
        }
    }
}

/// Compare a rolling box that needs a look with how it was before its last
/// run. With nothing left it is idle again; otherwise say what is.
pub(crate) async fn recheck(app: &App, id: Uuid, revision: i64) -> Api<Vec<String>> {
    let (account, address, reset, reference) =
        sqlx::query_as::<_, (String, String, String, Option<Value>)>(
            "SELECT b.account,m.address,b.reset,b.reference FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
             WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict(STALE))?;
    if reset == "snapshots" {
        return Err(conflict("Reset a snapshot box to its Fresh image instead."));
    }
    let Some(before) = reference.and_then(|r| serde_json::from_value(r).ok()) else {
        return Err(conflict(
            "The host has no earlier picture of this box to compare with. Accept it as it is once it is clean.",
        ));
    };
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    let after = transport::fingerprint(&Target { address, account })
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    let scrub = |lines: Vec<String>| -> Vec<String> {
        lines
            .into_iter()
            .map(crate::vault::scrub::scrub_owned)
            .collect()
    };
    let residue = scrub(transport::diff(&before, &after));
    let credentials = scrub(transport::credentials(&after));
    let clean = residue.is_empty() && credentials.is_empty();
    if clean {
        sqlx::query(
            "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
                cleanup=jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint)
             WHERE machine_id=$1 AND revision=$2 AND state='needs_look'",
        )
        .bind(id)
        .bind(revision)
        .bind(json!(after))
        .bind(json!(after.get("os")))
        .execute(&app.db)
        .await?;
        lease::event(app, id, "cleaned", None, None, json!({})).await;
    } else {
        // What is there now replaces what the last look found.
        let reason = if credentials.is_empty() {
            "changes"
        } else {
            "credentials"
        };
        sqlx::query(
            "UPDATE test_boxes SET look=look||jsonb_build_object('reason',$3::text,'residue',$4::jsonb,'more',$5::int,'credentials',$6::jsonb)
             WHERE machine_id=$1 AND revision=$2 AND state='needs_look'",
        )
        .bind(id)
        .bind(revision)
        .bind(reason)
        .bind(json!(residue.iter().take(100).collect::<Vec<_>>()))
        .bind(residue.len().saturating_sub(100) as i32)
        .bind(json!(credentials.iter().take(20).collect::<Vec<_>>()))
        .execute(&app.db)
        .await?;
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
async fn unheld(app: &App, id: Uuid, revision: i64, states: &[&str]) -> Api<(String, String)> {
    let row = sqlx::query_as::<_, (String, String, String, String, bool)>(
        "SELECT b.reset,b.state,b.account,m.address,
            EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
         FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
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
    if row.4 {
        return Err(conflict(LEASED));
    }
    if !states.contains(&row.1.as_str()) {
        return Err(conflict(STALE));
    }
    Ok((row.2, row.3))
}

/// DevOps never touches a machine the tailnet tags as production, even one
/// adopted before the tag changed. Ok(online) when it still qualifies.
pub(crate) async fn qualifies(app: &App, id: Uuid) -> Api<bool> {
    let address = sqlx::query_scalar::<_, String>("SELECT address FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict(STALE))?;
    let status = transport::status()
        .await
        .map_err(|_| conflict("Check Tailscale on the server."))?;
    transport::tagged(&status, &address).map_err(conflict)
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
    unheld(app, id, revision, states).await?;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    {
        let _gate = exclusion::gate().await;
        if exclusion::checking(id) {
            return Err(conflict(snapshot::CHECKING));
        }
    }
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
    unheld(app, id, revision, &["idle"]).await?;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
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
    let (account, address) = unheld(app, id, revision, &["idle", "needs_look"]).await?;
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    {
        let _gate = exclusion::gate().await;
        if exclusion::checking(id) {
            return Err(conflict(snapshot::CHECKING));
        }
    }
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
    match snapshot::boot(app, &vm, &Target { address, account }, None).await? {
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
    let (reset, account, address, power, leased) =
        sqlx::query_as::<_, (String, String, String, Option<String>, bool)>(
            "SELECT b.reset,b.account,m.address,b.power,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
             FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id WHERE b.machine_id=$1",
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
    let _claim = lease::Claim::take(id).ok_or_else(|| conflict(BUSY))?;
    let fingerprint = transport::fingerprint(&Target { address, account })
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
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
