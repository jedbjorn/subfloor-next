//! Exercise the real lease driver and file transport against a controlled
//! guest directory. No harness, actual tailnet or hypervisor is needed.
use super::*;
use crate::{Config, connections::Access, runner, test_db::Cluster, test_files};
use clap::Parser;
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, sync::Arc};
use tokio::sync::{broadcast, watch};

// As in the enrollment tests, isolate the transport override in a child
// process: changing the environment of the whole test runner isn't safe.
pub(super) async fn fixture(test: &str) -> Option<(Cluster, App, Uuid)> {
    let Some(dir) = std::env::var_os("SF_HANDOFF_FIXTURE") else {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("tailscale");
        fs::copy("tests/testbox_transport.py", &script).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let status = Command::new("python3")
            .current_dir("tests")
            .args([
                "-B",
                "-c",
                "import testbox, sys; testbox.make_box(sys.argv[1])",
            ])
            .arg(tmp.path().join("boxes/box.example.ts.net"))
            .status()
            .unwrap();
        assert!(status.success());
        fs::write(tmp.path().join("status.json"), json!({"BackendState":"Running",
            "Self":{"ID":"host"},"Peer":{"box":{"ID":"box","OS":"linux","DNSName":"box.example.ts.net.","Tags":["tag:sf-test"],"Online":true}}
        }).to_string()).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &if test.contains("::") {
                    format!("environments::boxes::{test}")
                } else {
                    format!("environments::boxes::handoff_tests::{test}")
                },
                "--nocapture",
            ])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("TMPDIR", std::env::temp_dir())
            .env("SF_HANDOFF_FIXTURE", tmp.path())
            .env("SF_VIRSH", tmp.path().join("virsh"))
            .env("SF_BOX_BOOT_SECONDS", "15")
            .env("SF_TAILSCALE", script)
            .status()
            .unwrap();
        assert!(status.success());
        return None;
    };
    let dir = Path::new(&dir);
    assert_eq!(
        Path::new(&std::env::var_os("SF_TAILSCALE").unwrap()),
        dir.join("tailscale")
    );
    let Some(cluster) = Cluster::start() else {
        eprintln!("handoff test skipped: PostgreSQL server tools are not installed");
        return None;
    };
    runner::process::configure_disk(dir);
    fs::create_dir(dir.join("runner-scratch")).unwrap();
    let app = App {
        cfg: Arc::new(Config::parse_from([
            "subfloord",
            "--state",
            dir.to_str().unwrap(),
        ])),
        db: cluster.pool("postgres").await,
        events: broadcast::channel(4).0,
        input: Arc::default(),
        permissions: watch::channel(()).0,
        markdown: Arc::default(),
        access: Arc::new(std::sync::RwLock::new(Access {
            owner: LOCAL.into(),
            host: None,
            port: None,
            operators: false,
        })),
        harness: Arc::default(),
    };
    sqlx::migrate!().run(&app.db).await.unwrap();
    let machine: Uuid = sqlx::query_scalar(
        "INSERT INTO dev_machines(name,kind,address,platform)
         VALUES('Pool','tailscale','box.example.ts.net','linux') RETURNING id",
    )
    .fetch_one(&app.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO machine_maintenance(machine_id) VALUES($1) ON CONFLICT DO NOTHING")
        .bind(machine)
        .execute(&app.db)
        .await
        .unwrap();
    inventory::refresh(&app).await.unwrap();
    Some((cluster, app, machine))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_command_waiters() {
    let Some((_cluster, app, machine)) = fixture("idle_command_waiters").await else {
        return;
    };
    let project = project(&app, "Waiting").await;
    let operator = turn(&app, project).await;
    let borrower = turn(&app, project).await;
    let target =
        sqlx::query_as::<_, runner::dev::Machine>("SELECT * FROM dev_machines WHERE id=$1")
            .bind(machine)
            .fetch_one(&app.db)
            .await
            .unwrap();
    let revision = sqlx::query_scalar("SELECT revision FROM test_boxes WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let command = tokio::spawn(async move {
        manage::command(&operator.app, machine, revision, operator.run, "Pool",
            r#"touch "$SF_BOX_ROOT/started" && timeout 20 sh -c 'until test -e "$SF_BOX_ROOT/done"; do sleep .1; done'"#)
            .await.unwrap().how
    });
    tokio::time::timeout(Duration::from_secs(60), async {
        while !root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("command never reached the guest");
    assert!(looks(&app).await.unwrap().is_empty());
    let key = Uuid::new_v4();
    let queued = borrower.handle(request(key)).await.unwrap();
    assert_eq!(queued["state"], "waiting");
    assert_eq!(queued["position"], 1);
    let check = target.wait_for_check(&app, None, || async { Ok(()) });
    tokio::pin!(check);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut check)
            .await
            .is_err()
    );
    fs::write(root.join("done"), "").unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(60), command)
            .await
            .expect("command did not finish")
            .unwrap(),
        "Done."
    );
    let guard = tokio::time::timeout(Duration::from_secs(60), check)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    drop(guard);
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    wait_status(&borrower, "held").await;
    assert_eq!(
        borrower.handle(request(key)).await.unwrap()["state"],
        "held"
    );
    release(&borrower).await;
    stop.send(true).unwrap();
    agent.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_never_lent() {
    let Some((_cluster, app, machine)) = fixture("windows_never_lent").await else {
        return;
    };
    let path = app.cfg.state.join("status.json");
    let mut peers: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    peers["Peer"]["box"]["OS"] = json!("windows");
    fs::write(&path, serde_json::to_vec(&peers).unwrap()).unwrap();
    sqlx::query("UPDATE dev_machines SET platform='windows' WHERE id=$1")
        .bind(machine)
        .execute(&app.db)
        .await
        .unwrap();
    inventory::refresh(&app).await.unwrap();
    let project = project(&app, "Windows").await;
    let ask = |name: Option<&str>, platform: Option<&str>, request_key| Request::Take {
        name: name.map(Into::into),
        platform: platform.map(Into::into),
        capabilities: vec![],
        minutes: 30,
        why: "Check".into(),
        image: None,
        request_key,
    };
    let wants = [(None, None), (None, Some("windows")), (Some("Pool"), None)];
    // Requests from before, when such a box was still offered.
    let mut waiting = Vec::new();
    for (name, platform) in wants {
        let (caller, key) = (turn(&app, project).await, Uuid::new_v4());
        sqlx::query(
            "INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,
                request_key,seen_until,platform,capabilities,grant_id,environment_revision)
             SELECT $1,0,'run',$2,$3,'local','DEV','Check',30,$4,now(),$5,'{}',m.grant_id,p.environment_revision
             FROM projects p JOIN members m ON m.project_id=p.id WHERE p.id=$3",
        )
        .bind(name.map(|_| machine))
        .bind(caller.run)
        .bind(project)
        .bind(key)
        .bind(platform)
        .execute(&app.db)
        .await
        .unwrap();
        waiting.push((caller, key));
    }
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    for ((caller, key), (name, platform)) in waiting.iter().zip(wants).skip(1) {
        wait_status(caller, "cancelled").await;
        let said = caller.handle(ask(name, platform, *key)).await.unwrap_err();
        assert_eq!(said.1, lease::NOT_LENT);
    }
    // A Linux machine can still come and meet the first one.
    wait_status(&waiting[0].0, "waiting").await;
    for (name, platform) in wants {
        let caller = turn(&app, project).await;
        let said = caller
            .handle(ask(name, platform, Uuid::new_v4()))
            .await
            .unwrap_err();
        let wanted = if name.is_some() {
            manage::UNCONNECTED
        } else {
            lease::NOT_LENT
        };
        assert_eq!(said.1, wanted);
    }
    let release: Uuid = sqlx::query_scalar(
        "INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step,started_at,grant_id)
         SELECT $1,'local','fixture','',true,'fixture','running','test',now(),grant_id FROM members
         WHERE project_id=$1 RETURNING id",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await
    .unwrap();
    let needs = release::Requirements {
        platform: "windows".into(),
        arch: None,
        tools: vec![],
        user_namespaces: false,
    };
    let held = tokio::time::timeout(
        Duration::from_secs(60),
        release::take(&app, project, "local", release, "Check", Some(&needs)),
    )
    .await
    .expect("the release still waits")
    .unwrap();
    assert_eq!(held.err().as_deref(), Some(lease::NOT_LENT));
    let idle = async || {
        sqlx::query_scalar::<_, bool>(
            "SELECT state='idle' AND look IS NULL AND NOT EXISTS(SELECT FROM box_leases)
             FROM test_boxes WHERE machine_id=$1",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap()
    };
    assert!(idle().await);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM box_events")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(events, 0);
    assert!(!app.cfg.state.join("ssh.log").exists(), "nothing was sent");
    drop(exclusion::begin(&app.db, machine).await.unwrap());
    // A loan from before ends without an answer and leaves no mark either.
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    fs::rename(root.join("home"), root.join("away")).unwrap();
    sqlx::query(
        "INSERT INTO box_leases(machine_id,holder_kind,phase,ending,until,heartbeat_until)
         VALUES($1,'operator','releasing','released',now(),now())",
    )
    .bind(machine)
    .execute(&app.db)
    .await
    .unwrap();
    lease::poke();
    tokio::time::timeout(Duration::from_secs(120), async {
        while !idle().await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the old loan did not end");
    drop(exclusion::begin(&app.db, machine).await.unwrap());
    stop.send(true).unwrap();
    agent.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rolling_handoff() {
    let Some((_cluster, app, machine)) = fixture("rolling_handoff").await else {
        return;
    };
    let a = project(&app, "A").await;
    let b = project(&app, "B").await;
    let dir = &app.cfg.state;
    let root = dir.join("boxes/box.example.ts.net");
    let home = root.join("home/sf-test");
    for path in [
        ".cargo/registry/cache/registry-a/shared.crate",
        ".cargo/registry/index/registry-a/config.json",
        ".npm/_cacache/content-v2/shared",
        ".npm/_cacache/index-v5/shared",
        ".npm/_logs/old.log",
    ] {
        fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
        fs::write(home.join(path), b"keep").unwrap();
    }
    let cache = home.join(".cache/subfloor/test-files");
    let old = cache.join("pre-pool/s");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("private"), b"legacy").unwrap();
    let paired = home.join(".sf-tests/1234abcd/files");
    fs::create_dir_all(&paired).unwrap();
    fs::write(paired.join("private"), b"legacy").unwrap();
    fs::write(root.join("opt/shared"), b"installed").unwrap();
    fs::write(
        root.join("etc/os-release"),
        b"ID=arch\nVERSION_ID=updated\n",
    )
    .unwrap();
    recovery(&app, machine, b).await;
    capability_wait(&app, machine, a, b).await;
    macos_gap(&app, machine, &root, a, b).await;
    let (stop, listen) = watch::channel(false);
    let agent = empty_pool(&app, a, listen).await;
    fs::write(
        home.join(".config/subfloor-next/dev-machine"),
        machine.to_string(),
    )
    .unwrap();
    batches(&app, a, b).await;
    let disk = || {
        let used = Command::new("du").arg("-sk").arg(&home).output().unwrap();
        assert!(used.status.success());
        used.stdout
    };
    for cancel in [false, true] {
        let first = turn(&app, a).await;
        let second = turn(&app, b).await;
        let bytes = vec![if cancel { 41 } else { 42 }; 8 << 20];
        let digest = test_files::hex(&Sha256::digest(&bytes));
        let original = test_files::Project::of(&app, a).object(&digest);
        fs::create_dir_all(original.parent().unwrap()).unwrap();
        fs::write(&original, &bytes).unwrap();
        sqlx::query(
            "INSERT INTO test_files(project_id,path,folded,size,sha256,added_by)
            VALUES($1,'input','input',$2,$3,'local')
            ON CONFLICT(project_id,path) DO UPDATE SET sha256=excluded.sha256",
        )
        .bind(a)
        .bind(bytes.len() as i64)
        .bind(&digest)
        .execute(&app.db)
        .await
        .unwrap();

        borrow(&first, "Pool").await.unwrap();
        assert!(!cache.exists() && !paired.exists());
        let baseline = disk();
        let sent = first.handle(Request::Put).await.unwrap();
        assert_eq!(sent["state"], "put");
        run(
            &first,
            r#"test "$PWD" = "$HOME/.cache/subfloor/scratch/output"
            test "$(cat "$CARGO_HOME/registry/cache/registry-a/shared.crate")" = keep
            test "$(cat "$npm_config_cache/_cacache/content-v2/shared")" = keep
            test ! -e "$CARGO_HOME/credentials.toml"
            test ! -e "$npm_config_cache/_logs/old.log"
            echo refreshed > "$CARGO_HOME/registry/index/registry-a/config.json"
            echo refreshed >> "$npm_config_cache/_cacache/index-v5/shared"
            cp "$SF_TEST_FILES/input" "$CARGO_HOME/registry/cache/registry-a/new.crate"
            cp "$SF_TEST_FILES/input" "$npm_config_cache/_cacache/content-v2/new"
            echo private > "$CARGO_HOME/credentials.toml"
            mkdir -p -m 700 ~/.config/subfloor-next/drive-workspaces
            : > ~/.config/subfloor-next/runner.lock
            echo metadata > "$CARGO_HOME/.global-cache"
            echo tag > "$CARGO_HOME/registry/CACHEDIR.TAG"
            mkdir -p "$npm_config_cache/_logs"
            echo trace > "$npm_config_cache/_logs/debug.log"
            cp "$SF_TEST_FILES/input" screenshot.png
            cp "$SF_TEST_FILES/input" recording.webm
            cp "$SF_TEST_FILES/input" result.md"#,
        )
        .await;
        let output = run(
            &first,
            r#"
            cmp "$SF_TEST_FILES/input" "$CARGO_HOME/registry/cache/registry-a/new.crate"
            cmp "$SF_TEST_FILES/input" "$npm_config_cache/_cacache/content-v2/new"
            test "$(cat "$HOME/.cargo/registry/index/registry-a/config.json")" = keep
            test "$(cat "$HOME/.npm/_cacache/index-v5/shared")" = keep
            test ! -e "$HOME/.cargo/registry/cache/registry-a/new.crate"
            test ! -e "$HOME/.npm/_cacache/content-v2/new"
            cp "$SF_TEST_FILES/input" "$TMPDIR/copy"
            ln -s /usr/bin/true "$XDG_CACHE_HOME/temporary-tool"
            "$XDG_CACHE_HOME/temporary-tool"
            echo enabled > "$XDG_CONFIG_HOME/setting"
            setsid /bin/sleep 30 </dev/null >/dev/null 2>&1 &
            echo $!
        "#,
        )
        .await;
        let pid: u32 = output.trim().parse().unwrap();
        let scratch = home.join(".cache/subfloor/scratch");
        assert_eq!(
            fs::metadata(&scratch).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for path in ["screenshot.png", "recording.webm", "result.md"] {
            assert_eq!(fs::read(scratch.join("output").join(path)).unwrap(), bytes);
        }
        assert_eq!(fs::read_dir(home.join(".npm/_logs")).unwrap().count(), 1);
        assert!(!home.join(".cargo/.global-cache").exists());
        assert_eq!(fs::read(home.join(".npm/_logs/old.log")).unwrap(), b"keep");
        assert_eq!(fs::read(scratch.join("tmp/copy")).unwrap(), bytes);
        assert!(scratch.join("cache/temporary-tool").exists());
        assert_eq!(
            fs::read(scratch.join("config/setting")).unwrap(),
            b"enabled\n"
        );
        assert!(cache.is_dir() && home.join("work").is_dir());
        if cancel {
            cancel_and_wait(&first).await;
        } else {
            // A service and a setting outside scratch are not the host's to
            // erase. Require the borrower to undo them before the next loan.
            run(
                &first,
                r#"touch "$SF_BOX_ROOT/etc/run-setting"
                echo "temporary.service enabled" >> "$SF_BOX_ROOT/fake-state/units-enabled""#,
            )
            .await;
            let reply = first.release(None).await.unwrap();
            assert_eq!(reply["state"], "cleanup", "{reply}");
            let changes = reply["changes"].as_array().unwrap();
            assert!(!changes.contains(&json!("path added: /etc/run-setting")));
            assert!(changes.contains(&json!("unit added: temporary.service enabled")));
            run(
                &first,
                r#"rm "$SF_BOX_ROOT/etc/run-setting"
                sed -i '/^temporary.service enabled$/d' "$SF_BOX_ROOT/fake-state/units-enabled""#,
            )
            .await;
            release(&first).await;
        }

        assert!(!cache.exists() && !scratch.exists() && !home.join("work").exists());
        assert_eq!(disk(), baseline);
        assert_eq!(fs::read(&original).unwrap(), bytes);
        assert_eq!(fs::read(root.join("opt/shared")).unwrap(), b"installed");
        assert_eq!(
            fs::read(root.join("etc/os-release")).unwrap(),
            b"ID=arch\nVERSION_ID=updated\n"
        );
        if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
            assert!(stat.contains(") Z "), "left a live process: {pid}");
        }
        borrow(&second, "Pool").await.unwrap();
        run(
            &second,
            r#"test ! -e "$HOME/.cache/subfloor/test-files"
            test -z "${SF_TEST_FILES:-}"
            test ! -e "$SF_BOX_ROOT/etc/run-setting"
            ! grep -q temporary.service "$SF_BOX_ROOT/fake-state/units-enabled"
            test ! -e "$XDG_CACHE_HOME/temporary-tool"
            test ! -e "$XDG_CONFIG_HOME/setting"
            test ! -e screenshot.png && test ! -e recording.webm && test ! -e result.md
            test -z "$(ls -A)"
            test ! -e "$CARGO_HOME/.global-cache"
            test ! -e "$npm_config_cache/_logs/debug.log"
            test ! -e "$CARGO_HOME/credentials.toml"
            test ! -e "$CARGO_HOME/registry/cache/registry-a/new.crate"
            test ! -e "$npm_config_cache/_cacache/content-v2/new"
            test "$(cat "$CARGO_HOME/registry/index/registry-a/config.json")" = keep
            test "$(cat "$npm_config_cache/_cacache/index-v5/shared")" = keep
            test "$(cat "$CARGO_HOME/registry/cache/registry-a/shared.crate")" = keep
            test "$(cat "$npm_config_cache/_cacache/content-v2/shared")" = keep"#,
        )
        .await;
        release(&second).await;
        assert_eq!(disk(), baseline);
    }
    warm_checkout(&app, a, b, &home).await;
    shared_changes(&app, machine, b, &root).await;
    assert!(looks(&app).await.unwrap().is_empty());
    assert!(!dir.join("libvirt/calls.log").exists());
    withdrawn(&app, machine, a, &home).await;
    interrupted_pair(&app, machine, a, &home).await;
    assert!(!home.with_file_name("sfdev").join(".sf-tests").exists());
    readiness(&app, machine, &root, a).await;
    automatic_login(&app, machine, &root, a).await;
    super::release::interrupted(&app, a, &dir.join("A")).await;
    let revision = withheld(&app, machine).await;
    assert!(
        !manage::recheck(&app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    fs::write(root.join("fake-state/units-running"), "").unwrap();
    let residue = manage::recheck(&app, machine, revision).await.unwrap();
    assert!(residue.is_empty(), "{residue:?}");
    stop.send(true).unwrap();
    agent.await.unwrap();
    super::managed_tests::exercise(&app, a, b).await;
    let project = project(&app, "Tagged").await;
    let caller = turn(&app, project).await;
    runner::dev::recovery_tests::exercise(&app, machine, project, caller.run, &root)
        .await
        .unwrap();
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    for cancel in [true, false] {
        let holder = turn(&app, b).await;
        borrow(&holder, "Pool").await.unwrap();
        let caller = turn(&app, project).await;
        let saved = runner::dev::recovery_tests::verify_saved(&app, machine, project, caller.run);
        tokio::pin!(saved);
        // Keep the other project's loan live. The request must yield,
        // with no error or guest access until it is cancelled or admitted.
        assert!(
            tokio::time::timeout(Duration::from_millis(500), &mut saved)
                .await
                .is_err()
        );
        assert!(!exclusion::checking(machine) && !lease::busy(machine));
        if cancel {
            sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
                .bind(caller.run)
                .execute(&app.db)
                .await
                .unwrap();
            app.changed();
            let stopped = tokio::time::timeout(Duration::from_secs(60), saved)
                .await
                .unwrap();
            assert!(stopped.is_err());
            release(&holder).await;
        } else {
            release(&holder).await;
            tokio::time::timeout(Duration::from_secs(60), saved)
                .await
                .unwrap()
                .unwrap();
        }
        let executions = fs::read_to_string(root.join("fake-state/executions")).unwrap();
        assert_eq!(executions.lines().count(), if cancel { 1 } else { 2 });
    }
    stop.send(true).unwrap();
    agent.await.unwrap();
}

// A native turn gets its tools once. Wait before discovery, then let
// the real lease driver refresh the inventory and finish that same call.
async fn empty_pool(
    app: &App,
    project: Uuid,
    listen: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    use crate::environments::broker::{BOX, Grant, RUN, Turn};
    sqlx::query("UPDATE test_boxes SET live=false,online=false")
        .execute(&app.db)
        .await
        .unwrap();
    let caller = turn(app, project).await;
    let grant = Grant::new(
        app,
        LOCAL,
        project,
        caller.conversation,
        caller.run,
        "DEV",
        "build",
    )
    .await
    .unwrap()
    .unwrap();
    let native = Turn::new(&grant);
    assert!(native.handles(BOX) && native.specs().iter().any(|s| s.name == BOX));
    let empty = native.call(RUN, "empty", json!({})).await;
    assert!(empty.ok && empty.text.contains("No machines"), "{empty:?}");
    let mut changes = app.events.subscribe();
    let take = tokio::spawn(native.call(
        BOX,
        "borrow",
        json!({"action":"take","platform":"linux","capabilities":["git"]}),
    ));
    tokio::time::timeout(Duration::from_secs(60), changes.recv())
        .await
        .unwrap()
        .unwrap();
    wait_status(&caller, "waiting").await;
    let driver = tokio::spawn(driver(app.clone(), listen));
    let reply = tokio::time::timeout(Duration::from_secs(60), take)
        .await
        .unwrap()
        .unwrap();
    assert!(reply.ok, "{reply:?}");
    let loan: Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(loan["state"], "held");
    assert_eq!(loan["box"], "Pool");
    // Neither folder existed before. The runner requires its own state
    // directory to be private, even with a default 022 umask.
    run(
        &caller,
        "mkdir -p -m 700 ~/.config/subfloor-next ~/.config/subfloor-next/drive-workspaces",
    )
    .await;
    release(&caller).await;
    driver
}

async fn cancel_and_wait(caller: &Caller) {
    sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
        .bind(caller.run)
        .execute(&caller.app.db)
        .await
        .unwrap();
    lease::poke();
    tokio::time::timeout(Duration::from_secs(90), wait_for_release(caller))
        .await
        .unwrap();
}

async fn withheld(app: &App, machine: Uuid) -> i64 {
    sqlx::query_scalar("SELECT revision FROM test_boxes WHERE machine_id=$1 AND state='needs_look'")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap()
}

async fn returned(app: &App, run: Uuid) -> Value {
    sqlx::query_scalar("SELECT detail FROM box_events WHERE kind='released' AND run_id=$1")
        .bind(run)
        .fetch_one(&app.db)
        .await
        .unwrap()
}

// Compiled code waits for the same project's next loan, with files that did
// not change left as they were. Nothing else does, and nobody else gets it.
async fn warm_checkout(app: &App, a: Uuid, b: Uuid, home: &Path) {
    let name = a.simple().to_string()[..12].to_owned();
    let kept = home.join(".cache/subfloor/kept").join(&name);
    let source = app.cfg.state.join("A");
    fs::write(source.join(".gitignore"), "/target/\n.env\n").unwrap();
    fs::write(source.join("same"), "same").unwrap();
    fs::write(source.join("changed"), "one").unwrap();
    let build = r#"cd ~/work/*/
        mkdir -p target/debug; echo tag > target/CACHEDIR.TAG; echo compiled > target/debug/object
        echo private > .env; echo left > left; touch -d 2020-01-01 same"#;

    let first = turn(app, a).await;
    borrow(&first, "Pool").await.unwrap();
    assert_eq!(first.handle(Request::Put).await.unwrap()["state"], "put");
    run(&first, build).await;
    fs::write(source.join("changed"), "two").unwrap();
    let check = r#"cd ~/work/*/
        test "$(cat target/debug/object)" = compiled && test "$(cat changed)" = two
        test "$(date -r same +%Y)" = 2020 && test ! -e .env && test ! -e left
        test -z "$(git status --porcelain)""#;
    // A second send in the same loan, then one in the next.
    assert_eq!(first.handle(Request::Put).await.unwrap()["state"], "put");
    run(&first, check).await;
    run(&first, build).await;
    release(&first).await;
    assert!(kept.join("target/debug/object").exists() && !home.join("work").exists());
    assert!(!kept.join(".env").exists() && !kept.join("left").exists());

    let next = turn(app, a).await;
    borrow(&next, "Pool").await.unwrap();
    assert_eq!(next.handle(Request::Put).await.unwrap()["state"], "put");
    assert!(!kept.exists());
    run(&next, check).await;
    release(&next).await;
    assert!(kept.exists());

    let other = turn(app, b).await;
    borrow(&other, "Pool").await.unwrap();
    assert!(!kept.exists(), "another project's loan found it");
    release(&other).await;

    let last = turn(app, a).await;
    borrow(&last, "Pool").await.unwrap();
    assert_eq!(last.handle(Request::Put).await.unwrap()["state"], "put");
    run(&last, build).await;
    // Held: a release that is published now leaves it alone.
    assert_eq!(lease::clear(app, a).await.unwrap(), (0, vec![]));
    release(&last).await;
    let (freed, silent) = lease::clear(app, a).await.unwrap();
    assert!(freed > 0 && silent.is_empty() && !kept.exists());
}

async fn shared_changes(app: &App, machine: Uuid, project: Uuid, root: &Path) {
    let caller = turn(app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    run(
        &caller,
        r#"
        "$SF_BOX_ROOT/fakebin/pacman" -S system
        sed -i '/^bash /d' "$SF_BOX_ROOT/fake-state/packages"
        echo changed >> "$HOME/.cargo/index"
        mkdir -p "$SF_BOX_ROOT/root/.cache"
        touch "$SF_BOX_ROOT/root/.cache/data" "$SF_BOX_ROOT/etc/run-setting"
        : > "$SF_BOX_ROOT/fake-state/units-running"
    "#,
    )
    .await;
    release(&caller).await;
    let receipt = returned(app, caller.run).await;
    let drift: Vec<String> = sqlx::query_scalar("SELECT line FROM box_drift WHERE machine_id=$1")
        .bind(machine)
        .fetch_all(&app.db)
        .await
        .unwrap();
    for line in [
        "package added: system 1",
        "package removed: bash 5.2.37-1",
        "path changed: /home/sf-test/.cargo",
        "path added: /root/.cache",
        "path added: /etc/run-setting",
        "unit removed: sshd.service running",
    ] {
        assert!(
            receipt["may_stay"]
                .as_array()
                .unwrap()
                .contains(&json!(line)),
            "{receipt}"
        );
        assert!(drift.iter().any(|entry| entry == line), "{drift:?}");
    }
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM box_blocks WHERE lease_id IN
        (SELECT lease_id FROM box_events WHERE run_id=$1))"
        )
        .bind(caller.run)
        .fetch_one(&app.db)
        .await
        .unwrap()
    );
    assert_eq!(fs::read(root.join("opt/system")).unwrap(), b"updated 1\n");
    let next = turn(app, project).await;
    borrow(&next, "Pool").await.unwrap();
    run(
        &next,
        r#""$SF_BOX_ROOT/fakebin/pacman" -S system
        cd "$SF_BOX_ROOT/opt"; seq 501 | xargs touch"#,
    )
    .await;
    release(&next).await;
    let detail = returned(app, next.run).await;
    assert_eq!(detail["may_stay"].as_array().unwrap().len(), 100);
    assert!(detail["may_stay_more"].as_i64().unwrap() >= 402);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM box_drift WHERE machine_id=$1")
            .bind(machine)
            .fetch_one(&app.db)
            .await
            .unwrap(),
        500
    );
    assert!(
        detail["may_stay"]
            .as_array()
            .unwrap()
            .contains(&json!("package changed: system 1 → system 2"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moved_and_withheld() {
    let Some((_cluster, app, machine)) = fixture("moved_and_withheld").await else {
        return;
    };
    let a = project(&app, "A").await;
    let b = project(&app, "B").await;
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    // Compiled code is no leftover: it is not moved, reported or removed.
    let kept = root.join("home/sf-test/.cache/subfloor/kept");
    let object = |owner: Uuid| {
        let name = &owner.simple().to_string()[..12];
        kept.join(name).join("target/object")
    };
    for source in ["A", "B"] {
        fs::write(app.cfg.state.join(source).join(".gitignore"), "/target/\n").unwrap();
    }
    let compile = async |caller: &Caller| {
        assert_eq!(caller.handle(Request::Put).await.unwrap()["state"], "put");
        let build = "cd ~/work/*/; mkdir target; touch target/CACHEDIR.TAG target/object";
        run(caller, build).await;
    };
    for owner in [a, b] {
        let caller = turn(&app, owner).await;
        borrow(&caller, "Pool").await.unwrap();
        compile(&caller).await;
        run(
            &caller,
            r#"
            mkdir -p "$HOME/a dir" "$HOME/.other" "$SF_BOX_ROOT/tmp"
            echo left > "$HOME/a dir/output"
            ln -s "$HOME/.other" "$HOME/link"
            echo keep > "$SF_BOX_ROOT/tmp/left"
        "#,
        )
        .await;
        release(&caller).await;
        let receipt = returned(&app, caller.run).await;
        assert_eq!(receipt["moved"].as_array().unwrap().len(), 4, "{receipt}");
        assert!(object(owner).exists() && !receipt.to_string().contains(".cache"));
        let (loan, count): (Uuid, i64) = sqlx::query_as(
            "SELECT lease_id,count(*) FROM box_leftovers
            WHERE project_id=$1 AND machine_id=$2 AND outcome='moved' GROUP BY lease_id",
        )
        .bind(owner)
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
        assert_eq!(count, 4);
        let folder = root
            .join("var")
            .join(transport::RETURN_FOLDER)
            .join(loan.to_string());
        assert_eq!(
            fs::read(folder.join("home/sf-test/a dir/output")).unwrap(),
            b"left\n"
        );
        assert!(folder.join("home/sf-test/link").is_symlink());
        assert!(folder.join("home/sf-test/.other").is_dir());
        assert_eq!(fs::read(folder.join("tmp/left")).unwrap(), b"keep\n");
        assert!(!root.join("tmp/left").exists() && !root.join("home/sf-test/a dir").exists());
    }
    let npm = root.join("home/sf-test/.npmrc");
    fs::write(&npm, "original").unwrap();
    let caller = turn(&app, b).await;
    borrow(&caller, "Pool").await.unwrap();
    // The loan before was the same project's: its compiled code is back.
    assert_eq!(caller.handle(Request::Put).await.unwrap()["state"], "put");
    run(&caller, "test -e ~/work/*/target/object").await;
    let free = root.join("fake-state/free");
    fs::write(&free, (rules::ROOM_AFTER_MOVE - 1).to_string()).unwrap();
    run(
        &caller,
        r#"
        echo changed > "$HOME/.npmrc"
        mkdir -p "$SF_BOX_ROOT/etc/sudoers.d"
        touch "$SF_BOX_ROOT/etc/sudoers.d/test" "$HOME/left"
        echo "test.service enabled" >> "$SF_BOX_ROOT/fake-state/units-enabled"
    "#,
    )
    .await;
    cancel_and_wait(&caller).await;
    let revision = withheld(&app, machine).await;
    let receipt = returned(&app, caller.run).await;
    assert_eq!(receipt["moved"], json!([]));
    assert!(root.join("home/sf-test/left").exists());
    assert!(
        !object(b).exists(),
        "compiled code took the space to clear up"
    );
    assert_eq!(fs::read(&npm).unwrap(), b"changed\n");
    let lines: Value = sqlx::query_scalar(
        "SELECT findings->'residue' FROM box_blocks
        WHERE machine_id=$1 AND closed_at IS NULL AND next_actor='DevOps' AND project_id=$2
        AND event_id IS NOT NULL AND role='DEV' AND ending='run_ended'",
    )
    .bind(machine)
    .bind(b)
    .fetch_one(&app.db)
    .await
    .unwrap();
    for line in [
        "path added: /etc/sudoers.d",
        "path changed: /home/sf-test/.npmrc",
        "unit added: test.service enabled",
        "path added: /home/sf-test/left",
    ] {
        assert!(lines.as_array().unwrap().contains(&json!(line)), "{lines}");
    }
    fs::write(&free, rules::ROOM_AFTER_MOVE.to_string()).unwrap();
    fs::create_dir_all(object(b).parent().unwrap()).unwrap();
    fs::write(object(b), "").unwrap();
    advance_return(&app, machine, 1).await;
    let changed = withheld(&app, machine).await;
    assert_eq!(changed, revision + 1);
    assert!(!root.join("home/sf-test/left").exists());
    for minutes in [5, 15] {
        advance_return(&app, machine, minutes).await;
        assert_eq!(withheld(&app, machine).await, changed);
        assert!(!root.join("home/sf-test/left").exists());
    }
    assert!(object(b).exists(), "a recheck took the compiled code");
    assert!(root.join("etc/sudoers.d/test").exists());
    assert_eq!(fs::read(&npm).unwrap(), b"changed\n");
    stop.send(true).unwrap();
    agent.await.unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn stop_is_confined_to_a_private_process_namespace() {
    // A real /proc must never be passed to this test. PID 1 holds the
    // namespace; a second parent collects both children and the receipt.
    let mut launch = Command::new("unshare");
    launch.args(["-U", "--map-current-user", "-pf", "--mount-proc"]);
    let probe = Command::new("unshare")
        .args(launch.get_args())
        .arg("true")
        .status();
    if !probe.is_ok_and(|status| status.success()) {
        eprintln!("stop test skipped: a private process namespace is unavailable");
        return;
    }
    let script = r#"
import os, signal, subprocess, sys, time
assert os.getpid() == 1 and os.getuid() != 0
assert os.readlink('/proc/self') == '1'
pid = os.fork()
if pid:
    assert os.waitpid(pid, 0)[1] == 0
    sys.exit(0)
normal = subprocess.Popen(['sleep', '30'])
stubborn = subprocess.Popen(['sh', '-c', "trap '' TERM; echo ready; exec sleep 30"], stdout=subprocess.PIPE)
assert stubborn.stdout.readline() == b'ready\n'
started = time.monotonic()
reply = subprocess.check_output([sys.executable, '-IS', '-c',
    "import runpy, os; runpy.run_path('src/runner/boxes/stop.py')['stop'](os.getuid(), 1)"], timeout=5)
assert reply == b'stopped\n'
assert time.monotonic() - started >= 1
assert normal.wait(timeout=1) == -signal.SIGTERM
assert stubborn.wait(timeout=1) == -signal.SIGKILL
"#;
    assert!(
        launch
            .args(["python3", "-IS", "-c", script])
            .status()
            .unwrap()
            .success()
    );
}

async fn withdrawn(app: &App, machine: Uuid, project: Uuid, home: &Path) {
    let caller = turn(app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    run(&caller, r#"cp "$SF_TEST_FILES/input" "$HOME/leftover""#).await;
    let status = app.cfg.state.join("status.json");
    let log = app.cfg.state.join("ssh.log");
    let saved = fs::read(&status).unwrap();
    let before = fs::metadata(&log).unwrap().len();
    let mut withdrawn: Value = serde_json::from_slice(&saved).unwrap();
    withdrawn["Peer"]["box"]["Tags"] = json!([]);
    fs::write(&status, withdrawn.to_string()).unwrap();
    assert_eq!(caller.release(None).await.unwrap()["result"], "needs_look");
    assert_eq!(fs::metadata(log).unwrap().len(), before);
    assert!(home.join(".cache/subfloor/test-files").is_dir());
    fs::write(status, saved).unwrap();
    inventory::refresh(app).await.unwrap();
    let revision = withheld(app, machine).await;
    assert!(
        manage::accept(app, machine, revision)
            .await
            .unwrap_err()
            .1
            .contains("workspace")
    );
    assert!(!home.join(".cache/subfloor/test-files").exists());
    fs::remove_file(home.join("leftover")).unwrap();
    assert!(
        manage::recheck(app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn interrupted_pair(app: &App, machine: Uuid, project: Uuid, home: &Path) {
    let check = exclusion::begin(&app.db, machine).await.unwrap();
    let claim = check.paired(app, project).await.unwrap().unwrap();
    super::paired_tests::stage(app, machine, project, home).await;
    assert!(exclusion::begin(&app.db, machine).await.is_err());
    let orphan = home.join(".sf-tests/1234abcd/s");
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join("part"), b"interrupted").unwrap();
    // A hard stop can leave the paired runner's private candidate and a
    // detached process. Keep a second process beside it as a control.
    let mut children = Vec::new();
    let sleeper = |folder: &Path| {
        tokio::process::Command::new("/bin/sleep")
            .arg("30")
            .env_clear()
            .env("HOME", folder)
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    for account in [home.to_owned(), home.with_file_name("sfdev")] {
        let candidate = account.join(".config/subfloor-next/drive-workspaces/candidate-0123abcd");
        fs::create_dir(&candidate).unwrap();
        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700)).unwrap();
        let private = candidate.join("home");
        fs::create_dir(&private).unwrap();
        fs::write(private.join("recording.webm"), b"interrupted").unwrap();
        children.push((candidate, sleeper(&private)));
    }
    let mut other = sleeper(home);
    let mut changes = app.events.subscribe();
    drop(claim);
    drop(check);
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let idle = sqlx::query_scalar::<_, bool>(
                "SELECT state='idle' FROM test_boxes WHERE machine_id=$1
                 AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)",
            )
            .bind(machine)
            .fetch_optional(&app.db)
            .await
            .unwrap();
            if let Some(idle) = idle {
                assert!(idle && !orphan.exists(), "paired staging was not cleared");
                return;
            }
            let _ = changes.recv().await;
        }
    })
    .await
    .unwrap();
    for (candidate, mut child) in children {
        assert!(!candidate.exists());
        assert!(
            !tokio::time::timeout(Duration::from_secs(60), child.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
    }
    assert!(other.try_wait().unwrap().is_none());
    other.kill().await.unwrap();
}

// A shell alone is not proof of readiness. Break each prerequisite on a
// previously usable machine and check the actual loan and its diagnosis.
async fn readiness(app: &App, machine: Uuid, root: &Path, project: Uuid) {
    let enabled = root.join("fake-state/units-enabled");
    for (path, broken, gap) in [
        (enabled.clone(), "", "starts automatically"),
        (
            enabled,
            "tailscaled.service enabled\ndisplay-manager.service enabled\n",
            "automatic desktop login",
        ),
        (
            root.join("fakebin/sudo"),
            "#!/bin/sh\nexit 1\n",
            "passwordless sudo",
        ),
    ] {
        let saved = fs::read(&path).unwrap();
        fs::write(&path, broken).unwrap();
        let caller = turn(app, project).await;
        caller.handle(request(Uuid::new_v4())).await.unwrap();
        wait_status(&caller, "blocked").await;
        wait_blocker(app, machine).await;
        cancel_and_wait(&caller).await;
        wait_status(&caller, "cancelled").await;
        let (revision, note): (i64, String) = sqlx::query_as(
            "SELECT revision,look->>'note' FROM test_boxes
             WHERE machine_id=$1 AND state='needs_look'",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
        assert!(note.contains(gap), "{note}");
        fs::write(path, saved).unwrap();
        assert!(
            manage::recheck(app, machine, revision)
                .await
                .unwrap()
                .is_empty()
        );
    }
}

// A known display manager starts only under the repair claim. A successful
// command is insufficient when the independent login check cannot see it.
async fn automatic_login(app: &App, machine: Uuid, root: &Path, project: Uuid) {
    let setup = Command::new("python3")
        .args(["-B", "tests/testbox_desktop.py"])
        .arg(root)
        .status()
        .unwrap();
    assert!(setup.success());
    let state = root.join("fake-state");
    let caller = turn(app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    release(&caller).await;
    let verified: bool = sqlx::query_scalar(
        "SELECT count(*)=1 FROM box_repairs WHERE machine_id=$1
           AND action=ARRAY['desktop'] AND code=0 AND verified_at IS NOT NULL",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(verified);
    fs::remove_file(state.join("desktop")).unwrap();
    fs::write(state.join("unverified"), b"").unwrap();
    let next = turn(app, project).await;
    next.handle(request(Uuid::new_v4())).await.unwrap();
    wait_status(&next, "blocked").await;
    wait_blocker(app, machine).await;
    let revision = withheld(app, machine).await;
    let missing: bool = sqlx::query_scalar(
        "SELECT code=0 AND verified_at IS NULL FROM box_repairs WHERE machine_id=$1 AND revision=$2",
    )
    .bind(machine)
    .bind(revision)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(missing);
    cancel_and_wait(&next).await;
    fs::remove_file(state.join("unverified")).unwrap();
    assert!(
        manage::recheck(app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(state.join("restarts")).unwrap(),
        "restart\nrestart\n"
    );
}

pub(super) async fn project(app: &App, name: &str) -> Uuid {
    let path = app.cfg.state.join(name);
    fs::create_dir(&path).unwrap();
    runner::init_repo(&path).await.unwrap();
    sqlx::query("INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING")
        .execute(&app.db)
        .await
        .unwrap();
    sqlx::query_scalar(
        "WITH p AS (INSERT INTO projects(path,name,mode,dev,verify)
             VALUES($1,$2,'small','Local','') RETURNING id,machine_id),
         env AS (INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p)
         INSERT INTO members(project_id,login,role) SELECT id,'local','admin' FROM p RETURNING project_id")
        .bind(path.to_str().unwrap()).bind(name).fetch_one(&app.db).await.unwrap()
}

pub(super) async fn turn(app: &App, project: Uuid) -> Caller {
    let (run, conversation) = sqlx::query_as(
        "WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES($1,'local','Check','DEV') RETURNING id)
         INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify)
         SELECT id,'build','Check','running','Local','' FROM c RETURNING id,conversation_id",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await
    .unwrap();
    Caller {
        app: app.clone(),
        run,
        conversation,
        project,
        login: LOCAL.into(),
    }
}

pub(super) async fn borrow(caller: &Caller, name: &str) -> Api<Value> {
    borrow_with(caller, name, vec![]).await
}

pub(super) async fn borrow_with(
    caller: &Caller,
    name: &str,
    capabilities: Vec<String>,
) -> Api<Value> {
    let request_key = Uuid::new_v4();
    let mut changes = caller.app.events.subscribe();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let reply = caller
                .handle(Request::Take {
                    name: Some(name.into()),
                    image: None,
                    platform: None,
                    capabilities: capabilities.clone(),
                    minutes: 30,
                    why: "Check".into(),
                    request_key,
                })
                .await?;
            if reply["state"] == "held" {
                return Ok(reply);
            }
            let _ = changes.recv().await;
        }
    })
    .await
    .expect("test box loan did not finish")
}

pub(super) async fn run(caller: &Caller, script: &str) -> String {
    let reply = caller
        .handle(Request::Run {
            argv: vec!["sh".into(), "-ec".into(), script.into()],
            timeout: Some(15),
        })
        .await
        .unwrap();
    assert_eq!(reply["exit_code"], 0, "{reply}");
    reply["output"]["stdout"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rolling_returns() {
    let Some((_cluster, app, machine)) = fixture("rolling_returns").await else {
        return;
    };
    let project = project(&app, "A").await;
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    settle_user_session(&app, project, &root).await;
    retry_return(&app, machine, project, &root).await;

    fs::create_dir_all(root.join("home/sf-test/.cargo")).unwrap();
    let caller = turn(&app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    let file = root.join("etc/sudoers");
    fs::write(root.join("home/sf-test/.cargo/new"), "cache").unwrap();
    fs::write(&file, "fixture").unwrap();
    cancel_and_wait(&caller).await;
    withheld(&app, machine).await;
    fs::remove_file(file).unwrap();
    advance_return(&app, machine, 1).await;
    let receipt: Value = sqlx::query_scalar(
        "SELECT detail FROM box_events JOIN test_boxes USING(machine_id)
         WHERE run_id=$1 AND kind='released' AND state='idle' AND look IS NULL",
    )
    .bind(caller.run)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert_eq!(receipt["result"], "needs_look");
    assert_eq!(receipt["residue"], json!(["path added: /etc/sudoers"]));
    assert_eq!(
        receipt["may_stay"],
        json!(["path changed: /home/sf-test/.cargo"])
    );
    let closed: bool = sqlx::query_scalar(
        "SELECT closed_at IS NOT NULL AND jsonb_array_length(tried)>=4
        FROM box_blocks WHERE machine_id=$1",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(closed);

    // The owner can take persistent system drift, but not a sign-in or
    // private work, even if it appeared after the return.
    let system = root.join("var/lib/systemd");
    fs::create_dir_all(&system).unwrap();
    let caller = turn(&app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    fs::write(system.join("state"), "changed").unwrap();
    let placeholder = root.join("home/sf-test/.env");
    fs::write(&placeholder, "fixture only").unwrap();
    let leftover = root.join("home/sf-test/leftover");
    fs::create_dir(&leftover).unwrap();
    assert_eq!(caller.release(None).await.unwrap()["result"], "needs_look");
    assert!(leftover.is_dir());
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT next_actor FROM box_blocks WHERE machine_id=$1 AND closed_at IS NULL"
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap(),
        "person"
    );
    let finding: Value = sqlx::query_scalar(
        "SELECT look FROM test_boxes WHERE machine_id=$1 AND state='needs_look'",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert_eq!(finding["reason"], "credentials");
    assert!(finding["retry_minutes"].is_null());
    assert!(!finding.to_string().contains("fixture only"));
    let revision = withheld(&app, machine).await;
    assert_eq!(
        manage::accept_review(&app, machine, revision, true)
            .await
            .unwrap_err()
            .1,
        "Saved sign-in at /home/sf-test/.env. The server owner must remove it on the machine, then recheck."
    );
    let private = root.join("home/sf-test/work.txt");
    fs::rename(placeholder, &private).unwrap();
    assert!(
        manage::accept_review(&app, machine, revision, true)
            .await
            .is_err()
    );
    assert!(
        manage::recheck(&app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!private.exists() && !leftover.exists());
    stop.send(true).unwrap();
    agent.await.unwrap();
}

// Advance the finding, not the process clock. Only the driver can clear it.
async fn advance_return(app: &App, machine: Uuid, minutes: i32) {
    let updated = sqlx::query(
        "UPDATE test_boxes SET look=look||jsonb_build_object('at',extract(epoch FROM now())::bigint-60*$2-1)
         WHERE machine_id=$1 AND (look->>'retry_minutes')::int=$2"
    ).bind(machine).bind(minutes).execute(&app.db).await.unwrap();
    assert_eq!(updated.rows_affected(), 1);
    lease::poke();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let next: Option<i32> = sqlx::query_scalar(
                "SELECT (look->>'retry_minutes')::int FROM test_boxes WHERE machine_id=$1",
            )
            .bind(machine)
            .fetch_one(&app.db)
            .await
            .unwrap();
            if next != Some(minutes) && !lease::busy(machine) {
                assert!(minutes != 15 || next.is_none());
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
}

async fn retry_return(app: &App, machine: Uuid, project: Uuid, root: &Path) {
    // Drop one cleanup reply and one inventory reply on a paired return.
    let check = exclusion::begin(&app.db, machine).await.unwrap();
    let claim = check.paired(app, project).await.unwrap().unwrap();
    let cleanup = root.join(".drop");
    let inventory = root.join(".drop-inventory");
    fs::write(&cleanup, "").unwrap();
    fs::write(&inventory, "").unwrap();
    assert!(matches!(
        lease::release(app, &claim, false).await.unwrap(),
        lease::Released::Clean
    ));
    assert!(!cleanup.exists() && !inventory.exists());
    drop(claim);
    drop(check);

    let caller = turn(app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    sqlx::query("UPDATE box_leases SET uncertain=true WHERE run_id=$1")
        .bind(caller.run)
        .execute(&app.db)
        .await
        .unwrap();
    cancel_and_wait(&caller).await;
    let clean: bool = sqlx::query_scalar(
        "SELECT detail->>'result'='clean' AND detail->>'ending'='run_ended' AND detail->>'uncertain'='true'
         FROM box_events WHERE kind='released' AND run_id=$1",
    ).bind(caller.run).fetch_one(&app.db).await.unwrap();
    assert!(clean);
}

fn user_runtime(root: &Path) -> std::path::PathBuf {
    let uid = Command::new("id").arg("-u").output().unwrap();
    assert!(uid.status.success());
    root.join("run/user")
        .join(String::from_utf8_lossy(&uid.stdout).trim())
}

async fn settle_user_session(app: &App, project: Uuid, root: &Path) {
    let runtime = user_runtime(root);
    fs::create_dir_all(&runtime).unwrap();
    let bus = std::os::unix::net::UnixListener::bind(runtime.join("bus")).unwrap();
    let units = root.join("fake-state/user-units");
    fs::write(&units, "").unwrap();

    let caller = turn(app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    run(
        &caller,
        r#"touch "$HOME/quiet"
        printf '%s\n' 'at-spi-dbus-bus.service loaded active running' \
            'dbus-broker.service loaded active running' > "$SF_BOX_ROOT/fake-state/user-units""#,
    )
    .await;
    let failed = caller
        .handle(Request::Run {
            argv: vec!["sh".into(), "-c".into(), "exit 1".into()],
            timeout: Some(15),
        })
        .await
        .unwrap();
    assert_eq!(failed["exit_code"], 1);
    let times = root.join("connection-times");
    fs::write(&times, "").unwrap();
    let mut connections = 0;
    tokio::join!(release(&caller), async {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let phase: Option<String> = sqlx::query_scalar(
                    "SELECT x.phase FROM box_leases x JOIN box_events e ON e.lease_id=x.id
                     WHERE x.run_id=$1 AND e.kind='settling_session'",
                )
                .bind(caller.run)
                .fetch_optional(&app.db)
                .await
                .unwrap();
                if let Some(phase) = phase {
                    assert_eq!(phase, "releasing");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the host should wait once while the lease remains exclusive");
        assert!(!root.join("home/sf-test/quiet").exists());
        connections = fs::read_to_string(&times).unwrap().lines().count();
        tokio::time::sleep(Duration::from_secs(10)).await;
        fs::write(&units, "").unwrap();
    });
    let times: Vec<u64> = fs::read_to_string(times)
        .unwrap()
        .lines()
        .map(|s| s.parse().unwrap())
        .collect();
    assert!(times[connections] - times[connections - 1] >= 15_000_000_000);
    assert!(!root.join("fake-state/stops").exists());

    drop(bus);
    fs::remove_file(runtime.join("bus")).unwrap();
}

pub(super) async fn wait_for_release(caller: &Caller) {
    let mut changes = caller.app.events.subscribe();
    while sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM box_leases WHERE run_id=$1)")
        .bind(caller.run)
        .fetch_one(&caller.app.db)
        .await
        .unwrap()
    {
        let _ = changes.recv().await;
    }
}

pub(super) async fn release(caller: &Caller) {
    let reply = caller
        .handle(Request::Release { note: None })
        .await
        .unwrap();
    assert_eq!(reply["result"], "clean", "{reply}");
}

fn request(request_key: Uuid) -> Request {
    Request::Take {
        name: Some("Pool".into()),
        platform: Some("linux".into()),
        capabilities: vec!["git".into()],
        minutes: 30,
        why: "Two tests".into(),
        image: None,
        request_key,
    }
}

// A Linux-only installer cannot fix a clean Mac. Change the live platform
// without changing the dev registration, and hide any host Chromium.
async fn macos_gap(app: &App, machine: Uuid, root: &Path, a: Uuid, b: Uuid) {
    use std::os::unix::fs::symlink;
    let path = app.cfg.state.join("status.json");
    let original = fs::read(&path).unwrap();
    let mut peers: Value = serde_json::from_slice(&original).unwrap();
    peers["Peer"]["box"]["OS"] = json!("macOS");
    fs::write(&path, serde_json::to_vec(&peers).unwrap()).unwrap();
    let commands = tempfile::tempdir().unwrap();
    for file in fs::read_dir("/usr/bin").unwrap() {
        let file = file.unwrap();
        if file.file_name() != "chromium" {
            symlink(file.path(), commands.path().join(file.file_name())).unwrap();
        }
    }
    symlink(commands.path(), root.join("test-path")).unwrap();
    inventory::refresh(app).await.unwrap();
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let caller = turn(app, a).await;
    let key = Uuid::new_v4();
    caller
        .handle(Request::Take {
            name: Some("Pool".into()),
            platform: None,
            capabilities: vec!["chromium".into()],
            minutes: 30,
            why: "Browser test".into(),
            image: None,
            request_key: key,
        })
        .await
        .unwrap();
    wait_status(&caller, "blocked").await;
    let gap: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM box_capability_gaps g JOIN box_queue q ON q.id=g.queue_id
          JOIN test_boxes b ON b.machine_id=g.machine_id WHERE q.request_key=$1 AND g.machine_id=$2
          AND g.tool='chromium' AND b.platform='macos' AND b.state='idle' AND b.look IS NULL)",
    )
    .bind(key)
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(gap);
    let other = turn(app, b).await;
    borrow(&other, "Pool").await.unwrap();
    let result = other
        .handle(Request::Check {
            requires: "chromium".into(),
            argv: vec!["sh".into(), "-c".into(), "chromium --version".into()],
            timeout: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(result["exit_code"], 127, "{result}");
    assert!(
        result["output"]["stderr"]
            .as_str()
            .unwrap()
            .lines()
            .any(|line| {
                line.ends_with(": chromium: not found")
                    || line.ends_with(": chromium: command not found")
            }),
        "{result}"
    );
    assert!(result.get("retried").is_none());
    release(&other).await;
    caller.cancel(key).await.unwrap();
    stop.send(true).unwrap();
    agent.await.unwrap();
    let claim = lease::Claim::take(machine).unwrap();
    assert!(
        !repair::prerequisites(app, &claim, &["git".to_owned(), "bwrap".to_owned()])
            .await
            .unwrap()
    );
    let clean: bool = sqlx::query_scalar(
        "SELECT state='idle' AND look IS NULL AND NOT EXISTS(
           SELECT FROM box_repairs WHERE machine_id=$1 AND reason='capability')
         FROM test_boxes WHERE machine_id=$1",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(clean);
    drop(claim);
    fs::remove_file(root.join("test-path")).unwrap();
    fs::write(path, original).unwrap();
    inventory::refresh(app).await.unwrap();
}

// A proven mismatch follows one request through a restart. The same guest
// can serve unrelated work, and the original goal can move to a new peer.
async fn capability_wait(app: &App, machine: Uuid, a: Uuid, b: Uuid) {
    let caller = turn(app, a).await;
    let need = |request_key| Request::Take {
        name: None,
        platform: Some("linux".into()),
        capabilities: vec!["mytool".into()],
        minutes: 30,
        why: "Private check".into(),
        image: None,
        request_key,
    };
    let first = Uuid::new_v4();
    caller.handle(need(first)).await.unwrap();
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    wait_status(&caller, "blocked").await;
    stop.send(true).unwrap();
    agent.await.unwrap();
    let pending = caller.handle(need(first)).await.unwrap();
    assert_eq!(pending["state"], "waiting");
    assert_eq!(pending["position"], 0);
    assert!(pending["message"].as_str().unwrap().contains("mytool"));
    assert_eq!(looks(app).await.unwrap(), ["capability"]);
    let row = rows(&app.db, true).await.unwrap().pop().unwrap();
    assert_eq!(view(&row, Viewer::Owner)["missing"], json!(["mytool"]));
    let public = pool(app, b).await.unwrap();
    assert_eq!(public[0]["box"]["state"], "idle");
    assert!(public[0]["box"].get("missing").is_none());
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let other = turn(app, b).await;
    borrow(&other, "Pool").await.unwrap();
    assert_eq!(run(&other, "echo other").await, "other\n");
    release(&other).await;
    wait_status(&caller, "blocked").await;
    caller.cancel(first).await.unwrap();
    assert!(looks(app).await.unwrap().is_empty());
    let second = Uuid::new_v4();
    caller.handle(need(second)).await.unwrap();
    wait_status(&caller, "blocked").await;

    let path = app.cfg.state.join("status.json");
    let original = fs::read(&path).unwrap();
    let mut peers: Value = serde_json::from_slice(&original).unwrap();
    peers["Peer"]["alternate"] = json!({"ID":"alternate","HostName":"Alternate","OS":"linux",
        "DNSName":"alternate.example.ts.net.","Tags":["tag:sf-test"],"Online":true});
    let root = app.cfg.state.join("boxes/alternate.example.ts.net");
    assert!(
        Command::new("python3")
            .current_dir("tests")
            .args([
                "-B",
                "-c",
                "import testbox, sys; testbox.make_box(sys.argv[1])",
            ])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let tool = root.join("fakebin/mytool");
    fs::write(&tool, "#!/bin/sh\ntouch \"$SF_BOX_ROOT/ran\"\n").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let publish = |status| {
        let fresh = path.with_extension("tmp");
        fs::write(&fresh, status).unwrap();
        fs::rename(fresh, &path).unwrap();
    };
    publish(serde_json::to_vec(&peers).unwrap());
    inventory::refresh(app).await.unwrap();
    wait_status(&caller, "held").await;
    assert_eq!(
        caller.handle(need(second)).await.unwrap()["box"],
        "Alternate"
    );
    assert!(
        !root.join("ran").exists(),
        "an arbitrary program ran during discovery"
    );
    assert!(looks(app).await.unwrap().is_empty());
    release(&caller).await;
    stop.send(true).unwrap();
    agent.await.unwrap();
    publish(original);
    inventory::refresh(app).await.unwrap();
    let events: Vec<String> =
        sqlx::query_scalar("SELECT kind FROM box_events WHERE request_key IN ($1,$2) ORDER BY id")
            .bind(first)
            .bind(second)
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(events, ["refused", "refused", "taken", "released"]);
    let clean: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM box_repairs WHERE machine_id=$1 AND reason='capability')
            AND NOT EXISTS(SELECT FROM ops_requests)
            AND NOT EXISTS(SELECT FROM box_leases)",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert!(clean);
}

pub(super) async fn wait_status(caller: &Caller, wanted: &str) {
    let mut changes = caller.app.events.subscribe();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let state: String = sqlx::query_scalar(
                "SELECT status FROM box_queue WHERE run_id=$1 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(caller.run)
            .fetch_one(&caller.app.db)
            .await
            .unwrap();
            if state == wanted {
                return;
            }
            let _ = changes.recv().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("did not reach {wanted}"));
}

// A new invocation resumes an existing wait. Its timeout must use the
// original batch, not the UUID generated by the second invocation.
async fn resumed_wait(caller: &Caller) -> Uuid {
    let first = Uuid::new_v4();
    caller.handle(request(first)).await.unwrap();
    let resumed = caller.handle(request(Uuid::new_v4())).await.unwrap();
    assert_eq!(resumed["state"], "waiting");
    let key = serde_json::from_value(resumed["request_key"].clone()).unwrap();
    assert_eq!(first, key);
    key
}

async fn batches(app: &App, a: Uuid, b: Uuid) {
    let holder = turn(app, a).await;
    let waiter = turn(app, b).await;
    let key = Uuid::new_v4();
    holder.handle(request(key)).await.unwrap();
    wait_status(&holder, "held").await;
    assert_eq!(run(&holder, "echo first").await, "first\n");
    let withdrawn = resumed_wait(&waiter).await;
    waiter
        .handle(Request::Cancel {
            request_key: withdrawn,
        })
        .await
        .unwrap();
    assert!(waiter.handle(request(withdrawn)).await.is_err());
    waiter.handle(request(Uuid::new_v4())).await.unwrap();
    assert!(waiter.cancel(withdrawn).await.is_err());
    assert_eq!(holder.handle(request(key)).await.unwrap()["state"], "held");
    assert_eq!(
        holder.handle(request(Uuid::new_v4())).await.unwrap_err().1,
        Caller::YIELD
    );
    assert_eq!(holder.extend(5).await.unwrap_err().1, Caller::YIELD);
    assert_eq!(run(&holder, "echo second").await, "second\n");
    release(&holder).await;
    assert!(holder.handle(request(key)).await.is_err());
    wait_status(&waiter, "held").await;
    // Promotion wins between the last waiting response and the timeout.
    // The cancelled batch cannot act and the host still returns the box.
    let late = turn(app, a).await;
    let promoted = resumed_wait(&late).await;
    release(&waiter).await;
    wait_status(&late, "held").await;
    late.cancel(promoted).await.unwrap();
    assert!(late.holding().await.is_err());
    tokio::time::timeout(Duration::from_secs(60), wait_for_release(&late))
        .await
        .unwrap();
    wait_status(&late, "cancelled").await;
    let pool = pool(app, b).await.unwrap();
    assert_eq!(pool.len(), 1);
    let unchanged:bool = sqlx::query_scalar(
        "SELECT bool_and(dev='Local' AND verify='') AND (SELECT count(*) FROM project_environments)=2 FROM projects")
        .fetch_one(&app.db).await.unwrap();
    assert!(unchanged);
}

// A first contact fails. Stop the driver, put the caller back in the
// scheduler queue, and restart without sending another take.
async fn recovery(app: &App, machine: Uuid, project: Uuid) {
    let marker = app.cfg.state.join("no-ssh");
    fs::write(&marker, b"").unwrap();
    let caller = turn(app, project).await;
    let key = Uuid::new_v4();
    caller.handle(request(key)).await.unwrap();
    let (stop, listen) = watch::channel(false);
    let driver1 = tokio::spawn(driver(app.clone(), listen));
    wait_status(&caller, "blocked").await;
    wait_blocker(app, machine).await;
    stop.send(true).unwrap();
    driver1.await.unwrap();
    // Two reports of the same access problem share one host finding.
    let second = turn(app, project).await;
    let another = Uuid::new_v4();
    second.handle(request(another)).await.unwrap();
    tokio::try_join!(repair::poll(app), repair::poll(app)).unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ops_requests WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM box_repairs WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    second
        .handle(Request::Cancel {
            request_key: another,
        })
        .await
        .unwrap();
    assert_eq!(
        caller.handle(request(key)).await.unwrap()["message"],
        lease::NEEDS_LOOK
    );
    sqlx::query("UPDATE runs SET status='queued' WHERE id=$1")
        .bind(caller.run)
        .execute(&app.db)
        .await
        .unwrap();
    fs::remove_file(marker).unwrap();
    let (stop, listen) = watch::channel(false);
    let driver2 = tokio::spawn(driver(app.clone(), listen));
    // A restart while queued must not consume the request. The host
    // resumes it when access returns, without an owner action or chat.
    wait_status(&caller, "blocked").await;
    sqlx::query("UPDATE runs SET status='running' WHERE id=$1")
        .bind(caller.run)
        .execute(&app.db)
        .await
        .unwrap();
    lease::poke();
    wait_status(&caller, "held").await;
    release(&caller).await;
    stop.send(true).unwrap();
    driver2.await.unwrap();
    let events: Vec<String> =
        sqlx::query_scalar("SELECT kind FROM box_events WHERE request_key=$1 ORDER BY id")
            .bind(key)
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(events, ["refused", "taken", "released"]);
    let blocks: (i64, i64) =
        sqlx::query_as("SELECT count(*),count(closed_at) FROM box_blocks WHERE machine_id=$1")
            .bind(machine)
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(blocks, (1, 1));
}

async fn wait_blocker(app: &App, machine: Uuid) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT coalesce(look->>'repair'='blocked',false)
                AND NOT box_in_hand(look,false) FROM test_boxes WHERE machine_id=$1",
            )
            .bind(machine)
            .fetch_one(&app.db)
            .await
            .unwrap();
            if blocked && !lease::busy(machine) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("host did not record the blocker");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stops_only_headless_work() {
    let Some((_cluster, app, machine)) = fixture("stops_only_headless_work").await else {
        return;
    };
    let a = project(&app, "A").await;
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let runtime = user_runtime(&root);
    fs::create_dir_all(&runtime).unwrap();
    let _bus = std::os::unix::net::UnixListener::bind(runtime.join("bus")).unwrap();
    let state = root.join("fake-state");
    let existing = format!("{} running old\n", "a".repeat(64));
    let added = format!("{existing}{} new test\n", "b".repeat(64));
    fs::write(state.join("containers"), &existing).unwrap();
    for desktop in [false, true] {
        if desktop {
            fs::write(state.join("desktop"), "sf-test").unwrap();
            fs::write(
                state.join("units-running"),
                "gdm.service loaded active running\n",
            )
            .unwrap();
        }
        let caller = turn(&app, a).await;
        borrow(&caller, "Pool").await.unwrap();
        fs::write(
            state.join("user-units"),
            "left.service loaded active running\n",
        )
        .unwrap();
        fs::write(state.join("containers"), &added).unwrap();
        cancel_and_wait(&caller).await;
        let receipt = returned(&app, caller.run).await;
        assert_eq!(
            fs::read_to_string(state.join("stops")).unwrap(),
            "stopped\n"
        );
        assert_eq!(
            receipt["ended"],
            if desktop {
                json!([])
            } else {
                json!([
                    "container added: new test",
                    "unit added: user left.service running"
                ])
            },
            "{receipt}"
        );
        assert_eq!(
            fs::read_to_string(state.join("containers")).unwrap(),
            if desktop { &added } else { &existing }.as_str()
        );
        if desktop {
            withheld(&app, machine).await;
            assert_eq!(receipt["residue"].as_array().unwrap().len(), 2);
            assert_eq!(
                sqlx::query_scalar::<_, String>(
                    "SELECT look->>'retry_minutes' FROM test_boxes WHERE machine_id=$1"
                )
                .bind(machine)
                .fetch_one(&app.db)
                .await
                .unwrap(),
                "1"
            );
        } else {
            assert_eq!(receipt["result"], "clean");
        }
    }
    stop.send(true).unwrap();
    agent.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopped_desktop_run() {
    let Some((_cluster, app, machine)) = fixture("stopped_desktop_run").await else {
        return;
    };
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let state = root.join("fake-state");
    fs::write(state.join("desktop"), "sf-test").unwrap();
    fs::write(
        state.join("units-running"),
        "gdm.service loaded active running\n",
    )
    .unwrap();
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let caller = turn(&app, project(&app, "Desktop").await).await;
    borrow(&caller, "Pool").await.unwrap();
    // Drop the command future while its guest process is running. The
    // transport closes its input, leaving no command completion receipt.
    let command = caller.handle(Request::Run {
        argv: vec![
            "sh".into(),
            "-c".into(),
            r#"touch "$SF_BOX_ROOT/started"; exec sleep 15"#.into(),
        ],
        timeout: Some(20),
    });
    let started = async {
        while !root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    tokio::select! {
        result = command => panic!("command finished before cancellation: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(60), started) => result.unwrap(),
    }
    cancel_and_wait(&caller).await;
    let receipt = returned(&app, caller.run).await;
    assert_eq!(receipt["ending"], "run_ended");
    assert_eq!(receipt["uncertain"], true);
    assert_eq!(receipt["result"], "clean", "{receipt}");
    stop.send(true).unwrap();
    agent.await.unwrap();

    // The owner can recover a stopped run withheld by an earlier host.
    // Other endings still require a human decision on a desktop.
    for ending in ["expired", "run_ended"] {
        sqlx::query("UPDATE test_boxes SET state='needs_look',look=$2 WHERE machine_id=$1")
            .bind(machine)
            .bind(json!({"reason":"changes","ending":ending,"note":lease::UNKNOWN}))
            .execute(&app.db)
            .await
            .unwrap();
        let remaining = manage::recheck(&app, machine, withheld(&app, machine).await)
            .await
            .unwrap();
        assert_eq!(remaining.is_empty(), ending == "run_ended", "{remaining:?}");
    }
    assert!(!state.join("stops").exists());
}

/// A machine that was just started is looked at again before it is withheld.
/// The services come from the real script, with a stand-in for systemd.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_is_no_change() {
    let Some((_cluster, app, machine)) = fixture("a_boot_is_no_change").await else {
        return;
    };
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let project = project(&app, "Boot").await;
    let (stop, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let systemctl = root.join("fakebin/systemctl");
    let stub = fs::read_to_string(&systemctl).unwrap();
    let show = r#"[ "$1" = show ] || exit 0
unit() { printf 'Id=%s\nFragmentPath=%s\nDropInPaths=%s\nUnitFileState=%s\nBusName=%s\nTriggeredBy=%s\n\n' "$@"; }
lib=/usr/lib/systemd/system
unit example-bus.service $lib/example-bus.service "" static org.example.Bus ""
unit example-socket.service $lib/example-socket.service $lib/example-socket.service.d/a.conf disabled "" sshd.service
unit example-left.service $lib/example-left.service "" disabled "" example-off.socket
unit example-etc.service /etc/systemd/system/example-etc.service "" static org.example.Etc ""
unit example-drop.service $lib/example-drop.service /etc/systemd/system/example-drop.service.d/a.conf static org.example.Drop ""
unit example-dropped.service $lib/example-dropped.service "" static org.example.Dropped ""
unit example-addon.service $lib/example-addon.service $lib/example-addon.service.d/example-dropped.conf static org.example.Addon ""
"#;
    fs::write(&systemctl, format!("{stub}{show}")).unwrap();
    let pacman = root.join("fakebin/pacman");
    let stub = fs::read_to_string(&pacman).unwrap();
    let owner = "case \"$*\" in\n *example-dropped*) exit 1 ;;\n -Qqo*) echo bash; exit ;;\nesac\n";
    fs::write(&pacman, stub.replacen("set -e\n", owner, 1)).unwrap();
    fs::create_dir_all(root.join("proc")).unwrap();
    let uptime =
        |seconds: u32| fs::write(root.join("proc/uptime"), format!("{seconds}.5 1.0\n")).unwrap();
    let running = |units: &[&str]| {
        let units: String = ["sshd"]
            .iter()
            .chain(units)
            .map(|unit| format!("{unit}.service loaded active running\n"))
            .collect();
        fs::write(root.join("fake-state/units-running"), units).unwrap();
    };

    // A loan takes the picture and leaves files in /tmp that do not fit aside.
    uptime(5000);
    let caller = turn(&app, project).await;
    borrow(&caller, "Pool").await.unwrap();
    fs::create_dir_all(root.join("tmp/example-job/folder")).unwrap();
    fs::write(root.join("tmp/example.log"), "left").unwrap();
    fs::write(root.join("fake-state/free"), "0").unwrap();
    running(&["example-bus", "example-socket"]);
    let printed = root.join("home/sf-test/.xsession-errors");
    fs::write(&printed, "left").unwrap();
    // Nothing is deleted while the holder can still clean up.
    let reply = caller
        .handle(Request::Release { note: None })
        .await
        .unwrap();
    assert_eq!(reply["state"], "cleanup", "{reply}");
    assert!(root.join("tmp/example-job").exists() && root.join("tmp/example.log").exists());
    release(&caller).await;
    assert_eq!(fs::read(printed).unwrap(), b"");
    let receipt = returned(&app, caller.run).await;
    assert_eq!(receipt["result"], "clean", "{receipt}");
    assert_eq!(receipt["moved"], json!([]));
    assert!(!root.join("tmp/example-job").exists() && !root.join("tmp/example.log").exists());
    stop.send(true).unwrap();
    agent.await.unwrap();

    let recheck = async || {
        let revision: i64 = sqlx::query_scalar(
            "UPDATE test_boxes SET state='needs_look',look='{\"reason\":\"changes\"}',
                revision=revision+1 WHERE machine_id=$1 RETURNING revision",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
        manage::recheck(&app, machine, revision).await.unwrap()
    };
    // What ends by itself in the minute after the boot.
    uptime(10);
    running(&["example-boot"]);
    let (found, ()) = tokio::join!(recheck(), async {
        tokio::time::sleep(Duration::from_secs(25)).await;
        running(&[]);
    });
    assert!(found.is_empty(), "{found:?}");
    // What a job installed or left running is found, also after a boot.
    let left = [
        "example-dropped",
        "example-addon",
        "example-etc",
        "example-drop",
        "example-left",
    ];
    for seconds in [5000, 10] {
        uptime(seconds);
        running(&left);
        let found = recheck().await;
        assert_eq!(found.len(), left.len(), "{found:?}");
        for unit in left {
            assert!(found.contains(&format!("unit added: {unit}.service running")));
        }
    }
}

#[tokio::test]
async fn first_setup_rechecks() {
    let Some((_cluster, app, machine)) = fixture("first_setup_rechecks").await else {
        return;
    };
    let root = app.cfg.state.join("boxes/box.example.ts.net");
    let sudo = root.join("fakebin/sudo");
    let working = fs::read(&sudo).unwrap();
    fs::write(&sudo, "#!/bin/sh\nexit 1\n").unwrap();
    let revision: i64 = sqlx::query_scalar(
        "UPDATE test_boxes SET state='needs_look',
        look='{\"reason\":\"setup\"}',revision=revision+1 WHERE machine_id=$1 RETURNING revision",
    )
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap();
    assert_eq!(
        manage::recheck(&app, machine, revision)
            .await
            .unwrap_err()
            .1,
        snapshot::SUDO
    );
    fs::write(sudo, working).unwrap();
    assert!(
        manage::recheck(&app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );

    let revision: i64 = sqlx::query_scalar("UPDATE test_boxes SET state='needs_look',reference=NULL,
        look='{\"reason\":\"capability\",\"residue\":[\"git\"]}',revision=revision+1 WHERE machine_id=$1 RETURNING revision")
        .bind(machine).fetch_one(&app.db).await.unwrap();
    let offline = app.cfg.state.join("no-ssh");
    fs::write(&offline, "").unwrap();
    assert!(manage::recheck(&app, machine, revision).await.is_err());
    fs::remove_file(offline).unwrap();
    let look: Value = sqlx::query_scalar("SELECT look FROM test_boxes WHERE machine_id=$1")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(look, json!({"reason":"capability","residue":["git"]}));

    // A timed-out first setup has no baseline. Probe the simulated process
    // tree; do not end account work or adopt the guest while it is active.
    sqlx::query(
        "INSERT INTO box_repairs(machine_id,revision,reason,tools,outcome)
        VALUES($1,$2,'capability',ARRAY['git'],'timed_out')",
    )
    .bind(machine)
    .bind(revision)
    .execute(&app.db)
    .await
    .unwrap();
    fs::write(root.join("etc/os-release"), "ID=ubuntu\nVERSION_ID=24.04\n").unwrap();
    let id = root.join("fakebin/id");
    fs::write(&id, "#!/bin/sh\necho 1000\n").unwrap();
    fs::set_permissions(id, fs::Permissions::from_mode(0o755)).unwrap();
    let proc = root.join("proc");
    fs::create_dir_all(proc.join("1")).unwrap();
    fs::create_dir(proc.join("2")).unwrap();
    std::os::unix::fs::symlink("1", proc.join("self")).unwrap();
    fs::write(proc.join("1/status"), "PPid: 0\nUid: 0\nState: S\n").unwrap();
    fs::write(proc.join("2/status"), "PPid: 1\nUid: 1000\nState: S\n").unwrap();
    assert_eq!(
        manage::recheck(&app, machine, revision).await.unwrap(),
        [lease::UNKNOWN]
    );
    fs::remove_dir_all(proc.join("2")).unwrap();
    assert!(
        manage::recheck(&app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!root.join("fake-state/stops").exists());
}
