use super::*;
use crate::marks::Args;

/// The words of a line after `sc ops`: a text in quotes is one of them.
fn parse(line: &str) -> Result<Action, String> {
    let words = line.split('"').enumerate().flat_map(|(at, part)| {
        if at % 2 == 1 {
            vec![part.to_owned()]
        } else {
            part.split_whitespace().map(str::to_owned).collect()
        }
    });
    Action::read(&mut Args::new(words))
}

fn action(line: &str) -> Action {
    parse(line).unwrap_or_else(|e| panic!("{line}: {e}"))
}

fn message() -> Action {
    Action::Message {
        to: Some("p1".into()),
        kind: "info".into(),
        body: "Ready".into(),
        thread: None,
    }
}

fn proposal(options: &str) -> Proposal {
    let Action::Setup(p) = action(&format!("setup local {options}")) else {
        panic!("setup expected")
    };
    p
}

fn saved() -> Settings {
    Settings {
        assignment_id: Uuid::new_v4(),
        revision: 7,
        verify: "make test".into(),
        named_checks: json!([{"label":"Types","script":"make types"},{"label":"Lint","script":"make lint"}]),
        live_drive: "./smoke".into(),
        packs: vec!["linux".into()],
        pack_versions: json!({"linux":1}),
        revit_year: String::new(),
    }
}

#[test]
fn a_command_is_whole_or_does_nothing() {
    assert!(matches!(action("check local"), Action::Check { .. }));
    for bad in [
        "",
        "check",
        "check local other",
        "setup local --address alternate",
        "setup local --verify",
        "setup local --check \"go test\"",
        "cancel-request elsewhere",
        "pause local 1",
        "merging maybe",
        "shell pwd",
        r#"{"action":"check","target":"local"}"#,
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

/// Every command its help names is one, for whoever reads that help.
#[test]
fn help_names_what_each_role_can_run() {
    for (who, theirs, others) in [
        (Who::Adm { owner: true }, "sc ops attach", "sc ops audit"),
        (Who::Adm { owner: false }, "sc ops setup", "sc ops attach"),
        (Who::Server, "sc ops audit", "sc ops setup"),
        (Who::Project, "sc ops request", "box-command"),
    ] {
        let help = command::help(who);
        assert!(help.contains(theirs) && !help.contains(others), "{help}");
    }
}

#[test]
fn owner_bridge_is_scoped_to_the_current_project() {
    let setup = action("setup local");
    let attach = action("attach dev");
    let offer = action("offer r1 dev");
    let pause = action("pause dev");
    let request = action("request vm linux");
    let merging = action("merging yes");
    for owner in [true, false] {
        let adm = Who::Adm { owner };
        assert!(setup.allowed(adm) && request.allowed(adm) && merging.allowed(adm));
        assert_eq!(attach.allowed(adm), owner);
        assert!(!offer.allowed(adm) && !pause.allowed(adm));
    }
    assert!(offer.allowed(Who::Server) && pause.allowed(Who::Server));
    for op in [&setup, &attach, &request, &merging] {
        assert!(!op.allowed(Who::Server));
    }
}

#[test]
fn adm_can_run_a_command_and_recheck_a_guest_without_server_box_controls() {
    let recheck = action("test-box m1 recheck");
    for who in [
        Who::Adm { owner: true },
        Who::Adm { owner: false },
        Who::Server,
    ] {
        assert!(recheck.allowed(who));
        assert!(parse("box-command m1 ls").is_err());
        assert!(parse("test-box m1 accept").is_err());
    }
    for op in SERVER_ONLY
        .iter()
        .chain(&["test-box m1 release"])
    {
        let op = action(op);
        assert!(!op.allowed(Who::Adm { owner: true }));
        assert!(!op.allowed(Who::Adm { owner: false }));
    }
    assert!(parse("test-box m1 pwd recheck").is_err());
}

/// Another admin's DevOps reaches the project's own machines and nothing of
/// the server.
#[test]
fn project_devops_has_a_closed_list() {
    let allowed = ["check m1", "wait m1", "request vm linux", "cancel-request"];
    for op in allowed {
        assert!(action(op).allowed(Who::Project), "{op}");
    }
    assert!(message().allowed(Who::Project));
    for op in SERVER_ONLY.iter().chain(&[
        "setup local",
        "attach m1",
        "merging yes",
        "test-box m1 recheck",
        "test-box m1 release",
        "test-box m1 retire",
    ]) {
        let op = action(op);
        assert!(!op.allowed(Who::Project));
    }
}

const SERVER_ONLY: &[&str] = &[
    "test-box m1 reset",
    "test-box m1 restart",
    "test-box m1 check",
    "enroll m1",
    "pause m1",
    "resume m1",
    "offer r1 m1",
    "block r1 x",
    "add-device d1",
    "trust-device d1 sfdev",
    "forget-machine m1",
    "list-vms",
    "audit",
    "read-repo p1",
    "server-update check",
    "pin-addon a1",
    "add-project ~/Repos/app",
];

/// Without the owner's own request DevOps reads and does what can be undone.
#[test]
fn only_the_owner_reaches_what_cannot_be_undone() {
    for op in [
        "check m1",
        "enroll m1",
        "pause m1",
        "offer r1 m1",
        "test-box m1 reset",
        "test-box m1 prepare",
        "test-box m1 update",
        "test-box m1 reboot",
        "test-box m1 recheck",
        "trust-device d1 sfdev",
        "server-update check",
    ] {
        assert!(action(op).undoable(), "{op}");
    }
    assert!(message().undoable());
    for op in [
        "forget-machine m1",
        "test-box m1 release",
        "test-box m1 retire",
        "pin-addon a1",
        "server-update schedule",
        "server-update cancel",
        "cli-update codex update",
        "add-project ~/Repos/app",
        "cancel-work w1",
    ] {
        assert!(!action(op).undoable(), "{op}");
    }
}

#[test]
fn additive_changes_keep_saved_checks_scenario_and_versions() {
    let old = saved();
    let edit =
        proposal(r#"--pack postgres --check "Lint=make lint-all" --check "Build=make build""#);
    assert!(edit.activate && !edit.test_live());
    let next = edit
        .propose("linux", Some(&old), &old)
        .unwrap_or_else(|e| panic!("{}", e.1));
    assert_eq!(next.verify, old.verify);
    assert_eq!(next.live_drive, old.live_drive);
    assert_eq!(next.named_checks[0], old.named_checks[0]);
    assert_eq!(next.named_checks[1]["script"], "make lint-all");
    assert_eq!(next.named_checks[2]["label"], "Build");
    assert_eq!(next.packs, vec!["linux", "postgres"]);
    assert_eq!(next.pack_versions, json!({"linux":1,"postgres":1}));
    let mut outdated = old.clone();
    outdated.pack_versions["linux"] = json!(0);
    let refreshed = edit.propose("linux", Some(&outdated), &old)
        .unwrap_or_else(|e| panic!("{}", e.1));
    assert_eq!(refreshed.pack_versions, json!({"linux":1,"postgres":1}));
    let foreign =
        proposal("--pack windows --pack revit --revit-year 2025 --verify ./check.ps1 --inactive");
    let windows = foreign
        .propose("windows", None, &old)
        .unwrap_or_else(|e| panic!("{}", e.1));
    assert_eq!(windows.packs, vec!["revit", "windows"]);
    assert_eq!(windows.revit_year, "2025");
    assert_eq!(windows.named_checks, old.named_checks);
    assert!(!foreign.activate);
}

#[test]
fn reject_invalid_proposals_before_registration_or_pairing() {
    let old = saved();
    for invalid in [
        "--pack revit".to_owned(),
        "--revit-year 2025".into(),
        "--verify \"# placeholder\ntrue\"".into(),
        "--live-drive \"exit 0\"".into(),
        "--live-drive \"ignored\0suffix\"".into(),
        format!("--verify {}", "a".repeat(8193)),
        "--check Verification=evil".into(),
        "--check \"One=go test\" --check \"onE=go test\"".into(),
    ] {
        assert!(
            proposal(&invalid).propose("linux", None, &old).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn fleet_operations_take_only_handles_listed_names_and_fixed_words() {
    for op in [
        "add-device d1",
        "rename-machine m2 Builder",
        "forget-machine m2",
        "register-box m2",
        "list-vms",
        "link-vm m2 example-vm",
        "snapshot m2 replace",
        "snapshot m2 list",
        "adopt-box m2 testbox1 clean",
        "test-box m2 reset",
        "test-box m2 restart",
        "pin-addon a1",
        "server-update schedule",
        "cli-update codex check",
        "audit",
        "audit keys access",
        "cancel-work w1",
        "read-repo p1",
        "add-project ~/Repos/app",
        "wait m2",
        "trust-device d1 sfdev",
    ] {
        let parsed = action(op);
        assert!(parsed.allowed(Who::Server), "{op}");
        assert!(!parsed.allowed(Who::Adm { owner: true }));
    }
    for malformed in [
        "trust-device d1 sfdev --host-key \"ssh-ed25519 AAAA\"",
        "test-box m2 create",
        "test-box m2 snapshot",
        "test-box m2 reset --snapshot clean",
        "adopt-box m2 testbox1",
        "adopt-box m2 testbox1 clean qemu+ssh://elsewhere/system",
        "add-device d1 elsewhere.example.test",
        "register-box m2 root",
        "pin-addon a1 9.9.9",
        "server-update update",
        "cli-update codex update curl",
        "audit files",
        "audit /etc",
        "read-repo p1 show HEAD:secrets",
        "read-repo",
        "add-project",
        "add-project ~/a ~/b",
        "cancel-work",
        "install-package nginx",
        "create-vm new",
    ] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn a_handle_stays_with_its_item() {
    use super::server::{handles, named};
    let mut ids: Vec<String> = (0..4).map(|_| Uuid::new_v4().to_string()).collect();
    let list: Vec<_> = handles('w', &ids).into_iter().zip(ids.clone()).collect();
    ids.remove(1);
    let now: Vec<_> = handles('w', &ids).into_iter().zip(ids).collect();
    // The next item does not move up into the place of the one that is gone.
    assert!(
        named(&now, &list[1].0)
            .unwrap_err()
            .1
            .contains("it is gone")
    );
    for (handle, id) in [&list[0], &list[2], &list[3]] {
        assert_eq!(named(&now, handle).unwrap(), id);
    }
    // Two that begin the same are told apart.
    let mut seen = std::collections::HashMap::new();
    let twins = (0..).find_map(|n: u32| {
        let handle = handles('w', &[n.to_string()]).remove(0);
        seen.insert(handle, n)
            .map(|before| [before.to_string(), n.to_string()])
    });
    let twins = handles('w', &twins.unwrap());
    assert!(twins[0] != twins[1] && twins[0].len() > 7 && twins[0][..7] == twins[1][..7]);
}

#[tokio::test]
async fn project_ops_waits_for_the_machine_without_holding_the_project() {
    use crate::{Config, connections::Access, test_db::Cluster};
    use clap::Parser;
    use std::sync::Arc;
    use tokio::time::{Duration, sleep, timeout};

    let Some(cluster) = Cluster::start() else {
        eprintln!("operation test skipped: PostgreSQL server tools are not installed");
        return;
    };
    let app = App {
        cfg: Arc::new(Config::parse_from(["subfloord", "--state", "/nonexistent"])),
        db: cluster.pool("postgres").await,
        events: tokio::sync::broadcast::channel(4).0,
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
    sqlx::raw_sql("INSERT INTO operators(login) VALUES('admin@example.test') ON CONFLICT DO NOTHING;
        INSERT INTO projects(path,name,mode,dev,verify) VALUES('/nonexistent','one','small','Local','');
        INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
        INSERT INTO members(project_id,login,role) SELECT id,'admin@example.test','admin' FROM projects;
        INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'admin@example.test','Check','OPS' FROM projects")
        .execute(&app.db).await.unwrap();
    let run = sqlx::query_scalar("INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,setup_grant,machine_id,environment_revision)
        SELECT c.id,'ask','Check','running','Local','',m.grant_id,p.machine_id,p.environment_revision
        FROM conversations c JOIN members m USING(project_id) JOIN projects p ON p.id=c.project_id RETURNING id")
        .fetch_one(&app.db).await.unwrap();
    let view = snapshot(&app, run, false).await.unwrap();
    assert!(view.inventory.iter().any(|c| c.handle == "local"));
    let mut reading = app.db.begin().await.unwrap();
    sqlx::query("SELECT id FROM dev_machines WHERE kind='local' FOR UPDATE")
        .execute(&mut *reading)
        .await
        .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *reading)
        .await
        .unwrap();
    let finish_reading = async {
        // setup::save already holds the machine when it updates projects.
        timeout(Duration::from_secs(60), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM pg_stat_activity
                WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(&app.db)
            .await
            .unwrap()
            {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        sqlx::query("SELECT id FROM projects FOR UPDATE NOWAIT")
            .execute(&mut *reading)
            .await
            .expect("DevOps locked the project before the machine");
        sqlx::query("UPDATE projects SET environment_revision=environment_revision+1")
            .execute(&mut *reading)
            .await
            .unwrap();
        reading.commit().await.unwrap();
    };
    let mut ledger = Ledger::default();
    let (_stop, rx) = watch::channel(false);
    let (result, ()) = tokio::join!(
        step(
            &app,
            view,
            action("wait local"),
            "wait local",
            &rx,
            &mut ledger
        ),
        finish_reading
    );
    assert!(result.is_ok(), "{result:?} {}", ledger.receipts());

    let view = snapshot(&app, run, true).await.unwrap();
    let mut local = view
        .inventory
        .into_iter()
        .find(|c| c.handle == "local")
        .unwrap();
    let mut session = Session {
        app: &app,
        run,
        login: view.login,
        who: view.who,
        asked: view.asked,
        setup_from_role: view.setup_from_role,
        project: view.project,
        request: None,
        stop: _stop.subscribe(),
        taken: true,
        started: true,
        retried: false,
        loopback: false,
        earlier: ledger.receipts,
        answer: String::new(),
    };
    // A command still owns this assignment, but not the old settings.
    let edit = "UPDATE projects SET environment_revision=environment_revision+1;
        UPDATE project_environments SET revision=revision+1,verify='make edited'";
    sqlx::raw_sql(edit).execute(&app.db).await.unwrap();
    session
        .guarded(&local, async {
            sleep(Duration::from_millis(450)).await;
            Ok(())
        })
        .await
        .unwrap();
    let mut next = saved();
    let change = proposal("--live-drive \"make smoke\"");
    session
        .settings_tx(&mut local, &change, &mut next)
        .await
        .unwrap()
        .commit()
        .await
        .unwrap();
    assert_eq!(next.verify, "make edited");
    assert_eq!(next.live_drive, "make smoke");
    sqlx::raw_sql(edit).execute(&app.db).await.unwrap();
    assert_eq!(
        session
            .settings_tx(&mut local, &change, &mut next)
            .await
            .unwrap_err()
            .1,
        SETTINGS_MOVED
    );

    sqlx::query("UPDATE members SET role='user'")
        .execute(&app.db)
        .await
        .unwrap();
    let stopped = session.guarded(&local, std::future::pending::<Api<()>>());
    assert!(
        timeout(Duration::from_secs(60), stopped)
            .await
            .unwrap()
            .is_err()
    );
}

/// A request that waits while the person's own turn runs is not read there:
/// that turn carries their word. The request gets its own turn, where ADM can
/// change setup and DevOps still needs the owner for irreversible operations.
#[tokio::test]
async fn a_waiting_request_never_borrows_the_persons_word() {
    let Some(cluster) = crate::test_db::Cluster::start() else {
        eprintln!("operation test skipped: PostgreSQL server tools are not installed");
        return;
    };
    let app = crate::test_db::app(cluster.pool("postgres").await);
    sqlx::migrate!().run(&app.db).await.unwrap();
    sqlx::raw_sql("INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING;
        INSERT INTO projects(path,name,mode,dev,verify) VALUES('/nonexistent','one','small','Local','');
        INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
        INSERT INTO members(project_id,login,role) SELECT id,'local','admin' FROM projects ON CONFLICT DO NOTHING;
        INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'local',r,r FROM projects,unnest(ARRAY['DEV','ADM']) r;
        INSERT INTO conversations(owner_login,title,role) VALUES('local','OPS','OPS')")
        .execute(&app.db).await.unwrap();
    let refusal = denied().1;
    for (role, sender, line, receipt) in [
        ("ADM", "DEV", "merging yes", Ok("Saved: merging deploys")),
        ("ADM", "OPS", "merging no", Err(refusal.as_str())),
        (
            "OPS",
            "ADM",
            "server-update cancel",
            Ok("Not done: this cannot be undone"),
        ),
    ] {
        let mut own: Uuid = sqlx::query_scalar("INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,setup_grant,machine_id,environment_revision)
            SELECT c.id,'ask','Hello','running','Local','',m.grant_id,p.machine_id,coalesce(p.environment_revision,0)
            FROM conversations c LEFT JOIN members m USING(project_id) LEFT JOIN projects p ON p.id=c.project_id
            WHERE c.role=$1 RETURNING id")
            .bind(role).fetch_one(&app.db).await.unwrap();
        for answered in [false, true] {
            sqlx::query("INSERT INTO role_messages(thread_id,hops,kind,subject,body,from_role,from_project,from_conversation,owner_login,to_role,to_project,wake)
            SELECT gen_random_uuid(),1,'request','Setup','Change the setup.',f.role,f.project_id,f.id,'local',c.role,c.project_id,true
            FROM conversations f,conversations c WHERE c.role=$1 AND f.role=$2")
            .bind(role).bind(sender).execute(&app.db).await.unwrap();

            // The person's turn has their word, and nobody else's request.
            if answered {
                sqlx::query("INSERT INTO question_answers(owner_login,project_id,role,conversation_id,title,body,asked_run,submission,items,questions)
                SELECT 'local',c.project_id,c.role,c.id,'Setup','Yes, the blue one.',r.id,gen_random_uuid(),'[]','{}'
                FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE c.role=$1 ORDER BY r.created_at DESC LIMIT 1")
                .bind(role).execute(&app.db).await.unwrap();
            }
            assert_eq!(
                crate::inbox::deliver(&app).await.unwrap(),
                answered,
                "{role}"
            );
            if answered {
                own = sqlx::query_scalar("UPDATE runs r SET status='running' FROM conversations c WHERE c.id=r.conversation_id
                AND c.role=$1 AND r.status='queued' AND r.prompt LIKE '%the blue one%'
                AND (r.role_message IS NOT NULL)=(c.role='OPS') RETURNING r.id")
                .bind(role).fetch_one(&app.db).await.unwrap();
            }
            let text = crate::inbox::read(&app, own, true).await.unwrap();
            assert!(!text.contains("Change the setup."), "{role}: {text}");
            assert!(snapshot(&app, own, false).await.unwrap().asked, "{role}");
            sqlx::query(
                "UPDATE runs SET status='complete',answer='Hello.',finished_at=now() WHERE id=$1",
            )
            .bind(own)
            .execute(&app.db)
            .await
            .unwrap();

            // Then the request has its own, without that word.
            assert!(crate::inbox::deliver(&app).await.unwrap(), "{role}");
            let woken: Uuid = sqlx::query_scalar("UPDATE runs SET status='running' WHERE id=(SELECT woke_run FROM role_messages WHERE to_role=$1 ORDER BY created_at DESC LIMIT 1) RETURNING id")
            .bind(role).fetch_one(&app.db).await.unwrap();
            let view = snapshot(&app, woken, false).await.unwrap();
            assert!(!view.asked, "{role}");
            assert_eq!(view.setup_from_role, role == "ADM");
            let (_stop, rx) = watch::channel(false);
            let said = step(&app, view, action(line), line, &rx, &mut Ledger::default()).await;
            match receipt {
                Ok(text) => assert!(said.unwrap().contains(text), "{sender} to {role}"),
                Err(text) => assert_eq!(said.unwrap_err(), text, "{sender} to {role}"),
            }
            if role == "ADM" {
                let deploys: bool = sqlx::query_scalar("SELECT merge_deploys FROM projects")
                    .fetch_one(&app.db).await.unwrap();
                assert!(deploys);
            }
            sqlx::query(
                "UPDATE runs SET status='complete',answer='No.',finished_at=now() WHERE id=$1",
            )
            .bind(woken)
            .execute(&app.db)
            .await
            .unwrap();
        }
    }
}
