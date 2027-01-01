//! The rule that a VM runs while it is used, against the fake tailnet and the
//! fake hypervisor. No real VM is read or changed.
use super::{
    super::{
        Request, driver,
        handoff_tests::{borrow, fixture, project, release, turn, wait_status},
        inventory, looks,
    },
    *,
};
use crate::runner::client::Fault;
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tokio::sync::watch;

const ONE: &str = "0a1b2c3d-0000-4000-8000-000000000001";
const TWO: &str = "0a1b2c3d-0000-4000-8000-000000000002";
/// And a second: `at` is rounded, so it can be up to half a second ahead.
const HOUR_AGO: &str = "UPDATE test_boxes SET vm_checked=vm_checked-interval '1 hour',
    look=look||jsonb_build_object('at',(look->>'at')::bigint-3601)";
const NINE: &str = "0a1b2c3d-0000-4000-8000-000000000009";

fn hypervisor(app: &App, domains: Value) {
    let dir = &app.cfg.state;
    let virsh = dir.join("virsh");
    assert_eq!(Path::new(&std::env::var_os("SF_VIRSH").unwrap()), virsh);
    fs::copy("tests/ops_transport.py", &virsh).unwrap();
    fs::set_permissions(&virsh, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(dir.join("libvirt")).unwrap();
    fs::write(dir.join("libvirt/calls.log"), "").unwrap();
    set(app, domains);
}
fn set(app: &App, domains: Value) {
    let path = app.cfg.state.join("libvirt/domains.json");
    fs::write(path, domains.to_string()).unwrap();
}
fn domains(app: &App) -> Value {
    let path = app.cfg.state.join("libvirt/domains.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn inject(app: &App, effects: Value) {
    fs::write(
        app.cfg.state.join("libvirt/inject.json"),
        effects.to_string(),
    )
    .unwrap();
}
/// The VMs a verb was sent to.
fn calls(app: &App, verb: &str) -> Vec<String> {
    fs::read_to_string(app.cfg.state.join("libvirt/calls.log"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Vec<String>>(line).unwrap())
        .filter(|call| call[2] == verb)
        .map(|call| call[4].clone())
        .collect()
}
/// A VM whose guest is on the fake tailnet only while it runs.
fn domain(app: &App, host: &str, uuid: &str, state: &str) -> Value {
    let marker = app.cfg.state.join("offline").join(host);
    if state != "running" {
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "").unwrap();
    }
    json!({"state":state,"uuid":uuid,"offline":marker})
}
/// The machine ID the guest reads.
fn id(app: &App, host: &str, uuid: &str) {
    let dmi = app
        .cfg
        .state
        .join("boxes")
        .join(host)
        .join("sys/class/dmi/id");
    fs::create_dir_all(&dmi).unwrap();
    fs::write(dmi.join("product_uuid"), format!("{uuid}\n")).unwrap();
}
/// Another tagged machine on the fake tailnet.
async fn peer(app: &App, name: &str) -> Uuid {
    let host = format!("{name}.example.ts.net");
    let made = Command::new("python3")
        .current_dir("tests")
        .args([
            "-B",
            "-c",
            "import testbox, sys; testbox.make_box(testbox.Path(sys.argv[1]))",
        ])
        .arg(app.cfg.state.join("boxes").join(&host))
        .status()
        .unwrap();
    assert!(made.success());
    let path = app.cfg.state.join("status.json");
    let mut status: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    status["Peer"][name] = json!({"ID":name,"OS":"linux","HostName":name,"DNSName":format!("{host}."),
        "Tags":["tag:sf-test"],"Online":true});
    fs::write(&path, status.to_string()).unwrap();
    inventory::refresh(app).await.unwrap();
    sqlx::query_scalar("SELECT machine_id FROM test_boxes WHERE peer_id=$1")
        .bind(name)
        .fetch_one(&app.db)
        .await
        .unwrap()
}
async fn sql(app: &App, statement: &'static str) {
    sqlx::raw_sql(statement).execute(&app.db).await.unwrap();
}
async fn idle_long(app: &App) {
    inventory::refresh(app).await.unwrap();
    sql(
        app,
        "UPDATE test_boxes SET used_at=now()-interval '14 minutes'",
    )
    .await;
}
async fn fact(app: &App, machine: Uuid, column: &str) -> Option<String> {
    sqlx::query_scalar(&format!(
        "SELECT ({column})::text FROM test_boxes WHERE machine_id=$1"
    ))
    .bind(machine)
    .fetch_one(&app.db)
    .await
    .unwrap()
}
async fn until(app: &App, machine: Uuid, column: &str, wanted: &str) {
    for _ in 0..300 {
        if fact(app, machine, column).await.as_deref() == Some(wanted) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "{column} is {:?}, not {wanted}",
        fact(app, machine, column).await
    );
}
async fn settled(machine: Uuid) {
    tokio::time::timeout(Duration::from_secs(20), lease::freed(machine))
        .await
        .unwrap();
}

/// One case for each machine the rule must leave alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_known_vms_in_the_pool_are_shut_down() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::only_known_vms_in_the_pool_are_shut_down").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    id(&app, host, ONE);
    // A real computer, or a VM of another server, in the pool.
    let real = peer(&app, "real").await;
    id(&app, "real.example.ts.net", NINE);
    // Two machines in the pool that say the same: uncertain.
    let mut twins = vec![];
    for name in ["twin1", "twin2"] {
        twins.push(peer(&app, name).await);
        id(&app, &format!("{name}.example.ts.net"), TWO);
    }
    // A dev machine that is a VM here and no test machine.
    sql(
        &app,
        "INSERT INTO dev_machines(name,kind,address,platform)
               VALUES('dev-vm','tailscale','dev-vm.example.ts.net','linux')",
    )
    .await;
    hypervisor(
        &app,
        json!({"box-vm":domain(&app, host, ONE, "running"),
            "twin-vm":{"state":"running","uuid":TWO},
            "dev-vm":{"state":"running"}, "other-vm":{"state":"running"}}),
    );
    pass(&app).await.unwrap();
    assert_eq!(
        fact(&app, machine, "domain").await.as_deref(),
        Some("box-vm")
    );
    for other in [real, twins[0], twins[1]] {
        assert_eq!(fact(&app, other, "domain").await, None);
    }

    idle_long(&app).await;
    pass(&app).await.unwrap();
    until(&app, machine, "power", "off").await;
    settled(machine).await;
    pass(&app).await.unwrap();
    let now = domains(&app);
    assert_eq!(now["box-vm"]["state"], "shut off");
    for name in ["twin-vm", "dev-vm", "other-vm"] {
        assert_eq!(now[name]["state"], "running", "{name}");
    }
    assert_eq!(calls(&app, "shutdown"), ["box-vm"]);
    assert!(calls(&app, "destroy").is_empty());
    // Off is a normal state.
    assert!(looks(&app).await.unwrap().is_empty());
    assert_eq!(fact(&app, machine, "state").await.as_deref(), Some("idle"));

    // A wrong pick is refused; a right one can be taken back and stays so.
    assert!(choose(&app, real, "other-vm").await.is_err());
    assert!(choose(&app, twins[0], "box-vm").await.is_err());
    choose(&app, twins[0], "twin-vm").await.unwrap();
    choose(&app, machine, "").await.unwrap();
    sql(&app, HOUR_AGO).await;
    pass(&app).await.unwrap();
    assert_eq!(fact(&app, machine, "domain").await, None);
}

/// The link names one VM and one guest, and a paused machine is left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_guest_or_a_pause_keeps_the_vm_as_it_is() {
    let Some((_cluster, app, old)) =
        fixture("power::tests::another_guest_or_a_pause_keeps_the_vm_as_it_is").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    id(&app, host, ONE);
    hypervisor(&app, json!({"box-vm":domain(&app, host, ONE, "running")}));
    pass(&app).await.unwrap();
    let state = || domains(&app)["box-vm"]["state"].clone();
    let check = async |machine| {
        idle_long(&app).await;
        stop(&app, machine).await.unwrap();
        settled(machine).await;
        state()
    };

    // Paused: neither switched off nor on, and its time starts over after.
    let target = manage::target(&app, old).await.unwrap();
    sql(&app, "UPDATE machine_maintenance SET paused=true").await;
    assert_eq!(check(old).await, "running");
    pass(&app).await.unwrap();
    sql(&app, "UPDATE machine_maintenance SET paused=false").await;
    stop(&app, old).await.unwrap();
    assert_eq!(state(), "running");
    assert_eq!(check(old).await, "shut off");
    sql(&app, "UPDATE machine_maintenance SET paused=true").await;
    assert_eq!(wake(&app, old, &target).await.unwrap(), Ok(false));
    assert_eq!(state(), "shut off");
    sql(&app, "UPDATE machine_maintenance SET paused=false").await;

    // A release while it was off: its compiled code goes at the next start.
    inventory::refresh(&app).await.unwrap();
    let a = project(&app, "A").await;
    lease::clear(&app, a).await.unwrap();
    assert_eq!(
        fact(&app, old, "cardinality(to_clear)").await.as_deref(),
        Some("1")
    );
    assert_eq!(wake(&app, old, &target).await.unwrap(), Ok(true));
    assert_eq!(
        fact(&app, old, "cardinality(to_clear)").await.as_deref(),
        Some("0")
    );

    // The name was given to another VM: that one is not touched.
    inventory::refresh(&app).await.unwrap();
    set(&app, json!({"box-vm":domain(&app, host, TWO, "running")}));
    assert_eq!(check(old).await, "running");

    // Installed anew in the same VM, the guest is a new machine. The old
    // record is offline and cannot shut its loan down; the link moves over.
    set(
        &app,
        json!({"box-vm":domain(&app, "new.example.ts.net", ONE, "running")}),
    );
    let marker = app.cfg.state.join("offline").join(host);
    fs::write(marker, "").unwrap();
    let new = peer(&app, "new").await;
    assert_eq!(check(old).await, "running");
    id(&app, "new.example.ts.net", ONE);
    pass(&app).await.unwrap();
    assert_eq!(fact(&app, old, "domain").await, None);
    assert_eq!(fact(&app, new, "domain").await.as_deref(), Some("box-vm"));
    assert_eq!(calls(&app, "shutdown"), ["box-vm"]);
}

/// What stays in /tmp is never the next project's to read: a VM is started
/// anew for it, once, and any other machine is withheld.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_clears_what_stays_in_tmp() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::a_restart_clears_what_stays_in_tmp").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    hypervisor(&app, json!({"box-vm":domain(&app, host, ONE, "running")}));
    let root = app.cfg.state.join("boxes").join(host);
    let stuck = root.join("tmp/example-job");
    let locked = |mode| fs::set_permissions(&stuck, fs::Permissions::from_mode(mode)).unwrap();
    // A folder its owner cannot move or empty stands for one with a mount in it.
    let leave = async |caller: &super::super::Caller| {
        borrow(caller, "Pool").await.unwrap();
        fs::create_dir_all(&stuck).unwrap();
        fs::write(stuck.join("output"), "private").unwrap();
        locked(0o500);
        sqlx::query("UPDATE runs SET cancel_requested=true WHERE id=$1")
            .bind(caller.run)
            .execute(&app.db)
            .await
            .unwrap();
        app.changed();
        tokio::time::timeout(Duration::from_secs(150), async {
            while lease_held(&app, machine).await {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        settled(machine).await;
    };
    let check = async || {
        let revision = fact(&app, machine, "revision").await.unwrap();
        manage::recheck(&app, machine, revision.parse().unwrap())
            .await
            .unwrap()
    };
    let (halt, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let a = project(&app, "A").await;
    let found = ["path added: /tmp/example-job"];

    // Nobody knows a VM for it: a person decides.
    leave(&turn(&app, a).await).await;
    assert_eq!(check().await, found);
    assert!(stuck.exists() && calls(&app, "shutdown").is_empty());

    // Linked, the next look starts it anew. This VM's start clears /tmp.
    at_start(&app, &clears(&root));
    id(&app, host, ONE);
    sql(
        &app,
        "UPDATE test_boxes SET vm_checked=now()-interval '2 hours'",
    )
    .await;
    pass(&app).await.unwrap();
    until(&app, machine, "domain", "box-vm").await;
    assert!(check().await.is_empty());
    assert_eq!(fact(&app, machine, "state").await.as_deref(), Some("idle"));
    assert!(!stuck.exists() && calls(&app, "start") == ["box-vm"]);

    // One that keeps its /tmp is started anew once, and then withheld.
    at_start(&app, ":");
    leave(&turn(&app, a).await).await;
    assert_eq!(
        fact(&app, machine, "state").await.as_deref(),
        Some("needs_look")
    );
    assert_eq!(calls(&app, "start").len(), 2);
    assert_eq!(check().await, found);
    assert_eq!(calls(&app, "start").len(), 2);
    assert!(calls(&app, "destroy").is_empty());
    locked(0o700);
    halt.send(true).unwrap();
    agent.await.unwrap();
}
/// What the fake hypervisor does first when it starts a VM.
fn at_start(app: &App, effect: &str) {
    let virsh = app.cfg.state.join("virsh");
    let real = app.cfg.state.join("virsh-fixture");
    if !real.exists() {
        fs::rename(&virsh, &real).unwrap();
    }
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *' start '*) {effect} ;; esac\nexec '{}' \"$@\"\n",
        real.display()
    );
    let next = app.cfg.state.join("virsh-next");
    fs::write(&next, script).unwrap();
    fs::set_permissions(&next, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(next, virsh).unwrap();
}
/// A boot that clears /tmp.
fn clears(root: &Path) -> String {
    format!(
        "[ ! -e '{0}' ] || chmod -R u+w '{0}'; rm -rf '{0}'",
        root.join("tmp").display()
    )
}

/// A restart that stops half way never leaves the machine to a person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_restart_goes_on() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::an_interrupted_restart_goes_on").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    id(&app, host, ONE);
    hypervisor(&app, json!({"box-vm":domain(&app, host, ONE, "running")}));
    let root = app.cfg.state.join("boxes").join(host);
    at_start(&app, &clears(&root));
    let (halt, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    until(&app, machine, "domain", "box-vm").await;
    let withhold = async || {
        let revision: i64 = sqlx::query_scalar(
            "UPDATE test_boxes SET state='needs_look',look='{\"reason\":\"changes\"}',
                revision=revision+1 WHERE machine_id=$1 RETURNING revision",
        )
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap();
        revision
    };
    let revision = withhold().await;
    assert!(
        manage::recheck(&app, machine, revision)
            .await
            .unwrap()
            .is_empty()
    );
    let stuck = root.join("tmp/example-job");
    let leave = async || {
        fs::create_dir_all(&stuck).unwrap();
        fs::write(stuck.join("output"), "private").unwrap();
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500)).unwrap();
        withhold().await
    };
    let off = async || {
        tokio::time::timeout(Duration::from_secs(60), async {
            while domains(&app)["box-vm"]["state"] != "shut off" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    };
    let recovered = async |restarts: usize| {
        until(&app, machine, "state", "idle").await;
        settled(machine).await;
        assert!(!stuck.exists());
        assert_eq!(domains(&app)["box-vm"]["state"], "running");
        assert_eq!(calls(&app, "shutdown").len(), restarts);
    };

    // The start fails, and so does the one try more: the usual retry goes on.
    inject(&app, json!({"start":["refuse", "refuse"]}));
    let revision = leave().await;
    let found = manage::recheck(&app, machine, revision).await.unwrap();
    assert!(
        found.iter().any(|line| line == lease::NO_ANSWER),
        "{found:?}"
    );
    assert_eq!(domains(&app)["box-vm"]["state"], "shut off");
    assert_eq!(
        fact(&app, machine, "look->>'retry_minutes'")
            .await
            .as_deref(),
        Some("1")
    );
    sql(&app, HOUR_AGO).await;
    lease::poke();
    recovered(1).await;

    // The app goes down between the shutdown and the start.
    at_start(&app, "sleep 600");
    let revision = leave().await;
    let process = tokio::runtime::Runtime::new().unwrap();
    let options = (*app.db.connect_options()).clone();
    let mut doomed = app.clone();
    process.spawn(async move {
        doomed.db = sqlx::PgPool::connect_with(options).await.unwrap();
        manage::recheck(&doomed, machine, revision).await
    });
    off().await;
    process.shutdown_background();
    settled(machine).await;
    assert_eq!(domains(&app)["box-vm"]["state"], "shut off");
    at_start(&app, &clears(&root));
    sql(&app, HOUR_AGO).await;
    lease::poke();
    recovered(2).await;

    // The page is closed meanwhile.
    at_start(&app, &format!("sleep 3; {}", clears(&root)));
    let revision = leave().await;
    tokio::select! {
        found = manage::recheck(&app, machine, revision) => panic!("too soon: {:?}", found.is_ok()),
        () = off() => {}
    }
    recovered(3).await;
    halt.send(true).unwrap();
    agent.await.unwrap();
}
async fn lease_held(app: &App, machine: Uuid) -> bool {
    sqlx::query_scalar("SELECT EXISTS(SELECT FROM box_leases WHERE machine_id=$1)")
        .bind(machine)
        .fetch_one(&app.db)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loans_and_shutdowns_take_turns() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::loans_and_shutdowns_take_turns").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    id(&app, host, ONE);
    hypervisor(&app, json!({"box-vm":domain(&app, host, ONE, "running")}));
    let (halt, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    until(&app, machine, "domain", "box-vm").await;
    let running = || domains(&app)["box-vm"]["state"] == "running";
    let a = project(&app, "A").await;

    // Whoever is first, the borrower ends up with a machine that runs, and a
    // shutdown never touches a loan.
    for lead in [0, 0, 150] {
        idle_long(&app).await;
        let caller = turn(&app, a).await;
        let off = async {
            tokio::time::sleep(Duration::from_millis(150 - lead)).await;
            stop(&app, machine).await.unwrap();
        };
        let loan = async {
            tokio::time::sleep(Duration::from_millis(lead)).await;
            borrow(&caller, "Pool").await.unwrap();
        };
        tokio::join!(off, loan);
        assert!(running());
        idle_long(&app).await;
        stop(&app, machine).await.unwrap();
        pass(&app).await.unwrap();
        settled(machine).await;
        assert!(running(), "a loan keeps its machine");
        release(&caller).await;
    }

    // Two loans at once start it once.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    assert!(!running());
    let before = calls(&app, "start").len();
    let (one, two) = (turn(&app, a).await, turn(&app, a).await);
    let handed = |caller| async move {
        borrow(caller, "Pool").await.unwrap();
        release(caller).await;
    };
    tokio::join!(handed(&one), handed(&two));
    assert_eq!(calls(&app, "start").len(), before + 1);
    halt.send(true).unwrap();
    agent.await.unwrap();

    // After a restart in the middle of a start, the loan and then the rule go on.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    let caller = turn(&app, a).await;
    let request = || Request::Take {
        name: Some("Pool".into()),
        image: None,
        platform: None,
        capabilities: vec![],
        minutes: 30,
        why: "Restart".into(),
        request_key: Uuid::from_u128(7),
    };
    caller.handle(request()).await.unwrap();
    let (queued, _) = lease::candidates(&app.db).await.unwrap()[0];
    assert!(lease::promote(&app.db, queued, machine).await.unwrap());
    starting(&app, machine).await.unwrap();
    let reply = caller.handle(request()).await.unwrap();
    assert_eq!(
        (&reply["state"], &reply["message"]),
        (&json!("preparing"), &json!("Starting Pool"))
    );
    let (halt, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    wait_status(&caller, "held").await;
    assert!(running());
    assert_eq!(
        fact(&app, machine, "power").await.as_deref(),
        Some("running")
    );
    release(&caller).await;
    idle_long(&app).await;
    pass(&app).await.unwrap();
    until(&app, machine, "power", "off").await;
    assert!(calls(&app, "destroy").is_empty());
    halt.send(true).unwrap();
    agent.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_start_uses_the_next_machine_then_waits() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::a_failed_start_uses_the_next_machine_then_waits").await
    else {
        return;
    };
    let spare = peer(&app, "spare").await;
    let vms = |memory: u64| {
        let mut pool = domain(&app, "box.example.ts.net", ONE, "shut off");
        pool["memory_mb"] = json!(memory);
        json!({"box-vm":pool,
            "spare-vm":domain(&app, "spare.example.ts.net", TWO, "shut off")})
    };
    hypervisor(&app, vms(1024));
    inventory::refresh(&app).await.unwrap();
    choose(&app, machine, "box-vm").await.unwrap();
    choose(&app, spare, "spare-vm").await.unwrap();
    let (halt, listen) = watch::channel(false);
    let agent = tokio::spawn(driver(app.clone(), listen));
    let a = project(&app, "A").await;

    // One refusal is tried again at once.
    inject(&app, json!({"start":"refuse"}));
    let caller = turn(&app, a).await;
    let take = |name: Option<&str>| Request::Take {
        name: name.map(Into::into),
        image: None,
        platform: Some("linux".into()),
        capabilities: vec![],
        minutes: 30,
        why: "Start".into(),
        request_key: Uuid::from_u128(8),
    };
    caller.handle(take(Some("Pool"))).await.unwrap();
    wait_status(&caller, "held").await;
    assert_eq!(calls(&app, "start"), ["box-vm", "box-vm"]);
    assert!(looks(&app).await.unwrap().is_empty());
    release(&caller).await;
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();

    // Any machine will do: the first refuses twice, the other one is used.
    inject(&app, json!({"start":["refuse","refuse"]}));
    let caller = turn(&app, a).await;
    caller.handle(take(None)).await.unwrap();
    wait_status(&caller, "held").await;
    assert_eq!(calls(&app, "start")[2..], ["box-vm", "box-vm", "spare-vm"]);
    assert_eq!(looks(&app).await.unwrap(), ["reset_failed"]);
    release(&caller).await;

    // After an hour, and not before, the server tries again by itself.
    pass(&app).await.unwrap();
    settled(machine).await;
    assert_eq!(calls(&app, "start").len(), 5);
    sql(&app, HOUR_AGO).await;
    pass(&app).await.unwrap();
    until(&app, machine, "state", "idle").await;
    settled(machine).await;
    assert_eq!(calls(&app, "start").len(), 6);

    // Only this machine will do: the request waits, says why, and gets it.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    inject(&app, json!({"start":["refuse","refuse"]}));
    let caller = turn(&app, a).await;
    caller.handle(take(Some("Pool"))).await.unwrap();
    until(&app, machine, "state", "needs_look").await;
    settled(machine).await;
    let reply = caller.handle(take(Some("Pool"))).await.unwrap();
    assert_eq!(
        (&reply["state"], &reply["message"]),
        (&json!("waiting"), &json!("The machine did not start."))
    );
    let turns: i64 = sqlx::query_scalar("SELECT count(*) FROM ops_requests")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(turns, 0, "no DevOps turn");
    sql(&app, HOUR_AGO).await;
    pass(&app).await.unwrap();
    wait_status(&caller, "held").await;
    assert!(looks(&app).await.unwrap().is_empty());
    release(&caller).await;

    // So does a machine whose setup failed and that is off since.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    inventory::refresh(&app).await.unwrap();
    sql(
        &app,
        "UPDATE test_boxes SET state='needs_look',revision=revision+1,
            look='{\"reason\":\"access\",\"repair\":\"blocked\",\"at\":0}' WHERE domain='box-vm';
         INSERT INTO box_repairs(machine_id,revision,reason,tools,observed_at,next_probe)
            SELECT machine_id,revision,'access','{}',now(),now() FROM test_boxes WHERE domain='box-vm'",
    )
    .await;
    super::super::repair::poll(&app).await.unwrap();
    settled(machine).await;
    assert_eq!(calls(&app, "start").len(), 9);
    sql(
        &app,
        "UPDATE box_repairs SET observed_at=now()-interval '1 hour'",
    )
    .await;
    lease::poke();
    until(&app, machine, "state", "idle").await;
    settled(machine).await;
    assert_eq!(calls(&app, "start").len(), 10);

    // Started by hand, a machine that was withheld is back at once.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    failed(&app, machine, &Stop::Refused("start"))
        .await
        .unwrap();
    Command::new(app.cfg.state.join("virsh"))
        .args(["-c", "qemu:///system", "start", "--domain", "box-vm"])
        .status()
        .unwrap();
    inventory::refresh(&app).await.unwrap();
    pass(&app).await.unwrap();
    until(&app, machine, "state", "idle").await;
    settled(machine).await;

    // More than this server can carry: the work waits, and that is no fault.
    idle_long(&app).await;
    stop(&app, machine).await.unwrap();
    let before = calls(&app, "start").len();
    set(&app, vms(1 << 40));
    let caller = turn(&app, a).await;
    caller.handle(take(Some("Pool"))).await.unwrap();
    until(&app, machine, "start_after>now()", "true").await;
    settled(machine).await;
    let reply = caller.handle(take(Some("Pool"))).await.unwrap();
    assert_eq!(reply["message"], Stop::Memory.message());
    assert_eq!(calls(&app, "start").len(), before);
    assert!(looks(&app).await.unwrap().is_empty());
    set(&app, vms(1024));
    sql(&app, "UPDATE test_boxes SET start_after='-infinity'").await;
    lease::poke();
    wait_status(&caller, "held").await;
    release(&caller).await;
    halt.send(true).unwrap();
    agent.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_started_machine_that_refuses_is_tried_hourly_and_shut_down() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::a_started_machine_that_refuses_is_tried_hourly_and_shut_down").await
    else {
        return;
    };
    let host = "box.example.ts.net";
    id(&app, host, ONE);
    hypervisor(&app, json!({"box-vm":domain(&app, host, ONE, "running")}));
    pass(&app).await.unwrap();
    failed(&app, machine, &Stop::Unreached(Fault::NoAnswer))
        .await
        .unwrap();
    // It shows up late, and does not let the server in.
    let home = app.cfg.state.join("boxes").join(host).join("home");
    fs::rename(&home, home.with_file_name("away")).unwrap();
    let tried = "look->>'tried_online'";
    pass(&app).await.unwrap();
    until(&app, machine, tried, "true").await;
    settled(machine).await;
    let at = fact(&app, machine, "look->>'at'").await;
    // Not again before its hour, and nobody uses it.
    idle_long(&app).await;
    pass(&app).await.unwrap();
    until(&app, machine, "power", "off").await;
    settled(machine).await;
    assert_eq!(fact(&app, machine, "look->>'at'").await, at);
    assert!(calls(&app, "start").is_empty());
    // Let in again, it is back with the next try.
    fs::rename(home.with_file_name("away"), &home).unwrap();
    sql(&app, HOUR_AGO).await;
    pass(&app).await.unwrap();
    until(&app, machine, "state", "idle").await;
    settled(machine).await;
}

/// The dev check of a machine with images waits for memory, as one without does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dev_check_waits_for_memory() {
    let Some((_cluster, app, machine)) =
        fixture("power::tests::a_dev_check_waits_for_memory").await
    else {
        return;
    };
    let vm = |memory: u64| {
        let mut vm = domain(&app, "box.example.ts.net", ONE, "shut off");
        vm["memory_mb"] = json!(memory);
        vm["snapshots"] = json!({"sf-fresh-1":{"state":"shutoff","created":1}});
        json!({"box-vm":vm})
    };
    hypervisor(&app, vm(1 << 40));
    inventory::refresh(&app).await.unwrap();
    choose(&app, machine, "box-vm").await.unwrap();
    sql(
        &app,
        "UPDATE test_boxes SET reset='snapshots';
         INSERT INTO box_images(machine_id,kind,gen,snapshot,state)
            SELECT machine_id,'fresh',1,'sf-fresh-1','current' FROM test_boxes",
    )
    .await;
    let a = project(&app, "A").await;
    let check = exclusion::begin(&app.db, machine).await.unwrap();
    let room = async {
        until(&app, machine, "start_after>now()", "true").await;
        assert!(calls(&app, "start").is_empty());
        set(&app, vm(1024));
    };
    let (claim, ()) = tokio::join!(check.paired(&app, a), room);
    assert!(claim.unwrap().is_some());
    assert_eq!(calls(&app, "start"), ["box-vm"]);
    assert!(looks(&app).await.unwrap().is_empty());
}
