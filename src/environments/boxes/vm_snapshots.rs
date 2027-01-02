use super::{
    lease, manage,
    snapshot::{self, Vm},
};
use crate::{
    Api, App,
    changes::{About, What},
    conflict,
    runner::{
        boxes::{
            self as transport,
            hypervisor::{Hypervisor, Outcome, Owned, Power, Snapshot},
        },
        remote,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verb {
    List,
    Make,
    Replace,
    Restore,
    Delete,
    Prune,
}

const FAILED: &str = "The VM did not confirm the snapshot operation. List its snapshots before retrying.";
const SHUTDOWN: &str = "The VM did not shut down.";

async fn load(app: &App, machine: Uuid) -> Api<Vm> {
    Vm::load(app, machine)
        .await?
        .ok_or_else(|| conflict("Link this pool box to its VM first."))
}

async fn names(app: &App, vm: &Vm) -> Api<Vec<String>> {
    match vm.change(app, vm.provider.snapshots(&vm.domain)).await {
        Outcome::Done(names) => Ok(names),
        _ => Err(conflict("Could not read the snapshots of this pool VM.")),
    }
}

async fn current(app: &App, vm: &Vm) -> Api<Option<Snapshot>> {
    if let Some(recorded) = snapshot::image(app, vm.machine, "fresh").await? {
        return Ok(Some(recorded));
    }
    Ok(match vm.change(app, vm.provider.current_snapshot(&vm.domain)).await {
        Outcome::Done(snapshot) => Some(snapshot),
        _ => None,
    })
}

#[cfg(test)]
pub(crate) async fn run(app: &App, machine: Uuid, verb: Verb, name: Option<String>) -> Api<String> {
    run_for(app, machine, verb, name, None).await
}

pub(crate) async fn run_for(app: &App, machine: Uuid, verb: Verb, name: Option<String>, run: Option<Uuid>) -> Api<String> {
    let app = app.clone();
    lease::whole(async move {
        let _claim = manage::act_for(&app, machine, run).await?;
        let _use = lease::activity(machine).write_owned().await;
        let vm = load(&app, machine).await?;
        let names = names(&app, &vm).await?;
        if verb == Verb::List {
            let allocation = vm.change(&app, vm.provider.allocated(&vm.domain)).await;
            let info = match allocation {
                Outcome::Done(bytes) => {
                    let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
                    sqlx::query("UPDATE test_boxes SET disk_allocated=$2 WHERE machine_id=$1")
                        .bind(machine)
                        .bind(bytes)
                        .execute(&app.db)
                        .await?;
                    app.changed_in(What::about(About::Machines));
                    format!("VM disks allocate {bytes} bytes, including internal snapshots.")
                }
                _ => "The hypervisor did not report disk allocation.".into(),
            };
            let keeper = if names.is_empty() { None } else { current(&app, &vm).await? };
            let mut list = Vec::new();
            for name in &names {
                let Some(image) = Snapshot::parse(name) else {
                    continue;
                };
                let metadata = vm.change(&app, vm.provider.info(&vm.domain, &image)).await;
                let date = match metadata {
                    Outcome::Done(meta) => {
                        meta.created.map(|t| format!(" · created at Unix time {t}"))
                    }
                    _ => None,
                };
                let mapped = vm.change(&app, async {
                    Outcome::Done(vm.provider.snapshot_bytes(&vm.domain, &image).await)
                }).await;
                let size = match mapped {
                    Outcome::Done(Some(bytes)) => format!("{bytes} bytes of mapped disk data"),
                    _ => "size unavailable".to_owned(),
                };
                let active = if keeper.as_ref() == Some(&image) { " · pool snapshot" } else { "" };
                list.push(format!("{name}{active} · {size}{}", date.unwrap_or_default()));
            }
            let mut receipt = if names.is_empty() {
                format!("This VM has no snapshots. {info}")
            } else {
                format!("Snapshots: {}. {info}", list.join(", "))
            };
            let last_error = sqlx::query_scalar::<_, Option<String>>(
                "SELECT detail->>'message' FROM box_events WHERE machine_id=$1
                 AND kind IN ('snapshot_maintenance_failed','snapshot_maintenance_done')
                 ORDER BY id DESC LIMIT 1",
            ).bind(machine).fetch_optional(&app.db).await?.flatten();
            if let Some(detail) = last_error {
                receipt.push_str(&format!("\nLast snapshot operation failed. {detail}"));
            }
            return Ok(receipt);
        }
        if verb == Verb::Prune {
            if names.len() <= 1 {
                return Ok("There are no extra snapshots on this pool VM.".into());
            }
            let active = current(&app, &vm).await?;
            let keep = active.as_ref().map(Snapshot::as_str).or(name.as_deref())
                .filter(|keep| names.iter().any(|entry| entry == keep))
                .ok_or_else(|| conflict("List the snapshots, then name the one to keep."))?;
            if name.as_deref().is_some_and(|name| name != keep) {
                return Err(conflict("Keep the snapshot in use by the pool."));
            }
            let obsolete: Vec<_> = names.iter()
                .filter(|name| name.as_str() != keep && Snapshot::parse(name).is_some())
                .collect();
            off(&app, &vm).await?;
            sqlx::query("UPDATE test_boxes SET operation=$2 WHERE machine_id=$1")
                .bind(machine)
                .bind(json!({"op":"snapshot-maintenance","stage":"prune","keep":keep,"obsolete":obsolete}))
                .execute(&app.db)
                .await?;
            return resume(&app, machine).await;
        }
        if let Some(name) = name.as_deref() {
            if verb != Verb::Delete || !names.iter().any(|existing| existing == name) {
                return Err(conflict("Choose a listed snapshot for delete."));
            }
            if names.len() > 1 {
                if current(&app, &vm)
                    .await?
                    .is_some_and(|image| image.as_str() == name)
                {
                    return Err(conflict(
                        "Keep the current pool snapshot while removing extra legacy snapshots.",
                    ));
                }
                off(&app, &vm).await?;
                mark(&app, machine, "trim", None, Some(name)).await?;
                return resume(&app, machine).await;
            }
        }
        let old = match names.as_slice() {
            [] if verb == Verb::Make => None,
            [] => return Err(conflict("This VM has no snapshot. Use snapshot make.")),
            [old] if verb != Verb::Make => Some(old),
            [_] => {
                return Err(conflict(
                    "This VM already has a snapshot. Use snapshot replace.",
                ));
            }
            _ => {
                return Err(conflict(
                    "This VM has legacy snapshots. Choose which to keep before replacing it.",
                ));
            }
        };
        if verb == Verb::Restore {
            let image = old
                .and_then(|s| Snapshot::parse(s))
                .ok_or_else(|| conflict(FAILED))?;
            return snapshot::reset(&app, &vm, &image, None)
                .await?
                .map(|()| "Restored the pool VM's snapshot.".into())
                .map_err(|error| conflict(error.message()));
        }

        let new = Owned::fresh(if old.is_some_and(|s| s == "sf-fresh-1") {
            2
        } else {
            1
        });
        let (stage, name) = if verb == Verb::Delete {
            ("delete", None)
        } else {
            ("create", Some(new.as_str()))
        };
        // Finish shutting down before marking the snapshot decision. No snapshot
        // changes occur until this record exists.
        off(&app, &vm).await?;
        mark(&app, machine, stage, name, old.map(String::as_str)).await?;
        resume(&app, machine).await
    })
    .await
}

async fn mark(
    app: &App,
    machine: Uuid,
    stage: &str,
    new: Option<&str>,
    old: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE test_boxes SET operation=$2 WHERE machine_id=$1")
        .bind(machine)
        .bind(json!({"op":"snapshot-maintenance","stage":stage,"new":new,"old":old}))
        .execute(&app.db)
        .await?;
    Ok(())
}

async fn off(app: &App, vm: &Vm) -> Api<()> {
    match vm
        .change(
            app,
            vm.provider.shutdown(&vm.domain, snapshot::SHUTDOWN_WAIT),
        )
        .await
    {
        Outcome::Done(true) => {
            snapshot::power(app, vm.machine, Power::Off).await?;
            Ok(())
        }
        _ => Err(conflict(SHUTDOWN)),
    }
}

async fn step(app: &App, machine: Uuid, stage: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE test_boxes SET operation=jsonb_set(operation,'{stage}',to_jsonb($2::text))
                 WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(stage)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn remove(app: &App, vm: &Vm, name: Option<&str>) -> Api<()> {
    if let Some(name) = name
        && names(app, vm).await?.iter().any(|n| n == name)
    {
        let image = Snapshot::parse(name).ok_or_else(|| conflict(FAILED))?;
        match vm.change(app, vm.provider.delete_listed(&vm.domain, &image)).await {
            Outcome::Done(Ok(())) => {}
            Outcome::Done(Err(detail)) => return Err(conflict(&format!("Snapshot {name}: {detail}"))),
            _ => return Err(conflict(FAILED)),
        }
    }
    Ok(())
}

async fn proves(app: &App, vm: &Vm, new: &Owned) -> Api<bool> {
    if let Err(error) = off(app, vm).await {
        // This step reverts the disk to the new snapshot anyway.
        if vm.change(app, vm.provider.destroy(&vm.domain)).await != Outcome::Done(()) {
            return Err(error);
        }
    }
    if vm
        .change(app, vm.provider.revert(&vm.domain, new.snapshot()))
        .await
        != Outcome::Done(())
        || vm.change(app, vm.provider.start(&vm.domain)).await != Outcome::Done(())
    {
        return Ok(false);
    }
    let target = manage::target(app, vm.machine).await?;
    if vm.answers(&target, snapshot::boot_wait()).await.is_err() {
        return Ok(false);
    }
    let device =
        sqlx::query_as::<_, crate::runner::dev::Machine>("SELECT * FROM dev_machines WHERE id=$1")
            .bind(vm.machine)
            .fetch_one(&app.db)
            .await?;
    if let Some(cmd) = device.approved_box_client(app, &target).await.map_err(|error| {
        conflict(&crate::vault::detect::box_output(&error.to_string()))
    })? {
        let script = if device.platform == "windows" {
            "Write-Output 'example snapshot ready'"
        } else {
            "printf 'example snapshot ready\\n'"
        };
        let Ok(log) = remote::Log::with_keys(&[]) else {
            return Ok(false);
        };
        return Ok(matches!(
            remote::run(
                cmd,
                &device.platform,
                script,
                &log,
                &[],
                tokio::time::sleep(Duration::from_secs(30))
            )
            .await,
            Ok(remote::End::Exited(0))
        ));
    }
    Ok(transport::run(
        &target,
        "printf 'example snapshot ready\\n'",
        4096,
        Duration::from_secs(30),
    )
    .await
    .is_ok_and(|ran| ran.outcome == transport::Outcome::Exited(0)))
}

pub(super) async fn resume(app: &App, machine: Uuid) -> Api<String> {
    let result = finish_operation(app, machine).await;
    if let Err(error) = &result
        && (error.0.is_client_error() || error.0 == axum::http::StatusCode::GATEWAY_TIMEOUT)
    {
        sqlx::query("UPDATE test_boxes SET operation=NULL,revision=revision+1 WHERE machine_id=$1")
            .bind(machine).execute(&app.db).await?;
        let detail = crate::vault::detect::box_output(&error.1);
        lease::event(app, machine, "snapshot_maintenance_failed", None, None, json!({"message":detail})).await;
        app.changed_in(What::about(About::Machines));
        lease::poke();
    } else if result.is_ok() {
        lease::event(app, machine, "snapshot_maintenance_done", None, None, json!({})).await;
    }
    result
}

async fn finish_operation(app: &App, machine: Uuid) -> Api<String> {
    let vm = load(app, machine).await?;
    let marker: Value = sqlx::query_scalar("SELECT operation FROM test_boxes WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await?;
    let old = marker["old"].as_str();
    let new = marker["new"].as_str().and_then(Owned::parse);
    let mut stage = marker["stage"].as_str().unwrap_or_default();
    if stage == "prune" {
        let keep = marker["keep"].as_str().ok_or_else(|| conflict(FAILED))?;
        let existing = names(app, &vm).await?;
        if !existing.iter().any(|name| name == keep) {
            return Err(conflict("The snapshot chosen to keep is missing."));
        }
        off(app, &vm).await?;
        let obsolete = marker["obsolete"].as_array().ok_or_else(|| conflict(FAILED))?;
        for entry in obsolete {
            let Some(name) = entry.as_str().filter(|name| *name != keep && Snapshot::parse(name).is_some()) else {
                continue;
            };
            remove(app, &vm, Some(name)).await?;
            sqlx::query("DELETE FROM box_images WHERE machine_id=$1 AND snapshot=$2")
                .bind(machine).bind(name).execute(&app.db).await?;
        }
        sqlx::query("UPDATE test_boxes SET operation=NULL,revision=revision+1 WHERE machine_id=$1")
            .bind(machine).execute(&app.db).await?;
        app.changed_in(What::about(About::Machines));
        lease::poke();
        return Ok(format!("Kept {keep} and removed {} extra snapshots.", obsolete.len()));
    }
    if stage == "create" {
        let image = new.as_ref().ok_or_else(|| conflict(FAILED))?;
        let existing = names(app, &vm).await?;
        if !existing.iter().any(|name| name == image.as_str()) {
            off(app, &vm).await?;
            match vm.change(app, vm.provider.create(&vm.domain, image)).await {
                Outcome::Done(()) => {}
                Outcome::Refused => {
                    step(app, machine, "rollback").await?;
                    return complete(app, &vm, "rollback", old, new.as_ref()).await;
                }
                Outcome::Unknown => return Err(conflict(FAILED)),
            }
        }
        step(app, machine, "prove").await?;
        stage = "prove";
    }
    if stage == "prove" {
        let image = new.as_ref().ok_or_else(|| conflict(FAILED))?;
        stage = if proves(app, &vm, image).await? {
            "commit"
        } else {
            "rollback"
        };
        step(app, machine, stage).await?;
    }
    complete(app, &vm, stage, old, new.as_ref()).await
}

async fn complete(
    app: &App,
    vm: &Vm,
    stage: &str,
    old: Option<&str>,
    new: Option<&Owned>,
) -> Api<String> {
    if matches!(stage, "commit" | "rollback") {
        match vm.provider.state(&vm.domain).await {
            Outcome::Done(Power::Off) => {}
            Outcome::Done(_) if vm.change(app, vm.provider.destroy(&vm.domain)).await == Outcome::Done(()) => {}
            _ => return Err(conflict(SHUTDOWN)),
        }
        snapshot::power(app, vm.machine, Power::Off).await?;
    } else {
        off(app, vm).await?;
    }
    let machine = vm.machine;
    if stage == "trim" {
        remove(app, vm, old).await?;
        let mut tx = app.db.begin().await?;
        sqlx::query("DELETE FROM box_images WHERE machine_id=$1 AND snapshot=$2")
            .bind(machine)
            .bind(old)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE test_boxes SET operation=NULL,revision=revision+1 WHERE machine_id=$1")
            .bind(machine)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        app.changed_in(What::about(About::Machines));
        lease::poke();
        return Ok("Deleted the extra legacy snapshot.".into());
    }

    if stage == "rollback" {
        remove(app, vm, new.map(Owned::as_str)).await?;
        sqlx::query("UPDATE test_boxes SET operation=NULL WHERE machine_id=$1")
            .bind(machine)
            .execute(&app.db)
            .await?;
        app.changed_in(What::about(About::Machines));
        return Ok("The new snapshot did not pass its boot and command check. The former snapshot, if any, was kept.".into());
    }
    if !matches!(stage, "commit" | "delete") {
        return Err(conflict(FAILED));
    }
    remove(app, vm, old).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM box_images WHERE machine_id=$1")
        .bind(machine)
        .execute(&mut *tx)
        .await?;
    if let Some(new) = new.filter(|_| vm.managed) {
        let generation = Owned::generation(new.as_str(), None).unwrap_or(1) as i32;
        sqlx::query(
            "INSERT INTO box_images(machine_id,kind,gen,snapshot,state,os_checked_at,proven_at)
                     VALUES($1,'fresh',$2,$3,'current',now(),now())",
        )
        .bind(machine)
        .bind(generation)
        .bind(new.as_str())
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE test_boxes SET operation=NULL,revision=revision+1,
         state=CASE WHEN reset='snapshots' AND $2 THEN 'needs_look' ELSE 'idle' END,
         look=CASE WHEN reset='snapshots' AND $2 THEN
             jsonb_build_object('reason','reset_failed','note','Make a new pool snapshot.') END
         WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(stage == "delete")
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(if stage == "delete" {
        "Deleted the VM snapshot."
    } else {
        "Saved a snapshot that booted and ran a command."
    }
    .into())
}
