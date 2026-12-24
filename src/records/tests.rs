//! Scoping and authority of the records tools against a real database: one
//! disposable cluster, one migrated template, a fresh copy per case.
use super::*;
use crate::{Config, connections::Access, test_db::Cluster};
use clap::Parser;
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::{broadcast, watch};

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

struct Case {
    app: App,
    project: Uuid,
    other: Uuid,
}

impl Case {
    async fn exec(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.app.db).await.unwrap();
    }

    async fn scalar<T>(&self, sql: &str) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        sqlx::query_scalar(sql)
            .fetch_one(&self.app.db)
            .await
            .unwrap()
    }

    /// A chat of `login` in `project` with one run, and its grant.
    async fn grant(&self, login: &str, project: Uuid, role: &str) -> Grant {
        let run: Uuid = sqlx::query_scalar(
            "WITH c AS (INSERT INTO conversations(project_id,owner_login,role,title)
                VALUES($1,$2,$3,'chat') RETURNING id)
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify)
             SELECT id,'ask','request','true','true' FROM c RETURNING id",
        )
        .bind(project)
        .bind(login)
        .bind(role)
        .fetch_one(&self.app.db)
        .await
        .unwrap();
        Grant::new(&self.app, login, project, run, role, None)
    }
}

async fn ask(grant: &Grant, tool: &str, args: Value) -> Reply {
    Turn::new(grant, true).call(tool, "call", args).await
}

async fn read(grant: &Grant, args: Value) -> Reply {
    ask(grant, READ, args).await
}

async fn write(grant: &Grant, args: Value) -> Reply {
    ask(grant, WRITE, args).await
}

#[test]
fn database_scoping() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("records database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let admin = cluster.pool("postgres").await;
        sqlx::query("CREATE DATABASE template_records")
            .execute(&admin)
            .await
            .unwrap();
        let template = cluster.pool("template_records").await;
        sqlx::migrate!().run(&template).await.unwrap();
        // Bare project rows are enough here; machines and environments are not.
        sqlx::query("ALTER TABLE projects DROP CONSTRAINT active_assignment")
            .execute(&template)
            .await
            .unwrap();
        template.close().await;
        // A connection the pool gave up can outlive it. A copy needs none open.
        sqlx::query("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname LIKE 'template\\_%' AND pid<>pg_backend_pid()")
            .execute(&admin)
            .await
            .unwrap();
        let mut n = 0;
        let mut case = async || {
            n += 1;
            let name = format!("records{n}");
            sqlx::query(&format!("CREATE DATABASE {name} TEMPLATE template_records"))
                .execute(&admin)
                .await
                .unwrap();
            let db = cluster.pool(&name).await;
            let mut ids = vec![];
            for i in 0..2 {
                ids.push(
                    sqlx::query_scalar::<_, Uuid>(
                        "INSERT INTO projects(path,name,mode,dev,verify)
                         VALUES ($1,$2,'small','true','true') RETURNING id",
                    )
                    .bind(format!("/nowhere/{name}/{i}"))
                    .bind(format!("p{i}"))
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                );
            }
            let case = Case {
                app: app(db),
                project: ids[0],
                other: ids[1],
            };
            case.exec(&format!(
                "INSERT INTO operators(login) VALUES('{ADMIN}'),('{MEMBER}');
                 INSERT INTO members(project_id,login,role) VALUES
                    ('{p}','{ADMIN}','admin'),('{p}','{MEMBER}','user'),('{o}','{ADMIN}','admin')",
                p = case.project,
                o = case.other
            ))
            .await;
            case
        };
        other_projects_are_out_of_reach(case().await).await;
        removed_access_ends_the_tools(case().await).await;
        private_chats_stay_private(case().await).await;
        frozen_documents_cannot_change(case().await).await;
        decisions_wait_for_a_person(case().await).await;
        rules_wait_for_an_admin_and_reach_every_session(case().await).await;
        flags_features_and_documents_round_trip(case().await).await;
        flags_live_in_streams_and_pln_closes(case().await).await;
        a_sprint_settles_its_flags(case().await).await;
        delivered_cards_say_so(case().await).await;
        bounded_and_paged(case().await).await;
    });
}

/// The same numbers exist in another project; only this project's answer.
async fn other_projects_are_out_of_reach(c: Case) {
    for (project, word) in [(c.project, "mine"), (c.other, "theirs")] {
        c.exec(&format!(
            "INSERT INTO flags(project_id,title,body) VALUES('{project}','Flag {word}','body {word}');
             INSERT INTO features(project_id,title,status) VALUES('{project}','Card {word}','next');
             INSERT INTO documents(project_id,title,body,kind) VALUES('{project}','Doc {word}','text {word}','doc');
             INSERT INTO decisions(project_id,author,body,status) VALUES('{project}','{ADMIN}','Rule {word}','active')"
        ))
        .await;
    }
    let g = c.grant(ADMIN, c.project, "DEV").await;
    for kind in ["flag", "feature", "document", "decision"] {
        let r = read(&g, json!({"kind": kind, "number": 1})).await;
        assert!(
            r.ok && r.text.contains("mine") && !r.text.contains("theirs"),
            "{kind}: {r:?}"
        );
    }
    let r = read(&g, json!({"query": "theirs"})).await;
    assert!(
        r.ok && r.text.contains("Nothing in this project matches."),
        "{r:?}"
    );
    for kind in ["flag", "feature", "document", "decision"] {
        let r = read(&g, json!({"kind": kind})).await;
        assert!(r.ok && !r.text.contains("theirs"), "{r:?}");
    }
    // A write by number changes this project's item only.
    let r = write(
        &g,
        json!({"action": "resolve_flag", "number": 1, "note": "fixed"}),
    )
    .await;
    assert!(r.ok, "{r:?}");
    let open: i64 = c
        .scalar(&format!(
            "SELECT count(*) FROM flags WHERE project_id='{}' AND NOT resolved",
            c.other
        ))
        .await;
    assert_eq!(open, 1);
    let r = write(
        &g,
        json!({"action": "move_feature", "number": 2, "status": "shipped"}),
    )
    .await;
    assert!(!r.ok && r.text.contains("No feature numbered 2"), "{r:?}");
    // A feature from the other project cannot be linked by any number.
    let r = write(
        &g,
        json!({"action": "open_flag", "title": "x", "feature": 2}),
    )
    .await;
    assert!(!r.ok, "{r:?}");
    let theirs: String = c
        .scalar(&format!(
            "SELECT status FROM features WHERE project_id='{}'",
            c.other
        ))
        .await;
    assert_eq!(theirs, "next");
}

/// A member who loses the project loses the tools mid-run.
async fn removed_access_ends_the_tools(c: Case) {
    c.exec(&format!(
        "INSERT INTO flags(project_id,title,body) VALUES('{}','Flag','body')",
        c.project
    ))
    .await;
    let g = c.grant(MEMBER, c.project, "DEV").await;
    assert!(read(&g, json!({"kind": "flag", "number": 1})).await.ok);
    c.exec(&format!(
        "DELETE FROM members WHERE project_id='{}' AND login='{MEMBER}'",
        c.project
    ))
    .await;
    let r = read(&g, json!({"kind": "flag", "number": 1})).await;
    assert!(!r.ok && r.text.contains("access was removed"), "{r:?}");
    let r = write(&g, json!({"action": "open_flag", "title": "late"})).await;
    assert!(!r.ok, "{r:?}");
    let flags: i64 = c.scalar("SELECT count(*) FROM flags").await;
    assert_eq!(flags, 1);
}

/// Another member's chat text, and their private delivery summary, never
/// reach the tool; the owner's own summary does.
async fn private_chats_stay_private(c: Case) {
    let theirs = c.grant(MEMBER, c.project, "DEV").await;
    let p = c.project;
    c.exec(&format!(
        "UPDATE runs SET prompt='zebraprompt private',answer='zebraanswer private',
            kind='sprint',status='verified',finished_at=now(),
            delivery='{{\"conclusion\":{{\"summary\":\"zebrasummary private\"}}}}'
         WHERE id='{run}';
         WITH s AS (INSERT INTO documents(project_id,title,body,kind,frozen)
                VALUES('{p}','Shipped spec','spec body','spec',true) RETURNING id),
              d AS (INSERT INTO documents(project_id,title,body,kind)
                VALUES('{p}','How it works','guide body','doc') RETURNING id)
         INSERT INTO delivery_documents(run_id,spec_id,doc_id) SELECT '{run}',s.id,d.id FROM s,d",
        run = theirs.run
    ))
    .await;
    let mine = c.grant(ADMIN, c.project, "PLN").await;
    let r = read(&mine, json!({"query": "zebraprompt"})).await;
    assert!(
        r.ok && r.text.contains("Nothing in this project matches."),
        "{r:?}"
    );
    let r = read(&mine, json!({"query": "zebraanswer"})).await;
    assert!(
        r.ok && r.text.contains("Nothing in this project matches."),
        "{r:?}"
    );
    let r = read(&mine, json!({"kind": "report"})).await;
    assert!(
        r.ok && r
            .text
            .contains("Spec #1 · Shipped spec (frozen) · Doc #2 · How it works"),
        "{r:?}"
    );
    assert!(!r.text.contains("zebra"), "{r:?}");
    let r = read(&theirs, json!({"kind": "report"})).await;
    assert!(r.ok && r.text.contains("zebrasummary"), "{r:?}");

    // A person's own work reads by its number; a teammate's does not.
    c.exec(&format!(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,answer,finished_at)
         SELECT conversation_id,'build','zebrafix','true','true','verified','zebradone',now()
         FROM runs WHERE id='{}'",
        theirs.run
    ))
    .await;
    for args in [json!({"kind": "work"}), json!({"query": "zebrafix"})] {
        assert!(!read(&mine, args).await.text.contains("zebra"));
    }
    let r = read(&mine, json!({"kind": "work", "number": 1})).await;
    assert!(!r.ok && !r.text.contains("zebra"), "{r:?}");
    let r = read(&theirs, json!({"kind": "work", "status": "finished"})).await;
    assert!(r.ok && r.text.contains("Quick fix #1"), "{r:?}");
    let r = read(&theirs, json!({"kind": "work", "number": 1})).await;
    assert!(r.ok && r.text.contains("zebradone"), "{r:?}");
}

/// A frozen spec reads but never changes; a current one keeps its history.
async fn frozen_documents_cannot_change(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO documents(project_id,title,body,kind,frozen) VALUES('{p}','Frozen','frozen body','spec',true);
         INSERT INTO documents(project_id,title,body,kind) VALUES('{p}','Guide','first body','doc')"
    ))
    .await;
    let g = c.grant(MEMBER, c.project, "DEV").await;
    let r = read(&g, json!({"kind": "document", "number": 1})).await;
    assert!(
        r.ok && r.text.contains("frozen body") && r.text.contains("frozen: read-only"),
        "{r:?}"
    );
    let r = write(
        &g,
        json!({"action": "save_document", "number": 1, "revision": 1, "body": "changed"}),
    )
    .await;
    assert!(!r.ok && r.text.contains("frozen"), "{r:?}");
    let body: String = c
        .scalar("SELECT body FROM documents WHERE title='Frozen'")
        .await;
    assert_eq!(body, "frozen body");
    let receipts: i64 = c.scalar("SELECT count(*) FROM run_record_writes").await;
    assert_eq!(receipts, 0);
    // A revision needs the revision read; a stale one is a conflict.
    let r = write(
        &g,
        json!({"action": "save_document", "number": 2, "body": "second"}),
    )
    .await;
    assert!(!r.ok && r.text.contains("revision 1"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "save_document", "number": 2, "revision": 1, "body": "second body"}),
    )
    .await;
    assert!(r.ok && r.text.contains("Revised Doc #2 · Guide"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "save_document", "number": 2, "revision": 1, "body": "third body"}),
    )
    .await;
    assert!(!r.ok && r.text.contains("Read it again"), "{r:?}");
    let history: Vec<(i32, String)> =
        sqlx::query_as("SELECT revision,body FROM document_revisions ORDER BY revision")
            .fetch_all(&c.app.db)
            .await
            .unwrap();
    assert_eq!(history, vec![(1, "first body".to_owned())]);
    let current: (i32, String) =
        sqlx::query_as("SELECT revision,body FROM documents WHERE title='Guide'")
            .fetch_one(&c.app.db)
            .await
            .unwrap();
    assert_eq!(current, (2, "second body".to_owned()));
}

/// An agent proposes a project rule and nobody is given it. A saved one is in
/// every turn; a session that knows other ones is told once.
async fn rules_wait_for_an_admin_and_reach_every_session(c: Case) {
    use crate::rules::Rules;
    for login in [MEMBER, ADMIN] {
        let shell = c.grant(login, c.project, "ADM").await;
        let r = write(
            &shell,
            json!({"action": "propose_rule", "body": "Keep mail of tracked contacts only."}),
        )
        .await;
        let first = login == MEMBER;
        assert!(r.ok && r.text.contains("Proposed") == first, "{r:?}");
        let r = write(&shell, json!({"action": "save_rule", "body": "Mine."})).await;
        assert!(!r.ok, "{r:?}");
    }
    let receipt: String = c
        .scalar("SELECT kind||':'||action FROM run_record_writes")
        .await;
    assert_eq!(receipt, "rule:proposed");
    let session = Uuid::from_u128(7);
    let turn = async |session: Option<Uuid>| {
        let rules = Rules::new(&c.app, c.project, "DEV");
        rules.brief(session).await.unwrap();
        rules
    };
    // A proposal is in no turn, and a project without rules leaves no trace.
    let rules = turn(Some(session)).await;
    assert!(rules.system().is_none() && rules.opening("Hi") == "Hi");
    rules.given(session, false).await.unwrap();
    assert_eq!(
        c.scalar::<i64>("SELECT count(*) FROM session_rules").await,
        0
    );

    c.exec("UPDATE project_rules SET proposed=false").await;
    let g = c.grant(MEMBER, c.project, "REV").await;
    let r = read(&g, json!({"kind": "rule"})).await;
    assert!(r.ok && r.text.contains("tracked contacts only"), "{r:?}");
    let elsewhere = c.grant(ADMIN, c.other, "REV").await;
    let r = read(&elsewhere, json!({"kind": "rule"})).await;
    assert!(r.ok && r.text.contains("Project rules: none"), "{r:?}");

    // The session that began without it reads it ahead of the message, once.
    let rules = turn(Some(session)).await;
    assert!(rules.system().unwrap().contains("tracked contacts only"));
    let opening = rules.opening("Hi");
    assert!(opening.contains("tracked contacts only") && opening.ends_with("\nHi"));
    rules.given(session, false).await.unwrap();
    assert_eq!(turn(Some(session)).await.opening("Hi"), "Hi");
    // A new session has them in its system text alone.
    assert_eq!(turn(None).await.opening("Hi"), "Hi");

    // A change while a turn runs goes with the next message into it, once.
    let rules = turn(Some(session)).await;
    assert!(rules.update().await.unwrap().is_none());
    c.exec("UPDATE project_rules SET body='Keep no mail.'")
        .await;
    let changed = rules.update().await.unwrap().unwrap();
    assert!(changed.contains("Keep no mail.") && !changed.contains("tracked contacts"));
    assert!(rules.update().await.unwrap().is_none());
    rules.given(session, false).await.unwrap();
    assert_eq!(turn(Some(session)).await.opening("Hi"), "Hi");

    // After a compaction the next turn reads them again.
    turn(Some(session))
        .await
        .given(session, true)
        .await
        .unwrap();
    let rules = turn(Some(session)).await;
    assert!(rules.opening("Hi").contains("Keep no mail."));
    rules.given(session, false).await.unwrap();
    c.exec("DELETE FROM project_rules").await;
    let rules = turn(Some(session)).await;
    assert!(rules.system().is_none() && rules.opening("Hi").contains("removed all project rules"));
    rules.given(session, false).await.unwrap();
    assert_eq!(turn(Some(session)).await.opening("Hi"), "Hi");
}

/// The app's rule applied to the run's owner: a member's decision waits for
/// an admin, an admin's for their own tap, and the read labels each.
async fn decisions_wait_for_a_person(c: Case) {
    let member = c.grant(MEMBER, c.project, "PLN").await;
    let r = write(
        &member,
        json!({"action": "record_decision", "body": "Use one queue\n\nBecause retries double."}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("Proposed Decision #1 · Use one queue"),
        "{r:?}"
    );
    assert!(r.text.contains("not a project rule"), "{r:?}");
    let status: String = c.scalar("SELECT status FROM decisions").await;
    assert_eq!(status, "proposed");
    let r = read(&member, json!({"kind": "decision", "number": 1})).await;
    assert!(
        r.ok && r
            .text
            .contains("proposed: not a rule until an admin accepts it"),
        "{r:?}"
    );
    let admin = c.grant(ADMIN, c.project, "PLN").await;
    let r = write(
        &admin,
        json!({"action": "record_decision", "body": "Use two queues", "supersedes": 1}),
    )
    .await;
    // Another person's proposal is not this shell's to change.
    assert!(!r.ok && r.text.contains("someone else's proposal"), "{r:?}");
    // Words nobody wrote in this chat record nothing.
    let r = write(
        &admin,
        json!({"action": "record_decision", "body": "Use two queues", "words": "two queues it is"}),
    )
    .await;
    assert!(
        !r.ok && r.text.contains("not in the person's messages"),
        "{r:?}"
    );
    let r = write(
        &admin,
        json!({"action": "record_decision", "body": "Use two queues"}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("Asked about Decision #2 · Use two queues")
            && r.text.contains("waits for the person's tap"),
        "{r:?}"
    );
    // The same text again adds nothing.
    let r = write(
        &admin,
        json!({"action": "record_decision", "body": "use two queues "}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("Already on record as Decision #2"),
        "{r:?}"
    );
    // A shell has no action that accepts, undoes or scores one.
    for action in ["accept_decision", "undo_decision", "dismiss_decision"] {
        let r = write(&admin, json!({"action": action, "number": 2})).await;
        assert!(!r.ok, "{r:?}");
    }
    let r = write(
        &admin,
        json!({"action": "record_decision", "body": "Score me", "score": 1}),
    )
    .await;
    assert!(!r.ok, "{r:?}");
    let outcomes: Vec<(String, String)> = sqlx::query_as(
        "SELECT outcome,coalesce(unjudged,'') FROM decision_submissions ORDER BY created_at",
    )
    .fetch_all(&c.app.db)
    .await
    .unwrap();
    let asked = ("asked".to_owned(), "unquoted".to_owned());
    assert_eq!(
        outcomes,
        [asked.clone(), asked, ("same".to_owned(), String::new())]
    );
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT d.author,d.status,w.action,w.role FROM decisions d
         JOIN run_record_writes w ON w.item_id=d.id ORDER BY w.id",
    )
    .fetch_all(&c.app.db)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                MEMBER.into(),
                "proposed".into(),
                "proposed".into(),
                "PLN".into()
            ),
            (
                ADMIN.into(),
                "proposed".into(),
                "asked".into(),
                "PLN".into()
            ),
            (ADMIN.into(), "proposed".into(), "same".into(), "PLN".into()),
        ]
    );
}

/// The Roadmap an agent reads says what approved work left open.
async fn delivered_cards_say_so(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO streams(project_id,name) VALUES('{p}','Accounts');
         INSERT INTO features(project_id,title,status,stream_id) SELECT '{p}',t,'next',s.id
         FROM streams s, unnest(ARRAY['Login','Export','Idle']) t"
    ))
    .await;
    let g = c.grant(MEMBER, p, "PLN").await;
    c.exec(&format!(
        "UPDATE runs SET status='verified' WHERE id='{run}';
         INSERT INTO delivery_cards(run_id,feature_id,state,remaining)
         SELECT '{run}',id,'left','CSV files' FROM features WHERE title='Export'",
        run = g.run
    ))
    .await;
    let g = c.grant(MEMBER, p, "PLN").await;
    c.exec(&format!(
        "UPDATE runs SET status='verified' WHERE id='{run}';
         INSERT INTO delivery_cards(run_id,feature_id,state)
         SELECT '{run}',id,'kept' FROM features WHERE title='Login'",
        run = g.run
    ))
    .await;
    let number = async |title: &str| -> i32 {
        c.scalar(&format!(
            "SELECT n.number FROM feature_numbers n JOIN features f ON f.id=n.feature_id WHERE f.title='{title}'"
        ))
        .await
    };
    let waits = " · next · delivered, awaiting verification";
    let left = " · next · delivered in part, left: CSV files";
    for args in [
        json!({"kind": "feature"}),
        json!({"kind": "stream", "number": 1}),
    ] {
        let r = read(&g, args).await;
        assert!(
            r.ok && r.text.contains(&format!("Login{waits}"))
                && r.text.contains(&format!("Export{left}"))
                && r.text.matches("delivered").count() == 2,
            "{r:?}"
        );
    }
    let r = read(
        &g,
        json!({"kind": "feature", "number": number("Login").await}),
    )
    .await;
    assert!(
        r.text
            .contains("Status next · delivered, awaiting verification · revision 1"),
        "{r:?}"
    );
    // A status filter still means the status.
    let r = read(&g, json!({"kind": "feature", "status": "next"})).await;
    assert!(r.text.contains("Idle · next · Stream #1"), "{r:?}");
}

/// Each write goes through the app's checks and leaves one receipt.
async fn flags_features_and_documents_round_trip(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO features(project_id,title,status) VALUES('{p}','Login','next')"
    ))
    .await;
    let feature: Uuid = c.scalar("SELECT id FROM features").await;
    let mut g = c.grant(MEMBER, c.project, "DEV").await;
    g.feature = Some(feature);
    let r = write(
        &g,
        json!({"action": "open_flag", "title": "Save times out", "body": "Steps"}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("Opened Flag #1 · Save times out"),
        "{r:?}"
    );
    let linked: Option<Uuid> = c.scalar("SELECT feature_id FROM flags").await;
    assert_eq!(linked, Some(feature));
    let r = write(
        &g,
        json!({"action": "add_to_flag", "number": "#1", "note": "Also on retry"}),
    )
    .await;
    assert!(r.ok, "{r:?}");
    // Only PLN closes. From DEV the same call reports it.
    let r = write(
        &g,
        json!({"action": "resolve_flag", "number": 1, "note": "Raised the limit"}),
    )
    .await;
    assert!(
        r.ok && r
            .text
            .starts_with("Reported Flag #1 · Save times out (fixed). PLN closes it."),
        "{r:?}"
    );
    let state: (bool, Option<String>) = sqlx::query_as("SELECT resolved,reported FROM flags")
        .fetch_one(&c.app.db)
        .await
        .unwrap();
    assert_eq!(state, (false, Some("fixed".into())));
    g.role = "PLN".into();
    let r = write(
        &g,
        json!({"action": "resolve_flag", "number": 1, "note": "Seen it work"}),
    )
    .await;
    assert!(r.ok && r.text.starts_with("Resolved Flag #1"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "resolve_flag", "number": 1, "note": "again"}),
    )
    .await;
    assert!(!r.ok && r.text.contains("already resolved"), "{r:?}");
    let (body, resolved): (String, bool) = sqlx::query_as("SELECT body,resolved FROM flags")
        .fetch_one(&c.app.db)
        .await
        .unwrap();
    assert!(resolved);
    assert_eq!(
        body,
        "Steps\n\nAlso on retry\n\nReported fixed by DEV: Raised the limit\n\nResolved: Seen it work"
    );
    let reported: Option<String> = c.scalar("SELECT reported FROM flags").await;
    assert_eq!(reported, None);
    let r = write(
        &g,
        json!({"action": "move_feature", "status": "in_progress"}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("(from next to in_progress)"),
        "{r:?}"
    );
    let r = write(&g, json!({"action": "move_feature", "status": "sideways"})).await;
    assert!(!r.ok && r.text.contains("Unknown roadmap status"), "{r:?}");
    let r = write(&g, json!({"action": "add_feature", "title": "Login"})).await;
    assert!(r.ok, "{r:?}");
    // The new card gets a criteria text and waits for the chat's own card.
    let mine: i32 = c
        .scalar("SELECT number FROM feature_numbers ORDER BY number LIMIT 1")
        .await;
    let new: i32 = c.scalar("SELECT max(number) FROM feature_numbers").await;
    let r = write(
        &g,
        json!({"action": "edit_feature", "number": new, "criteria": "Signs in", "title": "Sign in", "blockers": [mine]}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("(title, criteria, blockers)"),
        "{r:?}"
    );
    let r = write(
        &g,
        json!({"action": "edit_feature", "number": new, "criteria": "Signs in", "blockers": [mine]}),
    )
    .await;
    assert!(r.ok && r.text.starts_with("Nothing changed"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "edit_feature", "number": mine, "blockers": [new]}),
    )
    .await;
    assert!(!r.ok && r.text.contains("cycle"), "{r:?}");
    // Too long: what it is, what fits and what to do.
    let r = write(
        &g,
        json!({"action": "edit_feature", "number": new, "summary": "x".repeat(20_000)}),
    )
    .await;
    assert!(
        !r.ok
            && r.text
                .contains("20 KiB; the most is 16 KiB. Split it into parts"),
        "{r:?}"
    );
    let r = write(
        &g,
        json!({"action": "save_document", "title": "Long", "document_kind": "doc", "body": "x".repeat(1_100_000)}),
    )
    .await;
    assert!(!r.ok && r.text.contains("1.1 MiB"), "{r:?}");
    let r = write(&g, json!({"action": "add_feature"})).await;
    assert!(!r.ok && r.text == "Send title.", "{r:?}");
    let r = write(&g, json!({"action": "open_flag", "title": "x", "extra": 1})).await;
    assert!(!r.ok && r.text.starts_with("Send action"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "save_document", "title": "Login spec", "body": "# Login", "document_kind": "spec"}),
    )
    .await;
    assert!(
        r.ok && r.text.contains("Saved Spec #1 · Login spec"),
        "{r:?}"
    );
    let spec_feature: Option<Uuid> = c.scalar("SELECT feature_id FROM documents").await;
    assert_eq!(spec_feature, Some(feature));
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT kind||':'||action FROM run_record_writes ORDER BY id")
            .fetch_all(&c.app.db)
            .await
            .unwrap();
    assert_eq!(
        actions,
        [
            "flag:opened",
            "flag:added",
            "flag:reported",
            "flag:resolved",
            "feature:moved",
            "feature:created",
            "feature:edited",
            "document:saved"
        ]
    );
    // A step of reviewed work writes measurements only; replays answer once.
    let turn = Turn::new(&g, false);
    assert!(turn.handles(WRITE) && turn.handles(READ));
    let spec = turn.specs().pop().unwrap();
    assert_eq!(spec.name, WRITE);
    assert_eq!(
        spec.schema["properties"]["action"]["enum"],
        json!(["record_measurement"])
    );
    c.exec(&format!(
        "INSERT INTO features(project_id,title,status) VALUES('{}','Measured','next')",
        c.project
    ))
    .await;
    let number: i32 = c
        .scalar("SELECT n.number FROM feature_numbers n JOIN features f ON f.id=n.feature_id WHERE f.title='Measured'")
        .await;
    let flag = json!({"action":"open_flag","title":"Not from a step"});
    let refused = turn.call(WRITE, "flag", flag).await;
    assert!(
        !refused.ok && refused.text.contains("measurements only"),
        "{}",
        refused.text
    );
    let numbers = json!({"action":"record_measurement","feature":number,"title":"Wrong sums",
        "body":"Before 12, after 0."});
    let added = turn.call(WRITE, "numbers", numbers).await;
    assert!(
        added.ok && added.text.starts_with("Added Measurement #1 · Wrong sums."),
        "{}",
        added.text
    );
    let first = turn.call(READ, "same", json!({"kind": "flag"})).await;
    assert_eq!(turn.replay("same"), first);
    assert_eq!(turn.replay("other").text, DUPLICATE);
}

/// A flag counts for its feature's stream or its own, every role files it,
/// and only PLN closes it.
async fn flags_live_in_streams_and_pln_closes(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO streams(project_id,name) VALUES('{p}','Billing');
         INSERT INTO streams(project_id,name) VALUES('{p}','Search');
         INSERT INTO features(project_id,title,status,stream_id) SELECT '{p}','Invoices','next',id FROM streams WHERE name='Billing';
         INSERT INTO streams(project_id,name) VALUES('{o}','Theirs'),('{o}','Theirs 2'),('{o}','Theirs 3')",
        o = c.other
    ))
    .await;
    let mut dev = c.grant(MEMBER, p, "DEV").await;
    dev.feature = Some(c.scalar("SELECT id FROM features").await);
    let pln = c.grant(ADMIN, p, "PLN").await;
    // In a feature's chat it is that feature's, unless a stream is named.
    for args in [
        json!({"action": "open_flag", "title": "Totals drift by a cent", "priority": "high"}),
        json!({"action": "open_flag", "title": "Results come in any order", "stream": 2, "next": "person"}),
        json!({"action": "open_flag", "title": "The bank answers late", "feature": 0, "next": "outside"}),
    ] {
        let r = write(&dev, args).await;
        assert!(r.ok && r.text.starts_with("Opened Flag #"), "{r:?}");
    }
    let r = write(
        &dev,
        json!({"action": "open_flag", "title": "x", "stream": 3}),
    )
    .await;
    assert!(!r.ok && r.text.contains("No stream numbered 3"), "{r:?}");
    let r = write(
        &dev,
        json!({"action": "open_flag", "title": "x", "next": "someone"}),
    )
    .await;
    assert!(!r.ok, "{r:?}");
    // The same title is the same flag.
    let r = write(
        &pln,
        json!({"action": "open_flag", "title": "totals drift by a cent"}),
    )
    .await;
    assert!(
        r.ok && r.text.starts_with("Flag #1 is open under this title"),
        "{r:?}"
    );
    let r = read(&dev, json!({"kind": "flag", "status": "open"})).await;
    for line in [
        "Flag #1 · Totals drift by a cent · open · high priority · Feature #1 · Invoices · Stream #1 · Billing",
        "Flag #2 · Results come in any order · open · waits for the person · Stream #2 · Search",
        "Flag #3 · The bank answers late · open · waits for something outside · no stream",
    ] {
        assert!(r.text.contains(line), "{line}: {r:?}");
    }
    let r = read(&dev, json!({"kind": "flag", "status": "unfiled"})).await;
    assert!(
        r.text.contains("(1 in all)") && r.text.contains("Flag #3"),
        "{r:?}"
    );
    let r = read(&dev, json!({"kind": "stream", "number": 1})).await;
    assert!(
        r.text.contains("Open flags:\n")
            && r.text.contains("- Flag #1 ·")
            && !r.text.contains("Flag #2"),
        "{r:?}"
    );
    // File it, and take it off again: it stays in the stream it had.
    let place = "SELECT s.name FROM flag_streams f JOIN flag_numbers n ON n.flag_id=f.flag_id
        LEFT JOIN streams s ON s.id=f.stream_id WHERE n.number=";
    for (change, stream) in [
        (json!({"feature": 1}), "Billing"),
        (json!({"feature": 0}), "Billing"),
        (json!({"stream": 2}), "Search"),
        (
            json!({"feature": 1, "title": "The bank answers too late"}),
            "Billing",
        ),
        (json!({"stream": 2, "next": "agent"}), "Search"),
    ] {
        let mut args = change.clone();
        args["action"] = json!("add_to_flag");
        args["number"] = json!(3);
        let r = write(&dev, args).await;
        assert!(r.ok && r.text.starts_with("Changed Flag #3"), "{r:?}");
        let now: String = c.scalar(&format!("{place}3")).await;
        assert_eq!(now, stream, "{change}");
    }
    let r = write(&dev, json!({"action": "add_to_flag", "number": 3})).await;
    assert!(!r.ok, "{r:?}");
    // A duplicate names the flag that covers it. PLN sees what was reported.
    for args in [
        json!({"action": "resolve_flag", "number": 3, "duplicate_of": 3}),
        json!({"action": "resolve_flag", "number": 3, "duplicate_of": 9}),
        json!({"action": "resolve_flag", "number": 3}),
        json!({"action": "reopen_flag", "number": 3, "note": "x"}),
    ] {
        assert!(!write(&dev, args).await.ok);
    }
    for (number, args) in [
        (3, json!({"duplicate_of": 1})),
        (2, json!({"note": "Sorted by date now"})),
    ] {
        let mut args = args;
        args["action"] = json!("resolve_flag");
        args["number"] = json!(number);
        let r = write(&dev, args).await;
        assert!(
            r.ok && r.text.contains("PLN closes it") && !r.text.contains("Resolved"),
            "{r:?}"
        );
    }
    let r = read(&pln, json!({"kind": "flag", "status": "reported"})).await;
    assert!(
        r.text.contains("(2 in all)")
            && r.text.contains("reported duplicate, PLN closes it")
            && r.text.contains("reported fixed, PLN closes it"),
        "{r:?}"
    );
    // PLN looked and it is still real. Then it is not, and then it is back.
    let r = write(
        &pln,
        json!({"action": "add_to_flag", "number": 2, "note": "Still random on ties"}),
    )
    .await;
    assert!(r.ok, "{r:?}");
    let r = read(&pln, json!({"kind": "flag", "number": 2})).await;
    assert!(
        r.text.contains("no feature · Stream #2 · Search") && !r.text.contains("PLN closes"),
        "{r:?}"
    );
    let r = write(
        &pln,
        json!({"action": "resolve_flag", "number": 2, "note": "Ties by number"}),
    )
    .await;
    assert!(r.ok && r.text.starts_with("Resolved Flag #2"), "{r:?}");
    let r = write(
        &dev,
        json!({"action": "reopen_flag", "number": 2, "note": "Seen again"}),
    )
    .await;
    assert!(r.ok && r.text.starts_with("Reopened Flag #2"), "{r:?}");
    // PLN starts on a feature with the rest of its stream, DEV with the feature's.
    c.exec("UPDATE flags SET feature_id=NULL,stream_id=NULL WHERE title LIKE 'Results%'")
        .await;
    c.exec("UPDATE flags SET feature_id=NULL,stream_id=(SELECT id FROM streams WHERE name='Billing') WHERE title LIKE 'The bank%'")
        .await;
    let feature = dev.feature.unwrap();
    let text = crate::flags::for_planner(&c.app.db, p, feature)
        .await
        .unwrap();
    assert!(
        text.contains("- Flag #3 ·")
            && !text.contains("Flag #1")
            && text.contains("Open flags without a stream: 1"),
        "{text}"
    );
    let mut tx = c.app.db.begin().await.unwrap();
    let text = crate::flags::on_feature(&mut tx, p, feature).await.unwrap();
    drop(tx);
    assert!(
        text.starts_with("Open flag: #1 · Totals drift by a cent\n"),
        "{text}"
    );
    // Shipping a feature shows what is still open on it, once.
    let r = write(
        &pln,
        json!({"action": "move_feature", "number": 1, "status": "shipped"}),
    )
    .await;
    assert!(
        r.ok && r
            .text
            .contains("It still has open flags: #1 · Totals drift by a cent. Look at each once"),
        "{r:?}"
    );
}

/// PLN's conclusion closes and moves flags, with a receipt each. An entry it
/// got wrong changes nothing.
async fn a_sprint_settles_its_flags(c: Case) {
    use crate::delivery::flags::{settle, to_settle};
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO streams(project_id,name) VALUES('{p}','Billing');
         INSERT INTO streams(project_id,name) VALUES('{p}','Search');
         INSERT INTO features(project_id,title,status,stream_id) SELECT '{p}','Invoices','next',id FROM streams WHERE name='Billing';
         INSERT INTO flags(project_id,title,body,feature_id) SELECT '{p}','Totals drift','',id FROM features;
         INSERT INTO flags(project_id,title,body,stream_id) SELECT '{p}','Old rates','',id FROM streams WHERE name='Billing';
         INSERT INTO flags(project_id,title,body,stream_id) SELECT '{p}','Odd order','',id FROM streams WHERE name='Search';
         INSERT INTO flags(project_id,title,body) VALUES('{p}','Raised here','two  lines')"
    ))
    .await;
    let g = c.grant(MEMBER, p, "DEV").await;
    let none = c.grant(MEMBER, p, "DEV").await.run;
    let (text, field) = to_settle(&c.app, none).await.unwrap();
    assert!(text.is_empty() && field.is_empty());
    c.exec(&format!(
        "UPDATE runs SET kind='sprint',delivery='{{}}',feature_id=(SELECT id FROM features) WHERE id='{run}';
         INSERT INTO delivery_flags(run_id,title_key,flag_id) SELECT '{run}','raised here',id FROM flags WHERE title='Raised here'",
        run = g.run
    ))
    .await;
    let (text, field) = to_settle(&c.app, g.run).await.unwrap();
    assert_eq!(field, r#","flags":[]"#);
    assert!(
        text.contains("Raised here · from this review · no stream\n  two lines")
            && text.contains("Totals drift · Feature #1 · Invoices")
            && text.contains("Old rates")
            && !text.contains("Odd order")
            && text.contains("Streams: #1 · Billing; #2 · Search"),
        "{text}"
    );
    let number = async |title: &str| -> i32 {
        c.scalar(&format!(
            "SELECT n.number FROM flag_numbers n JOIN flags f ON f.id=n.flag_id WHERE f.title='{title}'"
        ))
        .await
    };
    let (drift, raised, odd) = (
        number("Totals drift").await,
        number("Raised here").await,
        number("Odd order").await,
    );
    let answer = json!([
        {"number": drift, "closed": "Sums in cents now"},
        {"number": raised, "stream": 2},
        {"number": odd, "stream": 99},
        {"number": 77, "closed": "not here"},
        "nonsense",
        {"number": odd},
    ]);
    let mut tx = c.app.db.begin().await.unwrap();
    settle(&mut tx, g.run, &answer).await.unwrap();
    settle(&mut tx, g.run, &json!("none")).await.unwrap();
    // The step runs again after a restart: nothing is written twice.
    settle(&mut tx, g.run, &json!([answer[0]])).await.unwrap();
    tx.commit().await.unwrap();
    let rows: Vec<(String, bool, String, Option<String>)> = sqlx::query_as(
        "SELECT f.title,f.resolved,f.body,s.name FROM flags f JOIN flag_streams l ON l.flag_id=f.id
         LEFT JOIN streams s ON s.id=l.stream_id ORDER BY f.title",
    )
    .fetch_all(&c.app.db)
    .await
    .unwrap();
    let row = |title: &str, done, body: &str, stream: &str| {
        (title.into(), done, body.into(), Some(stream.into()))
    };
    assert_eq!(
        rows,
        [
            row("Odd order", false, "", "Search"),
            row("Old rates", false, "", "Billing"),
            row("Raised here", false, "two  lines", "Search"),
            row(
                "Totals drift",
                true,
                "Resolved: Sums in cents now",
                "Billing"
            ),
        ]
    );
    let receipts: Vec<String> = sqlx::query_scalar(
        "SELECT role||':'||action||':'||detail FROM run_record_writes ORDER BY id",
    )
    .fetch_all(&c.app.db)
    .await
    .unwrap();
    assert_eq!(
        receipts,
        ["PLN:resolved:Sums in cents now", "PLN:edited:moved"]
    );
}

/// Lists page and long texts page; no answer passes 16 KiB and none is cut.
async fn bounded_and_paged(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO flags(project_id,title,body)
            SELECT '{p}','Flag '||i,repeat('x',100) FROM generate_series(1,30) i;
         INSERT INTO documents(project_id,title,body,kind)
            VALUES('{p}','Long',repeat(E'line of text\\n',3000),'doc')"
    ))
    .await;
    let g = c.grant(ADMIN, c.project, "REV").await;
    let r = read(&g, json!({"kind": "flag"})).await;
    assert!(r.ok && r.text.contains("page 1 of 2 (30 in all)"), "{r:?}");
    assert_eq!(r.text.matches("\n- Flag #").count(), 25);
    let r = read(&g, json!({"kind": "flag", "page": 2})).await;
    assert_eq!(r.text.matches("\n- Flag #").count(), 5);
    let r = read(&g, json!({"kind": "document", "number": 1})).await;
    assert!(
        r.ok && r.text.contains("Page 1 of 4.") && r.text.len() <= MAX_TEXT,
        "{r:?}"
    );
    let r = read(&g, json!({"kind": "document", "number": 1, "page": 9})).await;
    assert!(!r.ok && r.text.contains("This text has 4"), "{r:?}");
    let r = read(&g, json!({"kind": "flag", "status": "frozen"})).await;
    assert!(!r.ok, "{r:?}");
    let r = read(&g, json!({"kind": "skill"})).await;
    assert!(r.ok && r.text.contains("- review-change: ") && !r.text.contains("configure-dev"));
    // This is a REV chat: planning is another role's.
    assert!(!r.text.contains("- plan-feature: "), "{r:?}");
    let r = read(&g, json!({"kind": "skill", "name": "triage-issue"})).await;
    assert!(r.ok && r.text.contains("update_project_record"), "{r:?}");
    let r = read(&g, json!({"kind": "skill", "name": "configure-dev"})).await;
    assert!(!r.ok, "{r:?}");
    // The audits are for a person's own chat. A reviewed step has none of it.
    for name in ["data-leak-audit", "ram-audit"] {
        let args = json!({"kind": "skill", "name": name});
        assert!(read(&g, args.clone()).await.ok);
        assert!(!Turn::new(&g, false).call(READ, name, args).await.ok);
    }
    let r = Turn::new(&g, false)
        .call(READ, "list", json!({"kind": "skill"}))
        .await;
    assert!(
        r.text.contains("- review-change: ") && !r.text.contains("-audit"),
        "{r:?}"
    );
    // Nothing is cut: the pages of a long document hold all of it.
    let mut lines = 0;
    for page in 1..=4 {
        let r = read(&g, json!({"kind": "document", "number": 1, "page": page})).await;
        assert!(r.ok && r.text.contains("Doc #1 · Long"), "{r:?}");
        lines += r.text.matches("line of text").count();
    }
    assert_eq!(lines, 3000);
    // Long rows make shorter pages, and every row is on one.
    c.exec(&format!(
        "INSERT INTO features(project_id,title,status) SELECT '{p}',repeat('t',230)||i,'next' FROM generate_series(1,60) i"
    ))
    .await;
    let r = read(&g, json!({"kind": "feature"})).await;
    assert!(r.ok && r.text.contains("page 1 of 3 (60 in all)"), "{r:?}");
    // No count of lookups in a turn.
    let turn = Turn::new(&g, false);
    for n in 0..60 {
        let r = turn
            .call(READ, &n.to_string(), json!({"kind": "stream"}))
            .await;
        assert!(r.ok, "{r:?}");
    }
}
