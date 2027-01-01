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
    turn.call(tool, &Uuid::new_v4().to_string(), args).await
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
            (list.ok, list.text.as_str()),
            (true, "This project's machines: Box (linux test box), Builder (linux), Spare (windows).")
        );
        // A member's work reaches the current machine and the boxes.
        let theirs = Turn::new(&member);
        let members = "This project's machines: Box (linux test box), Builder (linux).";
        assert_eq!(go(&theirs, RUN, json!({})).await.text, members);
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
        // A box needs this run's lease.
        let reply = go(&turn, RUN, json!({"machine":"box","command":"true"})).await;
        assert_eq!((reply.ok, reply.text.as_str()), (false, "Take Box first. This run does not hold it."));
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
        assert_eq!(kept, [row("Box", "true"), row("Builder", "make all")]);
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
        assert_eq!(go(&turn, RUN, json!({})).await.text, members);
        exec(&app, &format!(
            "INSERT INTO box_leases(machine_id,holder_kind,run_id,phase,until,heartbeat_until)
             VALUES ('{machine}','run','{}','held',now()+interval '1 minute',now()+interval '1 minute')",
             admin.run)).await;
        let held = admin.machines().await.unwrap().into_iter().find(|m| m.test_box).unwrap();
        assert!(held.lease.is_some() && admin.still(&held).await);
        assert!(exclusion::begin(&app.db, alias).await.is_err());
        // A new lease for the same run is not permission to dispatch a
        // command admitted under the previous lease.
        exec(&app, "UPDATE box_leases SET id=gen_random_uuid()").await;
        assert!(!admin.still(&held).await);
        exec(&app, "DELETE FROM box_leases").await;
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

        // Every role with the tools sees pool Windows without an assignment.
        exec(&app, "INSERT INTO dev_machines(name,kind,address,platform)
            VALUES('example','tailscale','windows.example.com','windows');
            INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines WHERE name='example'
                ON CONFLICT DO NOTHING;
            INSERT INTO test_boxes(machine_id,reset,platform,peer_id,live,online)
                SELECT id,'rolling',platform,'example',true,true FROM dev_machines WHERE name='example'").await;
        let windows: Uuid = sqlx::query_scalar("SELECT id FROM dev_machines WHERE name='example'")
            .fetch_one(&app.db).await.unwrap();
        for role in ["ADM", "PLN", "REV", "DEV"] {
            let grant = grant(&app, ADMIN, "two", role, "ask").await.unwrap();
            let turn = Turn::new(&grant);
            assert!(turn.handles(DESKTOP) && grant.names.iter().any(|name| name == "example"));
        }

        let target = other.machines().await.unwrap().into_iter()
            .find(|machine| machine.machine.id == windows).unwrap();
        let probe = exclusion::begin(&app.db, windows).await.unwrap();
        let state = Mutex::default();
        let first = windows_reservation(&other, &state, &target);
        let second = windows_reservation(&other, &state, &target);
        let calls = async { tokio::join!(first, second) };
        tokio::pin!(calls);
        let short = Duration::from_millis(100);
        assert!(tokio::time::timeout(short, &mut calls).await.is_err());
        drop(probe);
        let (first, second) = calls.await;
        let (first, second) = (first.unwrap().unwrap(), second.unwrap().unwrap());
        assert!(Arc::ptr_eq(&first, &second));
        let next = Mutex::default();
        let waiting = windows_reservation(&admin, &next, &target);
        tokio::pin!(waiting);
        drop(first);
        assert!(tokio::time::timeout(short, &mut waiting).await.is_err());
        drop(second);
        assert!(waiting.await.unwrap().is_some());

        exec(&app, "UPDATE machine_maintenance SET paused=true WHERE machine_id=(SELECT id FROM dev_machines WHERE name='Builder')").await;
        let reply = go(&turn, RUN, json!({"machine":"Builder","command":"true"})).await;
        assert_eq!(reply.text, "Builder is paused.");
        exec(&app, "UPDATE machine_maintenance SET paused=false,setup_until=now()+interval '1 minute'").await;
        let reply = go(&turn, RUN, json!({"machine":"Builder","command":"true"})).await;
        assert_eq!(reply.text, "Builder is being set up. Try again later.");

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
            for kind in ["ask", "build", "sprint"] {
                job.kind = kind.into();
                assert!(offered(&job).is_some(), "{kind}");
            }
            for kind in ["review", "ops", "snapshot", "research"] {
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
