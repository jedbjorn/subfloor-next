//! Same controlled host and fake tailnet as the rolling handoff. The
//! simulated libvirt actually replaces the guest directory on each revert.
use super::{
    handoff_tests::{borrow, run, turn, wait_for_release},
    *,
};
use std::{fs, path::Path, process::Command};
use tokio::sync::watch;

async fn adopt(app: &App, dir: &Path) -> Uuid {
    assert!(dir.is_absolute());
    assert_eq!(
        Path::new(&std::env::var_os("SF_VIRSH").unwrap()),
        dir.join("virsh")
    );
    let setup = Command::new("python3")
        .current_dir("tests")
        .args([
            "-B",
            "-c",
            r#"
import json, sys, testbox, testbox_repair
from types import SimpleNamespace
from pathlib import Path
folder = Path(sys.argv[1])
testbox.install_libvirt(SimpleNamespace(ROOT=Path.cwd().parent, env={}), folder)
clean = folder / 'libvirt/snapshots/testbox1/clean'
testbox_repair.prepare(clean, folder / 'managed-path')
admin = clean / 'root/.cache/demo'
admin.mkdir(parents=True)
(admin / 'shared').write_bytes(b'keep')
path = folder / 'status.json'
status = json.loads(path.read_text())
status['Peer']['vm'] = dict(status['Peer']['box'], ID='vm', DNSName=testbox.VMBOX + '.')
path.write_text(json.dumps(status))
"#,
        ])
        .arg(dir)
        .status()
        .unwrap();
    assert!(setup.success());
    let machine = sqlx::query_scalar(
        "INSERT INTO dev_machines(name,kind,address,platform)
         VALUES('Managed','tailscale','box2.example.ts.net','linux') RETURNING id",
    )
    .fetch_one(&app.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO machine_maintenance(machine_id) VALUES($1) ON CONFLICT DO NOTHING")
        .bind(machine)
        .execute(&app.db)
        .await
        .unwrap();
    manage::register(
        app,
        machine,
        1,
        manage::Registration {
            reset: "snapshots".into(),
            account: "sf-test".into(),
            vm: Some("testbox1".into()),
            snapshot: Some("clean".into()),
        },
    )
    .await
    .unwrap();
    machine
}

/// Even two simultaneous repair scans must leave one actionable finding
/// and no model turn. The owner can inspect it before attempting a reset.
async fn owner_finding(app: &App, machine: Uuid, reason: &str) {
    tokio::try_join!(repair::poll(app), repair::poll(app)).unwrap();
    let withheld: bool = sqlx::query_scalar(
        "SELECT state='needs_look' AND look->>'reason'=$2 AND NOT look ? 'devops'
            AND NOT EXISTS(SELECT FROM ops_requests WHERE started_by='box' AND machine_id=$1)
            AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)
         FROM test_boxes WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(reason)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(withheld, "{reason}");
    let findings = looks(app).await.unwrap();
    assert_eq!(findings.iter().filter(|r| *r == reason).count(), 1);
}

/// A pre-upgrade cleanup may still be in progress. Its reference keeps
/// the owner item hidden only as long as that run can finish on its own.
async fn historical_cleanup(app: &App, machine: Uuid) {
    let mut tx = app.db.begin().await.unwrap();
    let old: Uuid = sqlx::query_scalar(
        "WITH chat AS (
            INSERT INTO conversations(owner_login,title,role) VALUES('local','Old cleanup','OPS') RETURNING id
         ), job AS (
            INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
            SELECT id,'ask','Old cleanup','running',now(),'','' FROM chat RETURNING id
         ) INSERT INTO ops_requests(request_id,payload_hash,run_id,started_by,machine_id)
           SELECT gen_random_uuid(),sha256('fixture'),id,'box',$1 FROM job RETURNING run_id",
    )
    .bind(machine)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE test_boxes SET look=look || jsonb_build_object('devops',$2::uuid) WHERE machine_id=$1")
        .bind(machine)
        .bind(old)
        .execute(&mut *tx)
        .await
        .unwrap();
    for status in ["queued", "blocked", "running", "complete"] {
        sqlx::query(
            "UPDATE runs SET status=$2,
            resume_at=CASE WHEN $2='blocked' THEN now()+interval '10 minutes' END,
            finished_at=CASE WHEN $2='complete' THEN now() END WHERE id=$1",
        )
        .bind(old)
        .bind(status)
        .execute(&mut *tx)
        .await
        .unwrap();
        let row = rows(&mut *tx, true)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.machine_id == machine)
            .unwrap();
        let active = status != "complete";
        assert_eq!(row.in_hand, active);
        for who in [Viewer::Owner, Viewer::Project(Uuid::new_v4())] {
            let item = view(&row, who);
            assert_eq!(item["devops"] == true, active);
            assert_eq!(item["cleanup_status"].as_str(), active.then_some(status));
            if let Viewer::Project(_) = who {
                assert!(!item.to_string().contains(&old.to_string()));
            }
        }
    }
    tx.rollback().await.unwrap();
}

pub(super) async fn exercise(app: &App, a: Uuid, b: Uuid) {
    let dir = &app.cfg.state;
    let machine = adopt(app, dir).await;
    for name in ["with-creds", "live-state"] {
        vm_snapshots::run(app, machine, vm_snapshots::Verb::Delete, Some(name.into()))
            .await
            .unwrap();
    }
    inventory::refresh(app).await.unwrap();
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    tokio::time::timeout(Duration::from_secs(120), handoff(app, a, b))
        .await
        .unwrap();
    stop.send(true).unwrap();
    agent.await.unwrap();
    owner_finding(app, machine, "reset_failed").await;
    // After explicitly recovering the refusal, lose the next reset's reply.
    let revision = sqlx::query_scalar("SELECT revision FROM test_boxes WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    manage::reset(app, machine, revision, &["needs_look"])
        .await
        .unwrap();
    assert!(
        !looks(app)
            .await
            .unwrap()
            .iter()
            .any(|r| r == "reset_failed")
    );
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let caller = turn(app, b).await;
    borrow(&caller, "Managed").await.unwrap();
    let count = || {
        fs::read_to_string(dir.join("libvirt/calls.log"))
            .unwrap()
            .matches("snapshot-revert")
            .count()
    };
    let before = count();
    fs::write(
        dir.join("libvirt/inject.json"),
        r#"{"snapshot-revert":"unknown"}"#,
    )
    .unwrap();
    assert_eq!(caller.release().await.unwrap()["result"], "needs_look");
    assert_eq!(
        borrow(&turn(app, a).await, "Managed").await.unwrap_err().1,
        lease::NEEDS_LOOK
    );
    stop.send(true).unwrap();
    agent.await.unwrap();
    owner_finding(app, machine, "unknown").await;
    historical_cleanup(app, machine).await;
    assert_eq!(count(), before + 1);
    let recovery = dir.join("libvirt/snapshots/testbox1/clean");
    assert!(recovery.is_dir() && !recovery.join("opt/system").exists());
}

async fn handoff(app: &App, a: Uuid, b: Uuid) {
    let root = app.cfg.state.join("boxes/box2.example.ts.net");
    let home = root.join("home/sf-test");
    let project = super::handoff_tests::project(app, "ManagedCheck").await;
    let caller = turn(app, project).await;
    let id = sqlx::query_scalar("SELECT id FROM dev_machines WHERE name='Managed'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    let offline = app.cfg.state.join("offline/box2.example.ts.net");
    assert!(offline.is_file());
    crate::runner::dev::recovery_tests::verify_saved(app, id, project, caller.run, "test -s input")
        .await
        .unwrap();
    assert!(offline.is_file());
    assert!(!home.join(".config/subfloor-next/dev-machine").exists());

    for cancel in [false, true] {
        let first = turn(app, a).await;
        assert_eq!(borrow(&first, "Managed").await.unwrap()["image"], "fresh");
        run(&first, "echo example > ~/temporary").await;
        assert!(home.join("temporary").is_file());
        let owner = vm_snapshots::run_for(app, id, vm_snapshots::Verb::List, None, Some(first.run)).await.unwrap();
        assert!(owner.contains("Snapshots:"), "{owner}");
        assert!(vm_snapshots::run_for(app, id, vm_snapshots::Verb::List, None, Some(Uuid::nil())).await.is_err());
        if cancel {
            sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
                .bind(first.run)
                .execute(&app.db)
                .await
                .unwrap();
            lease::poke();
            wait_for_release(&first).await;
        } else {
            assert_eq!(first.release().await.unwrap()["result"], "reset");
        }
        let next = turn(app, b).await;
        assert_eq!(borrow(&next, "Managed").await.unwrap()["image"], "fresh");
        run(&next, "test ! -e ~/temporary").await;
        assert_eq!(next.release().await.unwrap()["result"], "reset");
    }
    let missing = turn(app, b)
        .await
        .handle(Request::Take {
            name: Some("Managed".into()),
            platform: None,
            capabilities: vec!["example-tool".into()],
            why: "Example dependency".into(),
            image: None,
            request_key: Uuid::new_v4(),
        })
        .await
        .unwrap_err();
    assert!(missing.1.contains("missing example-tool"), "{}", missing.1);
    let snapshots = app.cfg.state.join("libvirt/snapshots/testbox1");
    assert_eq!(fs::read_dir(snapshots).unwrap().count(), 1);
    let borrower = turn(app, a).await;
    borrow(&borrower, "Managed").await.unwrap();
    fs::write(
        app.cfg.state.join("libvirt/inject.json"),
        r#"{"snapshot-revert":"refuse"}"#,
    )
    .unwrap();
    assert_eq!(
        borrower.release().await.unwrap()["result"],
        "needs_look"
    );
    assert_eq!(
        borrow(&turn(app, b).await, "Managed").await.unwrap_err().1,
        lease::NEEDS_LOOK
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn devops_replaces_a_pool_snapshot_only_after_its_boot_check() {
    let Some((_cluster, app, _)) = super::handoff_tests::fixture(
        "managed_tests::devops_replaces_a_pool_snapshot_only_after_its_boot_check",
    )
    .await
    else {
        return;
    };
    let folder = app.cfg.state.join("libvirt/snapshots/testbox1");
    let machine = adopt(&app, &app.cfg.state).await;
    for old in ["with-creds", "live-state"] {
        let reply = vm_snapshots::run(&app, machine, vm_snapshots::Verb::Delete, Some(old.into()))
            .await
            .unwrap();
        assert!(reply.contains("Deleted"), "{reply}");
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    let list = vm_snapshots::run(&app, machine, vm_snapshots::Verb::List, None)
        .await
        .unwrap();
    assert!(list.contains("clean"), "{list}");
    let working = app.cfg.state.join("boxes/box2.example.ts.net/home/sf-test/example-work");
    fs::write(&working, "example current work").unwrap();
    fs::write(
        app.cfg.state.join("libvirt/inject.json"),
        r#"{"start":"refuse"}"#,
    )
    .unwrap();
    let result = vm_snapshots::run(&app, machine, vm_snapshots::Verb::Replace, None)
        .await
        .unwrap();
    assert!(result.contains("did not pass"), "{result}");
    assert!(folder.join("clean").is_dir());
    assert_eq!(fs::read_to_string(&working).unwrap(), "example current work");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    let result = vm_snapshots::run(&app, machine, vm_snapshots::Verb::Replace, None)
        .await
        .unwrap();
    assert!(result.contains("booted and ran a command"), "{result}");
    assert!(!folder.join("clean").exists());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    let active = snapshot::image(&app, machine, "fresh")
        .await.unwrap().unwrap();
    let inventory = app.cfg.state.join("libvirt/domains.json");
    let mut domains: Value = serde_json::from_slice(&fs::read(&inventory).unwrap()).unwrap();
    for obsolete in ["example-old", "example-older"] {
        fs::create_dir(folder.join(obsolete)).unwrap();
        domains["testbox1"]["snapshots"][obsolete] = json!({"state":"shutoff","created":1});
    }
    fs::write(&inventory, domains.to_string()).unwrap();
    fs::write(app.cfg.state.join("libvirt/inject.json"), r#"{"snapshot-delete":"refuse"}"#).unwrap();
    let refused = vm_snapshots::run(&app, machine, vm_snapshots::Verb::Prune, None).await.unwrap_err();
    assert!(refused.1.contains("fixture refused snapshot-delete"), "{}", refused.1);
    let clear: bool = sqlx::query_scalar("SELECT operation IS NULL FROM test_boxes WHERE machine_id=$1")
        .bind(machine).fetch_one(&app.db).await.unwrap();
    assert!(clear);
    let receipt = vm_snapshots::run(&app, machine, vm_snapshots::Verb::Prune, None)
        .await.unwrap();
    assert!(receipt.contains("removed 2 extra snapshots"), "{receipt}");
    assert!(folder.join(active.as_str()).is_dir());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}
