//! Whose machines a turn reaches, against a real database. Connections and
//! commands are covered by `tests/ssh_broker.py`.
use super::*;
use crate::{Config, connections::Access, test_db::Cluster};
use clap::Parser;
use sqlx::PgPool;
use tokio::sync::broadcast;

const ADMIN: &str = "admin@example.test";
const MEMBER: &str = "member@example.test";

fn app(db: PgPool) -> App {
    App {
        cfg: Arc::new(Config::parse_from(["subfloord", "--state", "/nonexistent"])),
        db,
        events: broadcast::channel(4).0,
        input: Arc::default(),
        permissions: watch::channel(()).0,
        markdown: Arc::default(),
        access: Arc::new(std::sync::RwLock::new(Access {
            owner: "local".into(),
            host: None,
            port: None,
            operators: false,
        })),
        harness: Arc::default(),
    }
}

async fn exec(app: &App, sql: &str) {
    sqlx::raw_sql(sql).execute(&app.db).await.unwrap();
}

/// A running turn's grant, as `jobs` builds it.
async fn grant(app: &App, login: &str, project: &str, role: &str, kind: &str) -> Option<Grant> {
    let (conversation, run, project): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "WITH c AS (INSERT INTO conversations(project_id,owner_login,role,title)
            SELECT id,$2,$3,'chat' FROM projects WHERE name=$1 RETURNING id,project_id)
         INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
         SELECT id,$4,'request','true','true','running' FROM c
         RETURNING conversation_id,id,(SELECT project_id FROM c)",
    )
    .bind(project)
    .bind(login)
    .bind(role)
    .bind(kind)
    .fetch_one(&app.db)
    .await
    .unwrap();
    Grant::new(app, login, project, conversation, run, role, kind)
        .await
        .unwrap()
}

async fn go(turn: &Turn, tool: &str, args: Value) -> Reply {
    tokio::time::timeout(
        Duration::from_secs(30),
        turn.call(tool, &Uuid::new_v4().to_string(), args),
    )
    .await
    .unwrap_or_else(|_| panic!("example {tool} command did not finish"))
}

async fn ops_grant(app: &App, login: &str, project: Option<Uuid>) -> Grant {
    let (conversation, run): (Uuid, Uuid) = sqlx::query_as(
        "WITH chat AS (
            INSERT INTO conversations(project_id,owner_login,role,title)
            VALUES($1,$2,'OPS','example') RETURNING id
         ), work AS (
            INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,setup_grant)
            SELECT chat.id,'ask','example','true','true','running',m.grant_id
            FROM chat LEFT JOIN members m ON m.project_id=$1 AND m.login=$2
            RETURNING id,conversation_id
         ), request AS (
            INSERT INTO ops_requests(request_id,payload_hash,run_id)
            SELECT gen_random_uuid(),sha256('example'),id FROM work
         )
         SELECT conversation_id,id FROM work",
    )
    .bind(project)
    .bind(login)
    .fetch_one(&app.db)
    .await
    .unwrap();
    Grant::new(app, login, project, conversation, run, "OPS", "ask")
        .await
        .unwrap()
        .unwrap()
}

#[test]
fn a_turn_reaches_only_its_projects_machines() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("broker database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let app = app(cluster.pool("postgres").await);
        sqlx::migrate!().run(&app.db).await.unwrap();
        // Two projects. The first has Builder (current), Spare and Box, the
        // second Elsewhere. No address here is a tailnet one.
        exec(
            &app,
            &format!(
                "ALTER TABLE projects DROP CONSTRAINT active_assignment;
                 INSERT INTO dev_machines(name,kind,address,platform) VALUES
                    ('Builder','tailscale','builder.example.com','linux'),
                    ('Spare','tailscale','spare.example.com','windows'),
                    ('Box','tailscale','box.example.com','linux'),
                    ('Elsewhere','tailscale','elsewhere.example.com','linux');
                 INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines ON CONFLICT DO NOTHING;
                 INSERT INTO test_boxes(machine_id,reset,platform,peer_id,live,online)
                    SELECT id,'rolling',platform,'fixture-box',true,true FROM dev_machines WHERE name='Box';
                 INSERT INTO projects(path,name,mode,dev,verify,machine_id)
                    SELECT '/nowhere/'||p,p,'small','true','true',m.id
                    FROM (VALUES ('one','Builder'),('two','Elsewhere')) v(p,n) JOIN dev_machines m ON m.name=n;
                 INSERT INTO project_environments(project_id,machine_id)
                    SELECT p.id,m.id FROM projects p JOIN dev_machines m
                    ON m.name='Local' OR (p.name='two')=(m.name='Elsewhere');
                 INSERT INTO operators(login) VALUES('{ADMIN}'),('{MEMBER}');
                 INSERT INTO members(project_id,login,role)
                    SELECT id,'{ADMIN}','admin' FROM projects UNION ALL
                    SELECT id,'{MEMBER}','user' FROM projects WHERE name='one'"
            ),
        )
        .await;

        // The second project has no assignment for Box. It can borrow it,
        // but gets no access to the first project's private devices.
        let other = grant(&app, ADMIN, "two", "DEV", "build").await.unwrap();
        assert_eq!(other.names, ["Box", "Elsewhere"]);
        let boxes = go(&Turn::new(&other), BOX, json!({"action":"list"})).await;
        assert!(boxes.ok && boxes.text.contains("Box"));
        // Every project role gets them in chats, in an Ask too.
        for role in ["ADM", "PLN", "REV", "DEV"] {
            assert!(grant(&app, ADMIN, "one", role, "ask").await.is_some(), "{role}");
        }
        let admin = grant(&app, ADMIN, "one", "DEV", "build").await.unwrap();
        let member = grant(&app, MEMBER, "one", "DEV", "sprint").await.unwrap();
        assert_eq!(admin.marker(), "\nmachines, shared test box, desktop");
        let turn = Turn::new(&admin);
        let list = go(&turn, RUN, json!({})).await;
        assert_eq!(
            (list.ok, list.text.lines().next().unwrap()),
            (true, "This project's machines: Box (linux test box), Builder (linux), Spare (windows).")
        );
        // A member's work reaches the current machine and the boxes.
        let theirs = Turn::new(&member);
        let members = "This project's machines: Box (linux test box), Builder (linux).";
        let list = go(&theirs, RUN, json!({})).await;
        assert_eq!(list.text.lines().next(), Some(members));
        assert!(list.text.contains("Box · free"), "{list:?}");
        // Their machines have no Windows desktop; the admin's do.
        assert!(!theirs.handles(DESKTOP) && turn.handles(DESKTOP) && turn.specs().len() == 4);
        for name in ["Spare", "Elsewhere", "Local", "builder.example.com", "192.0.2.1", "root@Builder"] {
            let reply = go(&theirs, RUN, json!({"machine":name,"command":"true"})).await;
            assert_eq!((reply.ok, reply.text), (false, format!("No such machine here. {members}")), "{name}");
        }
        // Nobody reaches another project's machine or this server.
        for name in ["Elsewhere", "Local"] {
            let reply = go(&turn, RUN, json!({"machine":name,"command":"true"})).await;
            assert!(!reply.ok && reply.text.starts_with("No such machine here."), "{name}");
        }
        // A pool command checks the live tag before it can join the queue.
        let reply = go(&turn, RUN, json!({"machine":"box","command":"true"})).await;
        assert!(!reply.ok, "{reply:?}");
        // The address is checked before anything connects, and the attempt stays on record.
        let reply = go(&turn, RUN, json!({"machine":"builder","command":"make all"})).await;
        assert_eq!(
            (reply.ok, reply.text),
            (false, format!("The host cannot use Builder now. {}", crate::runner::dev::NOT_TAILNET))
        );
        let kept: Vec<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT machine,login,role,command,state FROM machine_commands ORDER BY id",
        )
        .fetch_all(&app.db)
        .await
        .unwrap();
        let row = |machine: &str, command: &str| {
            (machine.into(), ADMIN.into(), "DEV".into(), command.into(), "refused".into())
        };
        assert_eq!(kept, [row("Builder", "make all")]);
        // Bad fields run nothing.
        for (tool, args, text) in [
            (RUN, json!({"machine":"Builder"}), RUN_FIELDS),
            (RUN, json!({"machine":"Builder","command":"true","host":"x"}), RUN_FIELDS),
            (RUN, json!({"machine":"Builder","command":"x".repeat(MAX_COMMAND + 1)}), LONG),
            (OUTPUT, json!({"id":"x"}), OUTPUT_FIELDS),
            (BOX, json!({"action":"sell"}), BOX_FIELDS),
        ] {
            assert_eq!(go(&turn, tool, args).await.text, text);
        }
        // An id means something only in the turn that started the command.
        let id: i64 = sqlx::query_scalar("SELECT max(id) FROM machine_commands").fetch_one(&app.db).await.unwrap();
        let mine = go(&turn, OUTPUT, json!({"id":id,"wait_seconds":0})).await;
        assert!(mine.text.starts_with("The host cannot use Builder now."), "{mine:?}");
        assert_eq!(go(&theirs, OUTPUT, json!({"id":id})).await.text, UNKNOWN);
        // A repeated call answers as it did; an open or foreign one is refused.
        let first = turn.call(RUN, "again", json!({})).await;
        assert_eq!(turn.replay("again"), first);
        assert_eq!(theirs.replay("again").text, DUPLICATE);

        // The same guest under an older dev-target ID cannot be used as
        // a private command route or checked alongside a pool operation.
        use boxes::exclusion;
        let (machine, alias): (Uuid, Uuid) = sqlx::query_as(
            "INSERT INTO box_aliases SELECT m.id,b.machine_id FROM dev_machines m CROSS JOIN test_boxes b
             WHERE m.name='Spare' RETURNING box_id,machine_id"
        ).fetch_one(&app.db).await.unwrap();
        assert_eq!(go(&turn, RUN, json!({})).await.text.lines().next(), Some(members));
        exec(&app, &format!(
            "INSERT INTO box_leases(machine_id,holder_kind,run_id,phase,until,heartbeat_until)
             VALUES ('{machine}','run','{}','held',now()+interval '1 minute',now()+interval '1 minute')",
             admin.run)).await;
        let held = admin.machines().await.unwrap().into_iter().find(|m| m.test_box).unwrap();
        assert!(held.lease.is_some() && admin.still(&held).await);
        let inspection = held.machine.ready(
            &app, exclusion::Work::Request, Some(admin.run), admin.project, false, true,
            || async { Ok(()) },
        ).await.expect("the holder can inspect its box");
        assert!(inspection.finish(&app).await.unwrap().get("available").is_some());
        assert!(exclusion::begin(&app.db, alias).await.is_err());
        let setup = exclusion::Work::Setup { run: Some(admin.run), token: Uuid::new_v4() };
        let try_setup = || async { Ok(setup.reserve(&app.db, alias, Some(admin.run)).await?) };
        let denied = tokio::time::timeout(Duration::from_secs(6), exclusion::brief(try_setup))
            .await.expect("setup answers while this run holds its own lease");
        assert!(denied.is_err_and(|e| e.is::<crate::runner::dev::MachineBusy>()));
        // A new lease for the same run is not permission to dispatch a
        // command admitted under the previous lease.
        exec(&app, "UPDATE box_leases SET id=gen_random_uuid()").await;
        assert!(!admin.still(&held).await);
        exec(&app, "DELETE FROM box_leases").await;
        let command = exclusion::reserve_command(&app, alias, admin.run, true, || async { Ok(()) })
            .await.unwrap();
        let denied = tokio::time::timeout(Duration::from_secs(6), exclusion::brief(try_setup))
            .await.expect("setup answers while this run holds its own command");
        assert!(denied.is_err_and(|e| e.is::<crate::runner::dev::MachineBusy>()));
        drop(command);
        let check = exclusion::begin(&app.db, alias).await.unwrap();
        assert!(exclusion::checking(machine) && exclusion::checking(alias));
        assert_eq!(exclusion::peer(alias).as_deref(), Some("fixture-box"));
        assert!(exclusion::begin(&app.db, machine).await.is_err());
        drop(check);
        let claim = boxes::lease::Claim::take(machine).unwrap();
        assert!(exclusion::begin(&app.db, alias).await.is_err());
        drop(claim);
        exec(&app, &format!("UPDATE machine_maintenance SET paused=true WHERE machine_id='{alias}'")).await;
        assert!(exclusion::begin(&app.db, machine).await.is_err());
        exec(&app, "UPDATE machine_maintenance SET paused=false").await;
        exec(&app, "UPDATE test_boxes SET live=false").await;
        assert!(exclusion::begin(&app.db, alias).await.is_err());
        assert_eq!(go(&turn, RUN, json!({})).await.text, "This project's machines: Builder (linux).");

        exec(&app, "UPDATE machine_maintenance SET paused=true WHERE machine_id=(SELECT id FROM dev_machines WHERE name='Builder')").await;
        let reply = go(&turn, RUN, json!({"machine":"Builder","command":"true"})).await;
        assert_eq!(reply.text, "Builder is paused.");
        exec(&app, "UPDATE machine_maintenance SET paused=false,setup_until=now()+interval '1 minute'").await;
        let reply = go(&turn, RUN, json!({"machine":"Builder","command":"true"}));
        tokio::pin!(reply);
        assert!(tokio::time::timeout(Duration::from_secs(1), &mut reply).await.is_err());
        assert!(sqlx::query_scalar::<_, bool>("SELECT machine_wait_since IS NOT NULL FROM runs WHERE id=$1")
            .bind(admin.run).fetch_one(&app.db).await.unwrap());
        exec(&app, "UPDATE machine_maintenance SET setup_until='-infinity'").await;
        let reply = reply.await;
        assert_eq!(reply.text, format!("The host cannot use Builder now. {}", crate::runner::dev::NOT_TAILNET));

        // The person loses the project, or the run ends: nothing is left.
        exec(&app, &format!("DELETE FROM members WHERE login='{MEMBER}'")).await;
        assert_eq!(go(&theirs, RUN, json!({})).await.text, ENDED);
        assert!(!go(&theirs, BOX, json!({"action":"take"})).await.ok);
        exec(&app, &format!("UPDATE runs SET cancel_requested=true WHERE id='{}'", admin.run)).await;
        assert_eq!(go(&turn, RUN, json!({"machine":"Builder","command":"true"})).await.text, ENDED);

        // What a stopped server left open ends as unknown.
        exec(&app, "UPDATE machine_commands SET state='running',finished_at=NULL").await;
        recover(&app).await.unwrap();
        let lost: i64 = sqlx::query_scalar("SELECT count(*) FROM machine_commands WHERE state='lost' AND finished_at IS NOT NULL")
            .fetch_one(&app.db).await.unwrap();
        assert!(lost > 0);

        // Which jobs carry the tools.
        for provider in ["codex", "claude", "opencode"] {
            let mut job = crate::runner::test_job("build", provider, false);
            assert!(offered(&job).is_none());
            job.machines = Some(admin.clone());
            for kind in ["ask", "build", "sprint", "plan", "review", "conclusion"] {
                job.kind = kind.into();
                assert!(offered(&job).is_some(), "{kind}");
            }
            for kind in ["ops", "snapshot", "research"] {
                job.kind = kind.into();
                assert!(offered(&job).is_none(), "{kind}");
            }
            // The verification of finished work reads the candidate like REV
            // and tries it on a machine.
            job.kind = "review".into();
            job.verifying = true;
            assert!(offered(&job).is_some());
            job.verifying = false;
            job.kind = "build".into();
            job.bot_pr = true;
            assert!(offered(&job).is_none());
        }
    });
}

#[tokio::test]
async fn pool_windows_commands_and_desktops_share_the_checkout() {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
    let Some(state) = std::env::var_os("SF_BROKER_EXAMPLE") else {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let executable = temp.path().join("example-ssh");
        fs::write(
            &executable,
            r#"#!/usr/bin/python3
import base64, json, os, re, shlex, sys, time
from pathlib import Path
if sys.argv[1:3] == ["status", "--json"]:
    print(Path(__file__).with_name("example-status").read_text())
elif sys.argv[1] == "ssh" and "mac.example.ts.net" in sys.argv[2]:
    print("example Mac only uses approved SSH", file=sys.stderr)
    sys.exit(255)
elif sys.argv[-1] == "dos-win-mcp attach":
    for line in sys.stdin:
        call = json.loads(line)
        if "id" in call:
            print(json.dumps({"jsonrpc":"2.0","id":call["id"],"result":{
                "tools":[{"name":"example_control","description":"Example action"}],
                "content":[{"type":"text","text":"example desktop"}]}}), flush=True)
else:
    script = sys.argv[-1]
    if script.startswith("python -IS "):
        os.environ["HOME"] = str(Path(__file__).with_name("example-guest"))
        os.execv(sys.executable, [sys.executable, *shlex.split(script)[1:]])
    windows = "-EncodedCommand" in script
    if windows:
        script = base64.b64decode(script.split()[-1]).decode("utf-16le")
        assert re.search(r"\$q\s*=\s*\$input", script) and "$q.MoveNext()" in script
    if "while ($q.MoveNext()) {}" in script or "exec /bin/cat >/dev/null" in script:
        platform = "windows" if windows else "macos"
        if windows:
            assert "SetThreadExecutionState(2147483649)" in script
        else:
            assert '/usr/bin/caffeinate -i -w "$$"' in script
        Path(__file__).with_name("example-awake-" + platform).write_text(str(os.getpid()))
        sys.stdin.read()
        sys.exit(0)
    match = re.search(r"SF(?:EXIT)?-[a-f0-9]{32}", script)
    if not match:
        sys.exit(0)
    marker = match[0]
    if script.startswith("echo " + marker):
        print(marker + " start", file=sys.stderr, flush=True)
        print("os\ttool=git\ndone\tok", flush=True)
        print(marker + " 0", file=sys.stderr, flush=True)
        sys.exit(0)
    print(marker + " start", flush=True)
    if windows:
        wrapper = []
        for line in sys.stdin:
            if line.strip() == marker + " run end":
                break
            wrapper.append(line.strip())
        script = base64.b64decode("".join(wrapper), validate=True).decode("utf-8")
        helper = []
        for line in sys.stdin:
            if line.strip() == marker + " helper end":
                break
            helper.append(line.strip())
        support = base64.b64decode("".join(helper), validate=True).decode("utf-8")
        assert "$definition.Principal.RunLevel = 0 # Limited" in support
        prepare = False
    lines = []
    for line in sys.stdin:
        if line.strip() == marker:
            break
        if windows and line.strip() == marker + " prepare":
            prepare = True
            continue
        if windows and line.strip().startswith(marker + " work "):
            continue
        lines.append(line)
    if windows:
        assert all(len(line.rstrip("\n")) <= 1000 for line in lines), lines
        command = base64.b64decode("".join(lines).replace("\n", ""), validate=True).decode("utf-8")
        print(marker + " read", flush=True)
        assert sys.stdin.readline().rstrip("\n") == marker + " go"
        if prepare:
            with Path(__file__).with_name("example-prepared").open("a") as out:
                out.write(marker + "\n")
            print("\n" + marker + " prepared", flush=True)
    else:
        command = "".join(lines)
    if "example overlap" in command:
        signal = Path(__file__).with_name("example-overlap")
        signal.touch()
        for _ in range(600):
            if not signal.exists():
                break
            time.sleep(.025)
    if windows and "example admin" in command:
        assert "$admin = $true" in script
    elif windows:
        assert "$admin = $false" in script
    print("example output\n" + marker + " 0", flush=True)
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "environments::broker::tests::pool_windows_commands_and_desktops_share_the_checkout", "--nocapture"])
            .env("SF_BROKER_EXAMPLE", temp.path())
            .env("SF_TAILSCALE", &executable)
            .env("SF_DEV_SSH", &executable)
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let Some(cluster) = Cluster::start_with(&["-c", "log_timezone=Asia/Kolkata"]) else {
        eprintln!("broker database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let state = PathBuf::from(state);
    let status_file = state.join("example-status");
    let mut status = json!({"BackendState":"Running","Self":{"ID":"example-host"},
        "Peer":{"example":{"ID":"example-windows","OS":"windows","Online":true,
            "DNSName":"windows.example.ts.net.","TailscaleIPs":["100.64.0.12"],"Tags":["tag:sf-test"]},
            "example-mac":{"ID":"example-mac","OS":"macos","Online":true,
            "DNSName":"mac.example.ts.net.","Tags":["tag:sf-test"]}}});
    fs::write(&status_file, status.to_string()).unwrap();
    let config = state.join("dev_ssh_config");
    fs::write(
        &config,
        "# subfloor-dev example-win tailscale windows 100.64.0.12
Host example-win
    HostName 100.64.0.12
    User example
    IdentityFile ~/.ssh/example
    IdentitiesOnly yes
# subfloor-dev example-mac tailscale macos mac.example.ts.net
Host example-mac
    HostName mac.example.ts.net
    User example
    IdentityFile ~/.ssh/example
    IdentitiesOnly yes
",
    )
    .unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let mut app = app(cluster.pool("postgres").await);
    app.cfg = Arc::new(Config::parse_from([
        "subfloord",
        "--state",
        state.to_str().unwrap(),
    ]));
    crate::runner::process::configure_disk(&state);
    sqlx::migrate!().run(&app.db).await.unwrap();
    exec(&app, &format!(
        "INSERT INTO operators(login) VALUES('local'),('{ADMIN}'),('{MEMBER}') ON CONFLICT DO NOTHING;
         INSERT INTO projects(path,name,mode,dev,verify) VALUES
            ('/example/one','example-one','small','true','true'),
            ('/example/two','example-two','small','true','true');
         INSERT INTO members(project_id,login,role)
            SELECT id,'{ADMIN}','admin' FROM projects WHERE name='example-one'
            UNION ALL SELECT id,'{MEMBER}','user' FROM projects WHERE name='example-one';
         INSERT INTO dev_machines(name,kind,address,platform,runner) VALUES
            ('example Windows','tailscale','windows.example.ts.net','windows',''),
            ('example old Windows','tailscale','100.64.0.12','windows','example-win'),
            ('example Mac','tailscale','mac.example.ts.net','macos','example-mac'),
            ('example private','tailscale','private.example.ts.net','windows','example-private');
         INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines ON CONFLICT DO NOTHING;
         INSERT INTO test_boxes(machine_id,reset,platform,peer_id,live,online)
            SELECT id,'rolling','windows','example-windows',true,true
            FROM dev_machines WHERE name='example Windows';
         INSERT INTO test_boxes(machine_id,reset,platform,peer_id,live,online)
            SELECT id,'rolling','macos','example-mac',true,true
            FROM dev_machines WHERE name='example Mac';
         INSERT INTO box_aliases(machine_id,box_id)
            SELECT alias.id,box.id FROM dev_machines alias CROSS JOIN dev_machines box
            WHERE alias.name='example old Windows' AND box.name='example Windows';
         UPDATE test_boxes SET state='needs_look',look='{{\"reason\":\"credentials\"}}'
            WHERE platform='windows';
         INSERT INTO project_environments(project_id,machine_id)
            SELECT p.id,m.id FROM projects p CROSS JOIN dev_machines m
            WHERE m.name='Local' OR (p.name='example-two' AND m.name='example private')
            ON CONFLICT DO NOTHING;"
    )).await;
    let project: Uuid = sqlx::query_scalar("SELECT id FROM projects WHERE name='example-one'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    let (stop, listen) = watch::channel(false);
    let driver = tokio::spawn(boxes::driver(app.clone(), listen));
    let adm = grant(&app, ADMIN, "example-one", "ADM", "ask")
        .await
        .unwrap();
    let member = grant(&app, MEMBER, "example-one", "DEV", "build")
        .await
        .unwrap();
    let repo = state.join("example-checkout");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(state.join("example-guest")).unwrap();
    fs::create_dir(state.join("runner-scratch")).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git").current_dir(&repo)
            .args(["-c", "user.name=example", "-c", "user.email=example@example.com"])
            .args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    git(&["init", "-q"]);
    fs::write(repo.join("example.txt"), "example\n").unwrap();
    git(&["add", "example.txt"]);
    git(&["commit", "-qm", "example"]);
    sqlx::query("UPDATE runs SET worktree=$2 WHERE id=$1")
        .bind(member.run).bind(repo.to_str().unwrap()).execute(&app.db).await.unwrap();
    let own = ops_grant(&app, "local", None).await;
    let other = ops_grant(&app, ADMIN, Some(project)).await;
    assert!(own.names.contains(&"example private".into()));
    assert!(!other.names.contains(&"example private".into()));
    let repaired = || fs::read_to_string(state.join("example-prepared")).unwrap_or_default().lines().count();
    for grant in [&adm, &member, &own, &other] {
        let before = repaired();
        let turn = Turn::new(grant);
        assert!(turn.handles(RUN) && turn.handles(DESKTOP) && turn.handles(OUTPUT));
        assert!(turn.handles(BOX));
        let signal = app.cfg.state.join("example-overlap");
        let first = go(&turn, RUN, json!({
            "machine":"example Windows","command":"echo example overlap","wait_seconds":0
        })).await;
        assert!(first.ok, "{first:?}");
        tokio::time::timeout(Duration::from_secs(8), async {
            while !signal.exists() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }).await.expect("the first example command started");
        if grant.run == member.run {
            let sent = tokio::time::timeout(Duration::from_secs(5), go(
                &turn, BOX, json!({"action":"send","machine":"example Windows"}),
            )).await.expect("send does not wait for this turn's running command");
            assert!(sent.ok && sent.text.contains("\"state\":\"put\""), "{sent:?}");
            assert!(signal.exists());
        }
        let (script, desktop) = tokio::join!(
            go(&turn, RUN, json!({"machine":"example Windows","command":"echo example"})),
            go(&turn, DESKTOP, json!({"machine":"example Windows","tool":"example_control"})),
        );
        fs::remove_file(signal).unwrap();
        let id = turn.state.lock().unwrap().started.first().unwrap().id;
        let done = go(&turn, OUTPUT, json!({"id":id})).await;
        assert!(done.ok && done.text.contains("example output"), "{done:?}");
        assert!(script.ok && script.text.contains("example output"), "{script:?}");
        assert!(desktop.ok && desktop.text.contains("example desktop"), "{desktop:?}");
        assert_eq!(repaired(), before + 1);
        let reply = go(&turn, BOX, json!({"action":"release"})).await;
        assert!(reply.ok, "{reply:?}");
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM machine_commands WHERE state='exited'")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(count, 13);
    let turn = Turn::new(&member);
    for platform in ["macos", "windows"] {
        let _ = fs::remove_file(state.join(format!("example-awake-{platform}")));
    }
    for name in ["example Mac", "example Windows"] {
        let response = go(&turn, RUN, json!({"machine":name,"command":"echo example"})).await;
        assert!(response.ok && response.text.contains("example output"), "{response:?}");
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM box_leases WHERE run_id=$1")
        .bind(member.run).fetch_one(&app.db).await.unwrap();
    assert_eq!(count, 2);
    let awake = |platform: &str| {
        let marker = state.join(format!("example-awake-{platform}"));
        fs::read_to_string(marker).ok().is_some_and(|pid| {
            !pid.is_empty() && PathBuf::from(format!("/proc/{pid}")).exists()
        })
    };
    tokio::time::timeout(Duration::from_secs(8), async {
        while !awake("macos") || !awake("windows") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("both boxes are held awake between commands");
    let response = go(&turn, RUN, json!({
        "machine":"example Windows", "command":"echo example admin", "admin":true
    })).await;
    assert!(response.ok && response.text.contains("exit code 0"), "{response:?}");
    exec(&app, "UPDATE box_leases SET until=now()-interval '1 minute' WHERE phase='held'").await;
    boxes::heartbeat(&app, member.run).await;
    let device = member.machines().await.unwrap().into_iter()
        .find(|machine| machine.name == "example Mac").unwrap().machine;
    assert!(device.checking_for(&app.db, Some(member.run)).await.unwrap().unwrap().own_checkout());
    assert!(go(&turn, BOX, json!({"action":"release","machine":"example Mac"})).await.ok);
    tokio::time::timeout(Duration::from_secs(8), async {
        while awake("macos") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("releasing the Mac ends its wake request");
    assert!(awake("windows"));
    let windows = sqlx::query_scalar("SELECT machine_id FROM box_leases WHERE run_id=$1")
        .bind(member.run).fetch_one(&app.db).await.unwrap();
    let claim = boxes::lease::Claim::take(windows).unwrap();
    let pending = go(&turn, RUN, json!({
        "machine":"example Windows","command":"echo example cancelled","wait_seconds":0
    })).await;
    assert!(pending.ok, "{pending:?}");
    tokio::time::timeout(Duration::from_secs(8), async {
        while !sqlx::query_scalar::<_, bool>("SELECT machine_wait_since IS NOT NULL FROM runs WHERE id=$1")
            .bind(member.run).fetch_one(&app.db).await.unwrap()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("the pending command waits for the busy box");
    let id: i64 = sqlx::query_scalar("SELECT max(id) FROM machine_commands WHERE run_id=$1")
        .bind(member.run).fetch_one(&app.db).await.unwrap();
    assert!(!go(&turn, OUTPUT, json!({"id":id,"stop":true})).await.ok);
    let command_state: String = sqlx::query_scalar("SELECT state FROM machine_commands WHERE id=$1")
        .bind(id).fetch_one(&app.db).await.unwrap();
    assert_eq!(command_state, "stopped");
    drop(claim);
    assert!(go(&turn, RUN, json!({"machine":"example Windows","command":"echo example again"})).await.ok);
    assert!(go(&turn, BOX, json!({"action":"release","machine":"example Windows"})).await.ok);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM box_leases")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert!(go(&turn, RUN, json!({"machine":"example Mac","command":"echo example before sleep"})).await.ok);
    exec(&app, "UPDATE test_boxes SET last_seen=NULL WHERE platform='macos'").await;
    status["Peer"]["example-mac"]["Online"] = json!(false);
    status["Peer"]["example-mac"]["LastSeen"] = json!("2026-01-01T22:17:00Z");
    fs::write(&status_file, status.to_string()).unwrap();
    let seen = "last seen 03:47 Asia/Kolkata";
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if member.machines().await.unwrap().iter().any(|m| m.sleep_note.as_deref()
                .is_some_and(|note| note.contains(seen))) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("the pool reports when the Mac was last seen");
    let pool = boxes::pool(&app, project).await.unwrap();
    let mac = pool.iter().find(|m| m["name"] == "example Mac").unwrap();
    assert_eq!(mac["box"]["sleep_note"], format!("Asleep or off, {seen}. Wake it at the machine or turn it on."));
    assert_eq!(mac["box"]["last_seen"], json!(1767305820));
    assert_eq!(mac["box"]["sleep_linked"], json!(false));
    let sleeping = go(&turn, RUN, json!({"machine":"example Mac","command":"echo example"})).await;
    assert!(!sleeping.ok && sleeping.text.contains(&format!("Asleep or off, {seen}"))
        && sleeping.text.contains("Wake it at the machine"), "{sleeping:?}");
    assert!(go(&turn, BOX, json!({"action":"release","machine":"example Mac"})).await.ok);
    let sleeping = go(&turn, RUN, json!({"machine":"example Mac","command":"echo example"})).await;
    assert!(!sleeping.ok && sleeping.text.contains(&format!("Asleep or off, {seen}")), "{sleeping:?}");
    status["Peer"]["example-mac"]["Online"] = json!(true);
    fs::write(&status_file, status.to_string()).unwrap();
    let holding = Turn::new(&adm);
    let waiting = Turn::new(&other);
    assert!(go(&holding, RUN, json!({"machine":"example Windows","command":"echo example"})).await.ok);
    let generic = other.caller().handle(boxes::Request::Take {
        name: None,
        image: None,
        platform: Some("windows".into()),
        capabilities: vec![],
        why: "Example checkout".into(),
        request_key: Uuid::new_v4(),
    }).await.unwrap();
    assert_eq!(generic["state"], "waiting");
    tokio::time::timeout(Duration::from_secs(8), async {
        while !sqlx::query_scalar::<_, bool>("SELECT online FROM test_boxes WHERE platform='macos'")
            .fetch_one(&app.db).await.unwrap()
        {
            boxes::inventory::refresh(&app).await.unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("the Mac has returned to the pool");
    let mac = go(&waiting, RUN, json!({"machine":"example Mac","command":"echo example"})).await;
    assert!(mac.ok && mac.text.contains("example output"), "{mac:?}");
    let withdrawn = go(&waiting, BOX, json!({"action":"release","machine":"example Windows"})).await;
    assert!(withdrawn.ok && withdrawn.text.contains("withdrawn"), "{withdrawn:?}");
    let windows = json!({"machine":"example Windows","command":"echo example after wait"});
    let mac = json!({"machine":"example Mac","command":"echo example after wait"});
    let (to_mac, to_windows) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(go(&holding, RUN, mac), go(&waiting, RUN, windows.clone()))
    }).await.expect("both calls return while each run still holds its own box");
    for (reply, box_name) in [(to_mac, "example Mac"), (to_windows, "example Windows")] {
        assert!(reply.ok && reply.text.contains(&format!("has {box_name} since"))
            && reply.text.contains("You can take another box while you wait"), "{reply:?}");
    }
    let queued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM box_queue WHERE run_id IN ($1,$2) AND status='waiting'",
    ).bind(adm.run).bind(other.run).fetch_one(&app.db).await.unwrap();
    assert_eq!(queued, 2);
    assert!(go(&holding, BOX, json!({"action":"release","machine":"example Windows"})).await.ok);
    let report = go(&waiting, RUN, windows).await;
    assert!(report.ok && report.text.contains("example output"), "{report:?}");
    for machine in ["example Windows", "example Mac"] {
        assert!(go(&waiting, BOX, json!({"action":"release","machine":machine})).await.ok);
    }
    let report = go(&holding, RUN, json!({"machine":"example Mac","command":"echo example"})).await;
    assert!(report.ok && report.text.contains("example output"), "{report:?}");
    assert!(go(&holding, BOX, json!({"action":"release"})).await.ok);
    exec(&app, "UPDATE machine_maintenance SET paused=true").await;
    assert!(!go(&Turn::new(&other), RUN,
        json!({"machine":"example Windows","command":"echo example"})).await.ok);
    exec(&app, "UPDATE machine_maintenance SET paused=false").await;
    exec(&app, "UPDATE machine_maintenance SET setup_until=now()+interval '1 minute'").await;
    let waiting = Turn::new(&other);
    let during_setup = go(&waiting, RUN, json!({"machine":"example Windows","command":"echo example"}));
    tokio::pin!(during_setup);
    assert!(tokio::time::timeout(Duration::from_secs(2), &mut during_setup).await.is_err());
    exec(&app, "UPDATE machine_maintenance SET setup_until='-infinity'").await;
    let reply = tokio::time::timeout(Duration::from_secs(12), during_setup).await.unwrap();
    assert!(reply.ok && reply.text.contains("example output"), "{reply:?}");
    assert!(go(&waiting, BOX, json!({"action":"release","machine":"example Windows"})).await.ok);
    status["Peer"]["example"]["Tags"] = json!(["tag:sf-test", "tag:prod"]);
    fs::write(&status_file, status.to_string()).unwrap();
    let reply = go(
        &Turn::new(&own),
        RUN,
        json!({"machine":"example Windows","command":"echo example"}),
    )
    .await;
    assert!(!reply.ok && reply.text.contains("Production"), "{reply:?}");
    assert!(
        !go(
            &Turn::new(&own),
            RUN,
            json!({"machine":"Local","command":"echo example"})
        )
        .await
        .ok
    );
    let (machine, revision): (Uuid, i64) = sqlx::query_as(
        "SELECT id,revision FROM dev_machines WHERE name='example Windows'",
    ).fetch_one(&app.db).await.unwrap();
    let tagged = boxes::manage::retire(&app, machine, revision).await.unwrap_err();
    assert!(tagged.1.contains("Remove tag:sf-test"));
    status["Peer"]["example"]["Tags"] = json!([]);
    fs::write(&status_file, status.to_string()).unwrap();
    boxes::manage::retire(&app, machine, revision).await.unwrap();
    let mut tx = app.db.begin().await.unwrap();
    boxes::manage::forget_machine(&mut tx, machine).await.unwrap();
    tx.commit().await.unwrap();
    let (forgotten, history): (bool, bool) = sqlx::query_as(
        "SELECT forgotten_at IS NOT NULL,EXISTS(SELECT FROM box_events WHERE machine_id=$1)
         FROM dev_machines WHERE id=$1",
    ).bind(machine).fetch_one(&app.db).await.unwrap();
    assert!(forgotten && history);
    assert!(!own.machines().await.unwrap().iter().any(|entry| entry.machine.id == machine));
    stop.send(true).unwrap();
    driver.await.unwrap();
}
