//! The images of a snapshot box, kept current by the agents that use them.
//! Fresh is the updated system without anything of a project. Ready is Fresh
//! plus one project's dependencies. An agent that updated or installed
//! something saves the box and goes on working. The host checks for
//! private state before capture and proves the new image survives a reset
//! and boot before it replaces the old one.
use super::{
    Caller, lease,
    lease::Claim,
    snapshot::{self, Stop, Vm, guarded},
};
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict,
    runner::boxes::{
        self as transport,
        hypervisor::{Hypervisor, Outcome, Owned, Power, Snapshot},
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

/// A guest that is saved shuts down by itself: longer than for a reset, and
/// never powered off instead.
pub(super) const SHUTDOWN_WAIT: Duration = Duration::from_secs(120);

const KINDS: &str = "Save as fresh or ready.";
const ROLLING: &str = "Only a snapshot box has images to save.";
const FROM_READY: &str =
    "This box started from a Ready image. Release it, then take fresh to update the system.";
pub(super) const NO_READY: &str = "This project has no Ready image yet. Take fresh, install the dependencies, then save it as ready.";
const CREDENTIALS: &str = "Not saved. Remove these saved credentials first.";
const NOT_HELD: &str = "This run does not hold a test box.";

/// The image a lease starts from.
pub(super) struct Start {
    pub snapshot: Snapshot,
    pub kind: &'static str,
    pub base_gen: Option<i32>,
}

/// The project's Ready image when asked for and still there, else Fresh.
pub(super) async fn start(
    app: &App,
    machine: Uuid,
    project: Option<Uuid>,
    ready: bool,
) -> sqlx::Result<Option<Start>> {
    let row = sqlx::query_as::<_, (String, bool, Option<i32>)>(
        "SELECT snapshot,true AS ready,base_gen FROM box_current_ready
         WHERE machine_id=$1 AND project_id=$2 AND $3
         UNION ALL SELECT snapshot,false,gen FROM box_images
         WHERE machine_id=$1 AND kind='fresh' AND state='current'
         ORDER BY ready DESC LIMIT 1",
    )
    .bind(machine)
    .bind(project)
    .bind(ready)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.and_then(|(name, ready, base_gen)| {
        Some(Start {
            snapshot: Snapshot::parse(&name)?,
            kind: if ready { "ready" } else { "fresh" },
            base_gen,
        })
    }))
}

/// Begin to save the box this run holds. The agent asks for the outcome with
/// `saved`: the box restarts, which takes longer than one request may.
pub(super) async fn save(caller: &Caller, image: &str) -> Api<Value> {
    if !matches!(image, "fresh" | "ready") {
        return Err(bad(KINDS));
    }
    let app = &caller.app;
    let (machine, target, _) = caller.holding().await?;
    let claim =
        Claim::take(machine).ok_or_else(|| conflict("The host is already checking this box."))?;
    let _exclusive = lease::activity(machine)
        .try_write_owned()
        .map_err(|_| conflict("Finish the running commands before saving an image."))?;
    type Row = (
        String,
        bool,
        Option<String>,
        bool,
        bool,
        Option<sqlx::types::Json<transport::Fingerprint>>,
    );
    let (name, snapshots, from, uncertain, inputs, before) =
        sqlx::query_as::<_, Row>(&format!(
            "SELECT m.name,b.reset='snapshots',x.image,{},x.checkout OR EXISTS(SELECT FROM test_file_copies c
                WHERE c.machine_id=x.machine_id), x.before
             FROM box_leases x JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=x.machine_id
             WHERE x.machine_id=$1 AND x.run_id=$2 AND x.phase='held' AND x.until>now() AND x.heartbeat_until>now() AND {}",
            lease::UNCERTAIN, lease::LIVE
        ))
        .bind(machine)
        .bind(caller.run)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| conflict(NOT_HELD))?;
    if !snapshots {
        return Err(conflict(ROLLING));
    }
    if image == "fresh" && from.as_deref() == Some("ready") {
        return Err(conflict(FROM_READY));
    }
    if uncertain {
        return Err(conflict(
            "Not saved: a command did not report back. Release the box.",
        ));
    }
    if image == "fresh" && inputs {
        return Err(conflict(
            "Not saved: a shared Fresh image cannot include this project's Test files or checkout. Start from Fresh without staging them.",
        ));
    }
    if lease::tidy(app, machine, &target, Some(caller.project), None)
        .await?
        .is_some()
    {
        return Err(conflict(
            "Not saved: the host could not remove private guest copies.",
        ));
    }
    let fingerprint = transport::fingerprint(&target)
        .await
        .map_err(|fault| conflict(lease::unreached(fault, lease::NO_ANSWER)))?;
    if let Some(gap) = super::manage::setup_gap(&fingerprint) {
        return Err(conflict(gap));
    }
    let found = transport::credentials(&fingerprint);
    if !found.is_empty() {
        let found: Vec<_> = found
            .into_iter()
            .take(20)
            .map(crate::vault::scrub::scrub_owned)
            .collect();
        return Ok(json!({"state":"held","box":name,"message":CREDENTIALS,"credentials":found}));
    }
    let update = if image == "fresh" {
        let refuse = || {
            conflict(
                "Not saved: Fresh requires a verified system update with no private workspace or unexplained guest changes.",
            )
        };
        let baseline = before
            .filter(|_| from.as_deref() == Some("fresh"))
            .ok_or_else(refuse)?;
        Some(
            transport::Update::prove(&target, &baseline, &fingerprint)
                .await
                .ok_or_else(refuse)?,
        )
    } else {
        None
    };
    let marked = sqlx::query(&format!(
        "UPDATE box_leases x SET phase='preparing',saving=$3,saved=NULL
         WHERE x.machine_id=$1 AND x.run_id=$2 AND x.phase='held' AND x.until>now() AND x.heartbeat_until>now() AND EXISTS(SELECT FROM box_pool b WHERE b.machine_id=x.machine_id AND b.live AND NOT b.paused) AND {}",
        lease::LIVE
    ))
    .bind(machine)
    .bind(caller.run)
    .bind(image)
    .execute(&app.db)
    .await?;
    if marked.rows_affected() == 0 {
        return Err(conflict(NOT_HELD));
    }
    app.changed_in(What::about(About::Machines));
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(e) = write(&app, &claim, update.as_ref(), &fingerprint).await {
            eprintln!("Saving a test box image failed: {e}");
        }
    });
    Ok(json!({"state":"saving","box":name}))
}

/// How the save stands: still going, or the held box with its outcome.
pub(super) async fn saved(caller: &Caller) -> Api<Value> {
    let lease = sqlx::query_as::<_, (Uuid, String, Option<String>)>(
        "SELECT l.machine_id,m.name,l.saving FROM box_leases l JOIN dev_machines m ON m.id=l.machine_id
         WHERE l.run_id=$1",
    )
    .bind(caller.run)
    .fetch_optional(&caller.app.db)
    .await?;
    match lease {
        Some((_, name, Some(_))) => Ok(json!({"state":"saving","box":name})),
        Some((machine, _, None)) => caller.held(machine).await,
        None => {
            let failed = sqlx::query_scalar::<_, String>(
                "SELECT kind FROM box_events WHERE run_id=$1 AND kind<>'released' ORDER BY id DESC LIMIT 1",
            )
            .bind(caller.run)
            .fetch_optional(&caller.app.db)
            .await?;
            Err(conflict(match failed.as_deref() {
                Some("reset_stopped") => lease::NEEDS_LOOK,
                _ => NOT_HELD,
            }))
        }
    }
}

async fn write(
    app: &App,
    claim: &Claim,
    update: Option<&transport::Update>,
    before: &transport::Fingerprint,
) -> sqlx::Result<()> {
    let machine = claim.0;
    let Some(w) = lease::work(app, machine, "preparing").await? else {
        return Ok(());
    };
    let kind = if update.is_some() { "fresh" } else { "ready" };
    let written = match Vm::load(app, machine).await? {
        Some(vm) => {
            image(
                app,
                &vm,
                Capture {
                    lease: Some(w.lease),
                    project: w.project,
                    target: &w.target,
                    update,
                    before,
                    tools: &[],
                },
            )
            .await?
        }
        None => Err(Stop::Refused("create")),
    };
    let detail = match written {
        Ok(generation) => json!({"image":kind,"gen":generation}),
        Err(stop) => {
            snapshot::blocked(app, machine, &stop).await?;
            let why = json!({"reason":stop.reason()});
            lease::event(app, machine, "reset_stopped", Some(w.lease), w.run, why).await;
            return lease::finish(app, machine, &w, stop.reason()).await;
        }
    };
    // From now on the box is what was saved.
    sqlx::query(
        "UPDATE box_leases SET phase='held',saving=NULL,saved=$2,
            image=$2->>'image',
            base_gen=CASE WHEN $2->>'image'='fresh' THEN ($2->>'gen')::integer ELSE base_gen END,
            heartbeat_until=now()+make_interval(secs=>$3) WHERE id=$1 AND phase='preparing'",
    )
    .bind(w.lease)
    .bind(&detail)
    .bind(super::rules::HEARTBEAT_SECONDS as f64)
    .execute(&app.db)
    .await?;
    lease::event(app, machine, "image_saved", Some(w.lease), w.run, detail).await;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// A maintenance claim has no project or lease. It can only save an
/// independently verified package update of the clean Fresh image.
pub(super) async fn maintenance(
    app: &App,
    vm: &Vm,
    target: &transport::Target,
    proof: &transport::Update,
    before: &transport::Fingerprint,
    tools: &[String],
) -> sqlx::Result<Result<i32, Stop>> {
    image(
        app,
        vm,
        Capture {
            lease: None,
            project: None,
            target,
            update: Some(proof),
            before,
            tools,
        },
    )
    .await
}

struct Capture<'a> {
    lease: Option<Uuid>,
    project: Option<Uuid>,
    target: &'a transport::Target,
    update: Option<&'a transport::Update>,
    before: &'a transport::Fingerprint,
    tools: &'a [String],
}

/// Shut down, take the snapshot, start again, and only then let the new
/// image replace the current one.
async fn image(app: &App, vm: &Vm, source: Capture<'_>) -> sqlx::Result<Result<i32, Stop>> {
    let Capture {
        lease,
        project,
        target,
        update,
        before,
        tools,
    } = source;
    let p = &vm.provider;
    let ready = update.is_none();
    let project = project.filter(|_| ready);
    if ready && project.is_none() {
        return Ok(Err(Stop::Refused("create")));
    }
    if let Err(stop) = forget(app, vm, "candidate", None, lease).await? {
        return Ok(Err(stop));
    }
    let wait = p.shutdown(&vm.domain, SHUTDOWN_WAIT);
    match guarded(app, vm, "shutdown", None, lease, wait).await? {
        Outcome::Done(true) => {}
        Outcome::Unknown => return Ok(Err(Stop::Unknown("shutdown"))),
        Outcome::Done(false) | Outcome::Refused => return Ok(Err(Stop::Refused("shutdown"))),
    }
    snapshot::power(app, vm.machine, Power::Off).await?;
    let kind = if ready { "ready" } else { "fresh" };
    let Outcome::Done(names) = p.snapshots(&vm.domain).await else {
        return Ok(Err(Stop::Refused("create")));
    };
    // Never a name the VM or the records already know.
    let known = sqlx::query_scalar::<_, i32>(
        "SELECT coalesce(max(gen),0) FROM box_images WHERE machine_id=$1 AND kind=$2
            AND project_id IS NOT DISTINCT FROM $3",
    )
    .bind(vm.machine)
    .bind(kind)
    .bind(project)
    .fetch_one(&app.db)
    .await?;
    let generation = names
        .iter()
        .filter_map(|n| Owned::generation(n, project))
        .max()
        .unwrap_or(0)
        .max(known.unsigned_abs())
        + 1;
    let name = match project {
        Some(project) => Owned::ready(project, generation),
        None => Owned::fresh(generation),
    };
    let generation = generation.cast_signed();
    // Ready's system is as old as the Fresh image under it.
    let id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO box_images(machine_id,kind,project_id,gen,snapshot,state,base_gen,os_checked_at,packs_hash)
         SELECT $1,$2,$3,$4,$5,'candidate',CASE WHEN $2='ready' THEN l.base_gen END,
            CASE WHEN $2='fresh' THEN now() ELSE (SELECT i.os_checked_at FROM box_images i WHERE i.machine_id=$1
                AND i.kind='fresh' AND i.gen=l.base_gen) END,l.pack_layer->>'hash'
         FROM (SELECT 1) hold LEFT JOIN box_leases l ON l.id=$6
         WHERE $6 IS NULL OR l.id IS NOT NULL RETURNING id",
    )
    .bind(vm.machine)
    .bind(kind)
    .bind(project)
    .bind(generation)
    .bind(name.as_str())
    .bind(lease)
    .fetch_one(&app.db)
    .await?;
    let create = p.create(&vm.domain, &name);
    match guarded(app, vm, "create", Some(name.as_str()), lease, create).await? {
        Outcome::Done(()) => {}
        Outcome::Unknown => return Ok(Err(Stop::Unknown("create"))),
        Outcome::Refused => {
            sqlx::query("DELETE FROM box_images WHERE id=$1")
                .bind(id)
                .execute(&app.db)
                .await?;
            return Ok(Err(Stop::Refused("create")));
        }
    }
    if !matches!(p.info(&vm.domain, name.snapshot()).await, Outcome::Done(i) if i.offline && i.internal)
    {
        return Ok(Err(Stop::Refused("create")));
    }
    // Prove the snapshot, not the disk we captured it from. Never promote
    // a candidate that cannot be restored or loses tools across a boot.
    if let Err(stop) = snapshot::reset(app, vm, name.snapshot(), lease).await? {
        return Ok(Err(stop));
    }
    if let Err(stop) = snapshot::boot(app, vm, target, lease).await? {
        return Ok(Err(stop));
    }
    let after = match transport::fingerprint(target).await {
        Ok(fp) => fp,
        Err(fault) => return Ok(Err(Stop::Unreached(fault))),
    };
    if let Some(update) = update
        && (before.get("pkg") != after.get("pkg") || !update.verified(target).await)
    {
        return Ok(Err(Stop::Refused("verify")));
    }
    if super::manage::setup_gap(&after).is_some()
        || !transport::credentials(&after).is_empty()
        || before.get("os") != after.get("os")
        || !matches!(
            transport::no_staging(target).await,
            Ok(transport::Outcome::Exited(0))
        )
    {
        return Ok(Err(Stop::Refused("verify")));
    }
    for tool in tools {
        if !super::repair::verified(target, tool).await {
            return Ok(Err(Stop::Refused("verify")));
        }
    }
    if let Err(stop) = forget(app, vm, "previous", Some((kind, project)), lease).await? {
        return Ok(Err(stop));
    }
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "UPDATE box_images SET state='previous' WHERE machine_id=$1 AND kind=$2
            AND project_id IS NOT DISTINCT FROM $3 AND state='current'",
    )
    .bind(vm.machine)
    .bind(kind)
    .bind(project)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE box_images SET state='current',proven_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Ok(generation))
}

/// Remove images this server made and no longer needs. One the VM will not
/// delete only costs disk space. Never the adopted snapshot: it has no
/// server-made name.
async fn forget(
    app: &App,
    vm: &Vm,
    state: &str,
    of: Option<(&str, Option<Uuid>)>,
    lease: Option<Uuid>,
) -> sqlx::Result<Result<(), Stop>> {
    let old = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id,snapshot FROM box_images WHERE machine_id=$1 AND state=$2
            AND ($3::text IS NULL OR kind=$3 AND project_id IS NOT DISTINCT FROM $4)",
    )
    .bind(vm.machine)
    .bind(state)
    .bind(of.map(|o| o.0))
    .bind(of.and_then(|o| o.1))
    .fetch_all(&app.db)
    .await?;
    for (id, name) in old {
        let Some(owned) = Owned::parse(&name) else {
            continue;
        };
        let delete = vm.provider.delete(&vm.domain, &owned);
        match guarded(app, vm, "delete", Some(&name), lease, delete).await? {
            Outcome::Done(()) => {}
            Outcome::Refused => eprintln!("A test box kept its unused image {name}."),
            Outcome::Unknown => return Ok(Err(Stop::Unknown("delete"))),
        }
        sqlx::query("DELETE FROM box_images WHERE id=$1")
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    Ok(Ok(()))
}

/// The owner's way back when a Fresh image turned out bad: the one before it
/// becomes current again.
pub(super) async fn previous(app: &App, machine: Uuid) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let swap = |from: &'static str, to: &'static str| {
        sqlx::query(
            "UPDATE box_images SET state=$3 WHERE machine_id=$1 AND kind='fresh' AND state=$2
                AND proven_at IS NOT NULL",
        )
        .bind(machine)
        .bind(from)
        .bind(to)
    };
    swap("current", "candidate").execute(&mut *tx).await?;
    if swap("previous", "current")
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(conflict("There is no earlier Fresh image."));
    }
    swap("candidate", "previous").execute(&mut *tx).await?;
    tx.commit().await?;
    lease::event(app, machine, "owner_previous", None, None, json!({})).await;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// What the agent reads with a snapshot box: what is on it, how old it is and
/// how to leave it better.
pub(super) fn notes(ready: bool, hours: Option<i64>, behind: bool) -> Vec<String> {
    let age = match hours {
        None => String::new(),
        Some(h) if h < 48 => format!(" Its system was last updated {h} hours ago."),
        Some(h) => format!(" Its system was last updated {} days ago.", h / 24),
    };
    let mut notes = if ready {
        vec![
            format!("Snapshot box on this project's Ready image: the system with the project's dependencies, no credentials. It is reset when you release it.{age}"),
            "If a dependency is missing or outdated, install it and save the box as ready again. To test an install from zero, take fresh.".into(),
        ]
    } else {
        vec![
            format!("Snapshot box on its Fresh image: the OS, no project dependencies, no credentials. It is reset when you release it.{age}"),
            "Leave it better for the next run. If the system is out of date, update it and save it as fresh before you install anything. Once this project's dependencies are in, save it as ready.".into(),
        ]
    };
    if behind {
        notes.push("The Fresh image is newer than this Ready one. When you have time, build Ready again from fresh.".into());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_say_what_is_on_the_box_and_how_old_it_is() {
        let fresh = notes(false, Some(3), false);
        assert!(fresh[0].contains("Fresh image") && fresh[0].ends_with("updated 3 hours ago."));
        assert!(fresh[1].contains("save it as fresh") && fresh.len() == 2);
        let ready = notes(true, Some(24 * 20), true);
        assert!(ready[0].contains("Ready image") && ready[0].ends_with("updated 20 days ago."));
        assert!(ready[1].contains("take fresh") && ready[2].contains("newer"));
        assert!(notes(false, None, false)[0].ends_with("when you release it."));
    }
}
