//! Run the packaged installer, paired protocol, Linux setup check and saved
//! verification on the controlled guest from the host handoff fixture.
use super::{Machine, Remote, Verification, Work, boxes, catalog, enroll};
use crate::{
    App,
    runner::{Keep, git},
};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};
use uuid::Uuid;

pub(crate) async fn exercise(
    app: &App,
    id: Uuid,
    project: Uuid,
    run: Uuid,
    root: &Path,
) -> Result<()> {
    let machine = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let state = &app.cfg.state;
    assert_eq!(root, state.join("boxes/box.example.ts.net"));
    assert!(machine.runner.is_empty() && machine.target(state)?.is_none());
    let check = machine.checking(&app.db).await.unwrap().unwrap();
    let target = boxes::exclusion::reserved(id).unwrap().1;
    assert!(crate::runner::boxes::probe(&target, "basic").await.is_ok());
    assert_eq!(machine.inspect(state).await["runner"], false);
    let _guest = machine
        .prepare_tagged_probe(app, Some(&check), Some(project), Work::Request)
        .await?;
    let observed = machine.inspect(state).await;
    assert_eq!(observed["runner"], true, "{observed}");
    let command = "shellcheck input";
    let (remote, checkout, tree) = saved(app, machine.clone(), project, run, command).await?;
    let lock = fs::File::open(root.join("home/sf-test/.config/subfloor-next/runner.lock"))?;
    lock.try_lock()?;
    let busy = machine.free_runner(state, true).await.expect_err("the runner slot was held");
    assert!(busy.is::<super::MachineBusy>(), "{busy}");
    let target = machine.preflight(state).await?;
    let reply = machine.call(state, target.as_ref(), serde_json::json!({
        "protocol": 1, "operation": "verify", "machine": id, "packs": ["linux"],
    }), &[]).await?;
    assert!(super::MachineBusy::check(&reply).unwrap_err().is::<super::MachineBusy>());
    drop(lock);
    let linux = catalog().iter().find(|pack| pack.id == "linux").unwrap();
    let version = machine
        .test_setup(state, linux, "", &observed["runner_version"])
        .await?
        .0
        .unwrap();
    assert!(version.starts_with("git version "));
    assert_eq!(
        fs::read_to_string(root.join("home/sf-test/.config/subfloor-next/dev-machine"))?.trim(),
        id.to_string()
    );
    // Restore the exact packaged alpha.25/alpha.26 runner when the local
    // history contains it. Those servers did not pin tagged installations.
    // Shallow checkouts and source archives exercise a private pin instead.
    let binary = root.join("home/sf-test/.config/subfloor-next/bin/subfloor-dev-runner");
    let pin = state.join("runner-pins").join(id.to_string());
    let digest = format!("{:x}", Sha256::digest(enroll::RUNNER));
    assert_eq!(fs::read_to_string(&pin)?, digest);
    let old = Command::new("git")
        .args([
            "--no-lazy-fetch",
            "cat-file",
            "blob",
            "8cf3b075cc4e96a9d7d0274eec5555890c29f93e",
        ])
        .output()?;
    if old.status.success() {
        assert_eq!(
            format!("{:x}", Sha256::digest(&old.stdout)),
            "fe040f9ec9686467a1a298d206dd7424ec2ffd03eb8fd2f13940a062aeafd895"
        );
        fs::remove_file(&pin)?;
        fs::write(&binary, old.stdout)?;
    } else {
        let previous = b"previous server bundle";
        fs::write(&pin, format!("{:x}", Sha256::digest(previous)))?;
        fs::write(&binary, previous)?;
    }

    // Neither a detached check nor a local edit is permission to replace
    // the runner. A refusal must leave the previous pin alone, too.
    let before = fs::read(&binary)?;
    let before_pin = fs::read_to_string(&pin).ok();
    let running = fs::File::open(root.join("home/sf-test/.config/subfloor-next/runner.lock"))?;
    running.try_lock()?;
    let blocked = machine
        .prepare_tagged_probe(app, Some(&check), Some(project), Work::Request)
        .await
        .err()
        .expect("replaced a busy runner");
    assert_eq!(blocked.to_string(), "The paired runner is busy.");
    assert_eq!(fs::read(&binary)?, before);
    drop(running);
    fs::write(&binary, b"private changes")?;
    let blocked = machine
        .prepare_tagged_probe(app, Some(&check), Some(project), Work::Request)
        .await
        .err()
        .expect("replaced a changed runner");
    assert_eq!(blocked.to_string(), super::STALE_INSTALL);
    assert_eq!(fs::read(&binary)?, b"private changes");
    assert_eq!(fs::read_to_string(&pin).ok(), before_pin);
    fs::write(&binary, before)?;
    drop(check);

    // Use the ordinary build's saved settings. The checkout first fails
    // because shellcheck is absent. Only the guest package stub supplies it.
    assert!(Command::new("python3").current_dir("tests")
        .args(["-B","-c","from pathlib import Path; import sys, testbox_repair; testbox_repair.prepare(Path(sys.argv[1]))"])
        .arg(root).status()?.success());
    fs::write(root.join("fake-state/auto"), "")?;
    let result = remote
        .verify(
            &checkout,
            &tree,
            command,
            &["linux".into()],
            Verification::Reviewed,
            &Keep::loose(false),
        )
        .await?;
    assert!(result.passed && result.code == Some(0));
    assert_eq!(fs::read(&binary)?, enroll::RUNNER);
    assert_eq!(fs::read_to_string(&pin)?, digest);
    let upgraded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM box_events WHERE machine_id=$1 AND kind='runner_setup'
         AND detail->>'machine'=$2 AND detail @> '{\"verified\":true,\"replaced\":true}'",
    )
    .bind(id)
    .bind(id.to_string())
    .fetch_one(&app.db)
    .await?;
    assert_eq!(upgraded, 1);
    assert_eq!(
        fs::read_to_string(root.join("fake-state/installs"))?,
        "installed\n"
    );
    assert_eq!(checkout.snapshot().await?, tree);

    // A direct Build retains its candidate while the paired account has a
    // running check. The same verification goes on after the slot is free.
    {
        use tokio::time::{Duration, timeout};
        let direct = Remote { step: None, ..remote.clone() };
        let lock = fs::File::open(root.join("home/sf-test/.config/subfloor-next/runner.lock"))?;
        lock.try_lock()?;
        let packs = ["linux".to_owned()];
        let keep = Keep::loose(false);
        let work = direct.verify(&checkout, &tree, "true", &packs, Verification::Direct, &keep);
        tokio::pin!(work);
        assert!(timeout(Duration::from_secs(3), &mut work).await.is_err());
        let waiting = sqlx::query_scalar::<_, bool>("SELECT machine_wait_since IS NOT NULL FROM runs WHERE id=$1")
            .bind(run).fetch_one(&app.db).await?;
        assert!(waiting);
        drop(lock);
        app.changed();
        let checked = timeout(Duration::from_secs(12), work).await??;
        assert!(checked.passed);
        assert_eq!(checkout.snapshot().await?, tree);
        let waiting = sqlx::query_scalar::<_, bool>("SELECT machine_wait_since IS NOT NULL FROM runs WHERE id=$1")
            .bind(run).fetch_one(&app.db).await?;
        assert!(!waiting);
    }

    // Invalidate a real check during its maintenance window. The machine
    // repair may finish, but no second project operation can be dispatched.
    let working = root.join("fake-state/working");
    fs::remove_file(root.join("fake-state/auto"))?;
    let packs = ["linux".to_string()];
    let keep = Keep::loose(false);
    for case in ["candidate", "grant", "settings", "cancel"] {
        fs::remove_file(root.join("fakebin/shellcheck"))?;
        let verify = remote.verify(
            &checkout,
            &tree,
            command,
            &packs,
            Verification::Reviewed,
            &keep,
        );
        let change = async {
            use tokio::time::{Duration, sleep, timeout};
            timeout(Duration::from_secs(30), async {
                while !working.exists() {
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .expect("installer did not start");
            match case {
                "candidate" => fs::write(checkout.path.join("input"), "different").unwrap(),
                "settings" => {
                    sqlx::query("UPDATE project_environments SET revision=revision+1 WHERE project_id=$1 AND machine_id=$2")
                        .bind(project).bind(id).execute(&app.db).await.unwrap();
                }
                "grant" => {
                    sqlx::query(
                        "UPDATE members SET grant_id=gen_random_uuid() WHERE project_id=$1",
                    )
                    .bind(project)
                    .execute(&app.db)
                    .await
                    .unwrap();
                }
                "cancel" => {
                    sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
                        .bind(run)
                        .execute(&app.db)
                        .await
                        .unwrap();
                }
                _ => unreachable!(),
            }
            fs::remove_file(&working).unwrap();
        };
        let (result, ()) = tokio::join!(verify, change);
        assert!(result.is_err(), "replayed after {case} changed");
        assert!(root.join("fakebin/shellcheck").exists());
        fs::write(checkout.path.join("input"), "sample")?;
        assert_eq!(
            fs::read_to_string(root.join("fake-state/executions"))?,
            "executed\n"
        );
    }
    let retries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM box_events WHERE machine_id=$1
            AND kind='check_retry' AND run_id=$2 AND detail->>'tree'=$3",
    )
    .bind(id)
    .bind(run)
    .bind(&tree)
    .fetch_one(&app.db)
    .await?;
    assert_eq!(retries, 1);
    Ok(())
}

async fn saved(
    app: &App,
    machine: Machine,
    project: Uuid,
    run: Uuid,
    command: &str,
) -> Result<(Remote, git::Checkout, String)> {
    let id = machine.id;
    let (path, name): (String, String) = sqlx::query_as(
        "SELECT p.path,m.name FROM projects p CROSS JOIN dev_machines m WHERE p.id=$1 AND m.id=$2",
    )
    .bind(project)
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    sqlx::query(
        "INSERT INTO project_environments(project_id,machine_id,verify,packs)
        VALUES($1,$2,$3,ARRAY['linux']) ON CONFLICT(project_id,machine_id) DO NOTHING",
    )
    .bind(project)
    .bind(id)
    .bind(command)
    .execute(&app.db)
    .await?;
    sqlx::query("UPDATE projects SET dev=$4,machine_id=$2,verify=$3 WHERE id=$1")
        .bind(project)
        .bind(id)
        .bind(command)
        .bind(&name)
        .execute(&app.db)
        .await?;
    sqlx::query(
        "UPDATE runs SET machine_id=$2,dev=$5,verify=$3,packs=ARRAY['linux'],
        environment_revision=(SELECT environment_revision FROM projects WHERE id=$4) WHERE id=$1",
    )
    .bind(run)
    .bind(id)
    .bind(command)
    .bind(project)
    .bind(&name)
    .execute(&app.db)
    .await?;
    let path = std::path::PathBuf::from(path);
    fs::write(path.join("input"), "sample")?;
    let checkout = git::Checkout {
        base: git::query(&path, &["rev-parse", "HEAD"]).await?,
        path,
    };
    let tree = checkout.snapshot().await?;
    let remote = Remote {
        app: app.clone(),
        machine,
        project,
        run,
        acceptance: false,
        step: Some(run),
        revit_year: String::new(),
    };
    Ok((remote, checkout, tree))
}

pub(crate) async fn failed_repair(
    app: &App,
    id: Uuid,
    project: Uuid,
    run: Uuid,
    root: &Path,
) -> Result<()> {
    use crate::runner::checks::Stop;

    let machine = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let command = "shellcheck input";
    let (remote, checkout, tree) = saved(app, machine, project, run, command).await?;
    let state = root.join("fake-state");
    let executions = fs::read_to_string(state.join("executions"))?;
    let installs = fs::read_to_string(state.join("installs"))?;
    fs::remove_file(root.join("fakebin/shellcheck"))?;
    fs::write(state.join("auto"), "")?;
    // The newly installed tool runs, but it produces the same failure.
    fs::write(state.join("fail"), "")?;
    let error = remote
        .verify(
            &checkout,
            &tree,
            command,
            &["linux".into()],
            Verification::Reviewed,
            &Keep::loose(false),
        )
        .await
        .err()
        .expect("the check should still fail after repair");
    assert!(matches!(Stop::reason(&error), Some(Stop::Unavailable(127))));
    assert!(Stop::output(&error).contains("shellcheck: not found"));
    assert_eq!(
        fs::read_to_string(state.join("installs"))?,
        installs + "installed\n"
    );
    assert_eq!(
        fs::read_to_string(state.join("executions"))?,
        executions + "executed\n"
    );
    Ok(())
}

pub(crate) async fn verify_saved(
    app: &App,
    id: Uuid,
    project: Uuid,
    run: Uuid,
    command: &str,
) -> Result<()> {
    let machine = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let (remote, checkout, tree) = saved(app, machine, project, run, command).await?;
    let result = remote
        .verify(
            &checkout,
            &tree,
            command,
            &["linux".into()],
            Verification::Reviewed,
            &Keep::loose(false),
        )
        .await?;
    assert!(result.passed && result.code == Some(0));
    Ok(())
}

pub(crate) async fn verify_base(app: &App, id: Uuid, project: Uuid, run: Uuid) -> Result<()> {
    use crate::runner::{Job, Outcome, before};

    let machine = sqlx::query_as::<_, Machine>("SELECT * FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let command = "shellcheck input";
    let (remote, checkout, tree) = saved(app, machine, project, run, command).await?;
    let job = Job {
        remote: Some(remote),
        packs: vec!["linux".into()],
        ..Job::bare(
            (Path::new(""), Path::new("")),
            "sprint",
            &Default::default(),
            String::new(),
        )
    };
    let candidate = Outcome {
        base: checkout.base.clone(),
        tree,
        ..Outcome::default()
    };
    before(&job, &checkout, &candidate, command, 1, crate::full::WHOLE / 3).await?;
    Ok(())
}
