//! Same controlled host and fake tailnet as the rolling handoff. The
//! simulated libvirt actually replaces the guest directory on each revert.
use super::{
    handoff_tests::{borrow, borrow_with, run, turn, wait_for_release},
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

async fn save(caller: &Caller, image: &str) {
    let mut changes = caller.app.events.subscribe();
    let mut reply = caller
        .handle(Request::Save {
            image: image.into(),
        })
        .await
        .unwrap();
    while reply["state"] == "saving" {
        let _ = changes.recv().await;
        reply = caller.handle(Request::Saved).await.unwrap();
    }
    assert_eq!(reply["saved"]["image"], image, "{reply}");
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

// The rolling fixture has already had a loan, unlike initial setup.
async fn missing_picture(app: &App, project: Uuid) {
    let (machine, revision) = sqlx::query_as::<_, (Uuid, i64)>(
        "UPDATE test_boxes SET state='needs_look',look='{\"reason\":\"changes\"}',reference=NULL,
            revision=revision+1 WHERE reset='rolling' AND live RETURNING machine_id,revision",
    )
    .fetch_one(&app.db)
    .await
    .unwrap();
    let refusal = manage::recheck_for_admin(app, machine, revision, project)
        .await
        .unwrap_err();
    assert!(refusal.1.contains("DevOps") && refusal.1.contains("owner"));
    let place = app
        .cfg
        .state
        .join("boxes/box.example.ts.net/home/sf-test/.env");
    fs::write(&place, "fixture only").unwrap();
    let left = manage::recheck_for_ops(app, machine, revision)
        .await
        .unwrap();
    assert!(
        left.iter()
            .any(|line| line.contains(".env") && line.contains("owner"))
    );
    let blocked: bool = sqlx::query_scalar(
        "SELECT state='needs_look' AND reference IS NULL FROM test_boxes WHERE machine_id=$1",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(blocked);
    fs::remove_file(place).unwrap();
    let revision = sqlx::query_scalar("SELECT revision FROM test_boxes WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert!(
        manage::recheck_for_ops(app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    let ready: bool = sqlx::query_scalar(
        "SELECT state='idle' AND reference IS NOT NULL FROM test_boxes WHERE machine_id=$1",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(ready);
    println!(
        "✓ Only the owner or DevOps can replace a missing picture, never with a saved sign-in"
    );
}

pub(super) async fn exercise(app: &App, a: Uuid, b: Uuid) {
    let dir = &app.cfg.state;
    missing_picture(app, a).await;
    let machine = adopt(app, dir).await;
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
    assert_eq!(caller.release(None).await.unwrap()["result"], "needs_look");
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

async fn refused_fresh(caller: &Caller) -> String {
    caller
        .handle(Request::Save {
            image: "fresh".into(),
        })
        .await
        .unwrap_err()
        .1
}

async fn handoff(app: &App, a: Uuid, b: Uuid) {
    let root = app.cfg.state.join("boxes/box2.example.ts.net");
    let home = root.join("home/sf-test");
    // A missing prerequisite before the first loan must be installed on
    // Fresh and independently verified after the host resets the guest.
    let first = turn(app, a).await;
    borrow_with(&first, "Managed", vec!["shellcheck".into()])
        .await
        .unwrap();
    run(&first, "shellcheck --version && touch ~/temporary").await;
    assert_eq!(first.release(None).await.unwrap()["result"], "reset");
    // A managed dev target is off when idle. Pairing and the actual
    // saved check need the same booted, exclusively held guest.
    let project = super::handoff_tests::project(app, "ManagedCheck").await;
    let caller = turn(app, project).await;
    let id = sqlx::query_scalar("SELECT id FROM dev_machines WHERE name='Managed'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    let offline = app.cfg.state.join("offline/box2.example.ts.net");
    assert!(offline.is_file());
    crate::runner::dev::recovery_tests::verify_saved(app, id, project, caller.run)
        .await
        .unwrap();
    assert!(offline.is_file());
    assert!(!home.join(".config/subfloor-next/dev-machine").exists());

    let maintainer = turn(app, b).await;
    borrow(&maintainer, "Managed").await.unwrap();
    run(&maintainer, "test ! -e ~/temporary && shellcheck --version").await;
    assert_eq!(
        fs::read_to_string(root.join("fake-state/installs")).unwrap(),
        "installed\n"
    );
    run(&maintainer, r#""$SF_BOX_ROOT/fakebin/pacman" -S system"#).await;
    // A real update alongside project data must not bless the entire disk.
    // An owned file with modified contents isn't a verified update either.
    let calls = app.cfg.state.join("libvirt/calls.log");
    // The server looks at the power of its VMs all the time.
    let changes = || {
        let calls = fs::read_to_string(&calls).unwrap();
        calls.matches('\n').count() - calls.matches("domstate").count()
    };
    let before = changes();
    for path in [
        "root/.cache/demo/input",
        "srv/test-db",
        "opt/private",
        "var/lib/pacman/local/system-1/project-db",
        "opt/system",
    ] {
        run(
            &maintainer,
            &format!(r#"echo private > "$SF_BOX_ROOT/{path}""#),
        )
        .await;
        assert!(refused_fresh(&maintainer).await.contains("Fresh"));
        fs::remove_file(root.join(path)).unwrap();
    }
    assert_eq!(changes(), before);
    fs::write(root.join("opt/system"), "updated 1\n").unwrap();
    save(&maintainer, "fresh").await;
    assert_eq!(fs::read(root.join("opt/system")).unwrap(), b"updated 1\n");
    assert_eq!(maintainer.release(None).await.unwrap()["result"], "reset");
    for cancel in [false, true] {
        let first = turn(app, a).await;
        let image = if cancel { "ready" } else { "fresh" };
        assert_eq!(borrow(&first, "Managed").await.unwrap()["image"], image);
        assert!(!root.join("srv/test-db").exists() && !root.join("opt/private").exists());
        assert!(!root.join("root/.cache/demo/input").exists());
        assert_eq!(
            fs::read(root.join("root/.cache/demo/shared")).unwrap(),
            b"keep"
        );
        assert_eq!(fs::read(root.join("opt/system")).unwrap(), b"updated 1\n");
        if !cancel {
            run(&first, r#"test -f "$SF_TEST_FILES/input" && touch private"#).await;
            assert!(refused_fresh(&first).await.contains("Test files"));
            save(&first, "ready").await;
        }
        assert!(home.join("private").is_file());
        assert!(!home.join(".cache/subfloor/test-files").exists());
        fs::write(home.join("temporary"), b"run only").unwrap();
        if cancel {
            sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
                .bind(first.run)
                .execute(&app.db)
                .await
                .unwrap();
            lease::poke();
            wait_for_release(&first).await;
        } else {
            assert_eq!(first.release(None).await.unwrap()["result"], "reset");
        }
        assert!(!home.join("private").exists() && !home.join("temporary").exists());
        let next = turn(app, b).await;
        assert_eq!(borrow(&next, "Managed").await.unwrap()["image"], "fresh");
        run(
            &next,
            r#"test ! -e private && test ! -e temporary && test -f "$SF_BOX_ROOT/opt/system""#,
        )
        .await;
        if cancel {
            run(&next, r#""$SF_BOX_ROOT/fakebin/pacman" -S system"#).await;
            save(&next, "fresh").await;
        }
        assert_eq!(next.release(None).await.unwrap()["result"], "reset");
    }
    // A project-only executable is absent from Fresh. The host still
    // resets the guest, and does not boot the same image on each tick.
    let waiting = turn(app, b).await;
    let key = Uuid::new_v4();
    waiting
        .handle(Request::Take {
            name: Some("Managed".into()),
            platform: None,
            capabilities: vec!["mytool".into()],
            minutes: 30,
            why: "Custom dependency".into(),
            image: Some("fresh".into()),
            request_key: key,
        })
        .await
        .unwrap();
    super::handoff_tests::wait_status(&waiting, "blocked").await;
    let reset: bool = sqlx::query_scalar(
        "SELECT b.power='off' AND b.state='idle' AND b.cleanup->>'result'='reset'
            AND g.image_id IS NOT NULL AND NOT EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id)
         FROM box_queue q JOIN box_capability_gaps g ON g.queue_id=q.id
         JOIN test_boxes b ON b.machine_id=g.machine_id WHERE q.run_id=$1",
    ).bind(waiting.run).fetch_one(&app.db).await.unwrap();
    assert!(reset);
    sqlx::query("UPDATE box_capability_gaps SET recheck_at=now() WHERE queue_id=(SELECT id FROM box_queue WHERE run_id=$1)")
        .bind(waiting.run)
        .execute(&app.db)
        .await
        .unwrap();
    // A's Ready image is now stale: it must not roll back the latest fix.
    let borrower = turn(app, a).await;
    assert_eq!(
        borrow(&borrower, "Managed").await.unwrap()["image"],
        "fresh"
    );
    waiting.cancel(key).await.unwrap();
    assert!(looks(app).await.unwrap().is_empty());
    run(
        &borrower,
        r#"test ! -e private && test "$(cat "$SF_BOX_ROOT/opt/system")" = "updated 2""#,
    )
    .await;
    fs::write(
        app.cfg.state.join("libvirt/inject.json"),
        r#"{"snapshot-revert":"refuse"}"#,
    )
    .unwrap();
    assert_eq!(
        borrower.release(None).await.unwrap()["result"],
        "needs_look"
    );
    assert_eq!(
        borrow(&turn(app, b).await, "Managed").await.unwrap_err().1,
        lease::NEEDS_LOOK
    );
}
