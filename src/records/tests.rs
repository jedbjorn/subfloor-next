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
    Turn::new(grant.clone(), true)
        .call(tool, "call", args)
        .await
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
        memory_requires_evidence(case().await).await;
        decisions_read_in_every_state_and_a_teammates_as_reference(case().await).await;
        rules_wait_for_an_admin_and_reach_every_session(case().await).await;
        flags_features_and_documents_round_trip(case().await).await;
        flags_live_in_streams_and_pln_closes(case().await).await;
        a_sprint_settles_its_flags(case().await).await;
        delivered_cards_say_so(case().await).await;
        bounded_and_paged(case().await).await;
        a_streams_context_comes_in_short_lines(case().await).await;
        a_streams_context_comes_once_per_thread(case().await).await;
        a_planner_reads_and_cleans_up_a_list(case().await).await;
    });
}

/// An agent reads its own person's decisions in every state. A teammate's
/// line is there with the name, marked as reference, and nobody's
/// preferences or evidence are.
async fn decisions_read_in_every_state_and_a_teammates_as_reference(c: Case) {
    let p = c.project;
    c.exec(&format!(
        "INSERT INTO streams(id,project_id,name) VALUES
            ('00000000-0000-0000-0000-0000000000a1','{p}','Billing'),
            ('00000000-0000-0000-0000-0000000000a2','{p}','Reports');
         INSERT INTO features(id,project_id,title,status,stream_id) VALUES
            ('00000000-0000-0000-0000-0000000000f1','{p}','Invoices','next','00000000-0000-0000-0000-0000000000a1');
         INSERT INTO decisions(id,project_id,author,body,status,memory,stream_id,made_on,later,read_as,
                retired_why,replaced_by,distil,distil_from,distil_why,distilled_from,sources) VALUES
            ('00000000-0000-0000-0000-000000000001','{p}','{ADMIN}','Totals in euros','active',true,
                '00000000-0000-0000-0000-0000000000a1','00000000-0000-0000-0000-0000000000f1',false,NULL,
                NULL,NULL,NULL,NULL,NULL,NULL,'[{{\"run\":\"00000000-0000-0000-0000-0000000000e1\",\"message\":\"EVIDENCE\"}}]'),
            ('00000000-0000-0000-0000-000000000002','{p}','{ADMIN}','Dark mode','active',true,NULL,NULL,true,NULL,
                NULL,NULL,NULL,NULL,NULL,NULL,'[]'),
            ('00000000-0000-0000-0000-000000000003','{p}','{ADMIN}','Merge when green','active',true,NULL,NULL,false,
                'one_case',NULL,NULL,NULL,NULL,NULL,NULL,'[]'),
            ('00000000-0000-0000-0000-000000000004','{p}','{ADMIN}','Skip the tests','active',true,NULL,NULL,false,
                'taken_back',NULL,NULL,NULL,NULL,NULL,NULL,'[]'),
            ('00000000-0000-0000-0000-000000000005','{p}','{ADMIN}',E'Money\nStore cents.\nNever floats.','obsolete',
                false,NULL,NULL,false,NULL,'distilled',NULL,NULL,NULL,NULL,NULL,'[]'),
            ('00000000-0000-0000-0000-000000000006','{p}','{ADMIN}','Store cents','active',true,NULL,NULL,false,NULL,
                NULL,NULL,NULL,NULL,NULL,'00000000-0000-0000-0000-000000000005','[]'),
            ('00000000-0000-0000-0000-000000000007','{p}','{ADMIN}','Never floats','superseded',true,NULL,NULL,false,NULL,
                'replaced','00000000-0000-0000-0000-000000000006',NULL,NULL,NULL,
                '00000000-0000-0000-0000-000000000005','[]'),
            ('00000000-0000-0000-0000-000000000008','{p}','{ADMIN}',E'Waiting\nrecord','active',false,NULL,NULL,false,NULL,
                NULL,NULL,'waits',now(),NULL,NULL,'[]'),
            ('00000000-0000-0000-0000-000000000009','{p}','{ADMIN}',E'Resting\nrecord','active',false,NULL,NULL,false,NULL,
                NULL,NULL,'rests',NULL,'separate',NULL,'[]'),
            ('00000000-0000-0000-0000-00000000000a','{p}','{MEMBER}','Sessions last a week','active',true,
                '00000000-0000-0000-0000-0000000000a1',NULL,false,NULL,NULL,NULL,NULL,NULL,NULL,NULL,
                '[{{\"run\":\"00000000-0000-0000-0000-0000000000e1\",\"message\":\"EVIDENCE\"}}]');
         INSERT INTO decision_related(decision_id,stream_id,score,set_by) VALUES
            ('00000000-0000-0000-0000-000000000001','00000000-0000-0000-0000-0000000000a2',0.8,'engine');
         INSERT INTO preferences(login,body,impact,project_id) VALUES
            ('{ADMIN}','ADMIN_PREFERENCE',0.5,'{p}'),('{MEMBER}','MEMBER_PREFERENCE',0.5,NULL)"
    ))
    .await;
    let number = |id: u8| {
        let c = &c;
        async move {
            c.scalar::<i32>(&format!(
                "SELECT number FROM decision_numbers WHERE decision_id='00000000-0000-0000-0000-0000000000{id:02x}'"
            ))
            .await
        }
    };
    let g = c.grant(ADMIN, p, "DEV").await;
    let list = read(&g, json!({"kind": "decision"})).await.text;
    for line in [
        "Totals in euros · in force for Stream #1",
        "Dark mode · for later, not to build now for the whole project",
        "Merge when green · for one case, it changes nothing else for the whole project",
        "Skip the tests · taken back, not applied for the whole project",
        "Money · distilled into lines, no longer in force",
        "Store cents · in force for the whole project",
        "Never floats · superseded, no longer in force",
        "Waiting · in force for the whole project · long, not distilled yet",
        "Resting · in force for the whole project · long, left as it is",
    ] {
        let found = list.lines().find(|l| l.contains(line));
        assert!(
            found.is_some_and(|l| !l.contains("not your person's")),
            "{line}: {list}"
        );
    }
    let theirs = list
        .lines()
        .find(|l| l.contains("Sessions last a week"))
        .unwrap();
    assert!(
        theirs.contains(" · in force for Stream #1 · ")
            && theirs.contains(MEMBER)
            && theirs.ends_with(" · not your person's"),
        "{theirs}"
    );
    assert!(
        !list.contains("PREFERENCE") && !list.contains("EVIDENCE"),
        "{list}"
    );

    let own = read(&g, json!({"kind": "decision", "number": number(1).await}))
        .await
        .text;
    assert!(
        own.contains("Made on Feature #1 · Invoices")
            && own.contains("Holds for Stream #2 · Reports as well")
            && !own.contains("Not your person's")
            && !own.contains("EVIDENCE"),
        "{own}"
    );
    let record = read(&g, json!({"kind": "decision", "number": number(5).await}))
        .await
        .text;
    let (kept, replaced) = (number(6).await, number(7).await);
    assert!(
        record.contains("distilled into lines, no longer in force")
            && record.contains(&format!("Distilled into Decision #{kept} · Store cents\n"))
            && record.contains(&format!(
                "Distilled into Decision #{replaced} · Never floats (no longer in force)"
            ))
            && record.contains("Never floats."),
        "{record}"
    );
    let line = read(&g, json!({"kind": "decision", "number": replaced}))
        .await
        .text;
    assert!(
        line.contains(&format!(
            "Distilled from Decision #{} · Money",
            number(5).await
        )) && line.contains(&format!(
            "Replaced by Decision #{kept} · Store cents (active)"
        )),
        "{line}"
    );
    let resting = read(&g, json!({"kind": "decision", "number": number(9).await}))
        .await
        .text;
    assert!(
        resting.contains("A pass left this long record as it is (separate)."),
        "{resting}"
    );
    let theirs = read(&g, json!({"kind": "decision", "number": number(10).await}))
        .await
        .text;
    assert!(
        theirs.contains(&format!("Not your person's decision: by {MEMBER} "))
            && theirs.contains("It is reference: this work follows its own person's decisions.")
            && theirs.contains("Sessions last a week")
            && !theirs.contains("EVIDENCE"),
        "{theirs}"
    );
    // A stream's page: the reader's two lists, then what teammates decided there.
    let billing = read(&g, json!({"kind": "stream", "number": 1})).await.text;
    let (mine, others) = billing
        .split_once("Teammates' decisions here, not your person's.")
        .unwrap();
    assert!(
        mine.contains("Stream decisions:\n") && mine.contains("Totals in euros"),
        "{billing}"
    );
    assert!(
        others.contains("Sessions last a week") && others.contains(MEMBER),
        "{billing}"
    );
    let reports = read(&g, json!({"kind": "stream", "number": 2})).await.text;
    assert!(
        reports.contains("Related decisions, from other streams:\n")
            && reports.contains("Totals in euros · in force for Stream #1")
            && !reports.contains("Sessions last a week"),
        "{reports}"
    );
    // The other member reads the same lines the other way round, and no agent
    // of theirs finds a preference.
    let g = c.grant(MEMBER, p, "DEV").await;
    let list = read(&g, json!({"kind": "decision"})).await.text;
    let line = |text: &str| list.lines().find(|l| l.contains(text)).unwrap().to_owned();
    assert!(
        line("Totals in euros").ends_with(" · not your person's"),
        "{list}"
    );
    assert!(
        !line("Sessions last a week").contains("not your person's"),
        "{list}"
    );
    let found = read(&g, json!({"query": "PREFERENCE"})).await;
    assert!(
        found.text.contains("Nothing in this project matches."),
        "{found:?}"
    );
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
    // Without a revision it revises the current one; a stale one is a conflict.
    let r = write(
        &g,
        json!({"action": "save_document", "number": 2, "body": "second body"}),
    )
    .await;
    assert!(r.ok && r.text.contains("Revised Doc #2 · Guide"), "{r:?}");
    let r = write(
        &g,
        json!({"action": "save_document", "number": 2, "revision": 1, "body": "third body"}),
    )
    .await;
    assert!(
        !r.ok && r.text.contains("apply your change to it again"),
        "{r:?}"
    );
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

/// A shell cannot record ungrounded text or assign its own score or approval.
async fn memory_requires_evidence(c: Case) {
    for login in [ADMIN, MEMBER] {
        let g = c.grant(login, c.project, "PLN").await;
        for action in ["record_decision", "record_preference"] {
            for args in [
                json!({"action":action,"body":"Use one queue"}),
                json!({"action":action,"body":"長".repeat(281)}),
            ] {
                let r = write(&g, args).await;
                assert!(!r.ok, "{r:?}");
            }
        }
        // A field an action has no use for is refused by its name.
        for name in ["words", "score", "supersedes", "feature"] {
            let mut args = json!({"action":"record_decision","body":"Use one queue"});
            args[name] = json!(1);
            let r = write(&g, args).await;
            assert!(
                !r.ok && r.text.starts_with(&format!(
                    "Nothing saved: record_decision does not take {name}. It takes body, project."
                )),
                "{r:?}"
            );
        }
        for action in ["accept_decision", "undo_decision", "dismiss_decision"] {
            assert!(!write(&g, json!({"action": action, "number": 2})).await.ok);
        }
    }
    for table in ["decisions", "preferences", "run_record_writes"] {
        assert_eq!(
            c.scalar::<i64>(&format!("SELECT count(*) FROM {table}"))
                .await,
            0
        );
    }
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
    assert!(
        !r.ok
            && r.text
                .starts_with("Nothing saved: open_flag does not take extra."),
        "{r:?}"
    );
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
    // A read-only turn has no write tool; replays answer once.
    let turn = Turn::new(g.clone(), false);
    assert!(!turn.handles(WRITE) && turn.handles(READ));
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
    use crate::delivery::flags::{Settled, settle, to_settle};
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
    let (text, numbers) = to_settle(&c.app, none).await.unwrap();
    assert!(text.is_empty() && numbers.is_empty());
    c.exec(&format!(
        "UPDATE runs SET kind='sprint',delivery='{{}}',feature_id=(SELECT id FROM features) WHERE id='{run}';
         INSERT INTO delivery_flags(run_id,title_key,flag_id) SELECT '{run}','raised here',id FROM flags WHERE title='Raised here'",
        run = g.run
    ))
    .await;
    let (text, numbers) = to_settle(&c.app, g.run).await.unwrap();
    assert_eq!(numbers.len(), 3);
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
    let marked = |number, closed: Option<&str>, stream| Settled {
        number,
        closed: closed.map(str::to_owned),
        feature: None,
        stream,
    };
    let settled = [
        marked(drift, Some("Sums in cents now"), None),
        marked(raised, None, Some(2)),
        marked(odd, None, Some(99)),
        marked(77, Some("not here"), None),
    ];
    let mut tx = c.app.db.begin().await.unwrap();
    settle(&mut tx, g.run, &settled).await.unwrap();
    // The step runs again after a restart: nothing is written twice.
    settle(&mut tx, g.run, &settled[..1]).await.unwrap();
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
    for name in ["data-leak-audit", "ram-audit", "test-audit"] {
        let args = json!({"kind": "skill", "name": name});
        assert!(read(&g, args.clone()).await.ok);
        assert!(!Turn::new(g.clone(), false).call(READ, name, args).await.ok);
    }
    let opening = crate::starters::start("test-audit").unwrap().opening;
    for (role, kind, prompt, expected) in [
        ("REV", "ask", opening, true),
        ("REV", "ask", "Review the change.", false),
        ("REV", "sprint", opening, false),
    ] {
        let (skills, _, _) = crate::skills::context(
            &c.app,
            p,
            ADMIN,
            role,
            kind,
            prompt,
            crate::skills::Purpose::Ordinary,
        )
        .await
        .unwrap();
        assert_eq!(skills.iter().any(|s| s == "test-audit"), expected);
    }
    let r = Turn::new(g.clone(), false)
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
    let turn = Turn::new(g.clone(), false);
    for n in 0..60 {
        let r = turn
            .call(READ, &n.to_string(), json!({"kind": "stream"}))
            .await;
        assert!(r.ok, "{r:?}");
    }
}

/// A stream with decisions, related ones, features in every state and flags.
async fn stream_seven(c: &Case) -> Uuid {
    let p = c.project;
    let stream: Uuid = c
        .scalar(&format!(
            "INSERT INTO streams(project_id,name,purpose) VALUES('{p}','Billing',E'What is\nbilled.') RETURNING id"
        ))
        .await;
    c.exec(&format!(
        "INSERT INTO streams(project_id,name) VALUES('{p}','Reports');
         INSERT INTO features(project_id,stream_id,title,summary,status,updated_at) VALUES
            ('{p}','{stream}','Invoices','Sends invoices. Then it waits.','next',now()-interval '1 hour'),
            ('{p}','{stream}','Ideas',repeat('word ',80),'brainstorm',now()-interval '2 hours'),
            ('{p}','{stream}','Dropped','','retired',now()),
            ('{p}',NULL,'Elsewhere','','next',now());
         INSERT INTO features(project_id,stream_id,title,status,updated_at)
            SELECT '{p}','{stream}','Shipped '||n,'shipped',now()-n*interval '1 day' FROM generate_series(1,12) n;
         INSERT INTO flags(project_id,stream_id,title,body,priority)
            SELECT '{p}','{stream}','Small '||n,'','low' FROM generate_series(1,24) n;
         INSERT INTO flags(project_id,feature_id,title,body,priority)
            SELECT '{p}',id,'Cents are lost','','high' FROM features WHERE title='Invoices';
         INSERT INTO flags(project_id,stream_id,title,body,resolved) VALUES('{p}','{stream}','Settled','',true);
         INSERT INTO decisions(project_id,author,accepted_by,body,status,stream_id,made_on,memory,created_at)
            SELECT '{p}','{ADMIN}','{ADMIN}','Prices in euros','active','{stream}',id,true,now() FROM features WHERE title='Invoices';
         INSERT INTO decisions(project_id,author,accepted_by,body,status,stream_id,created_at) VALUES
            ('{p}','{ADMIN}','{ADMIN}',E'An older record\n'||repeat('LONG ',400),'active','{stream}',now()-interval '1 day'),
            ('{p}','{MEMBER}','{MEMBER}','What a teammate decided','active','{stream}',now());
         INSERT INTO decisions(project_id,author,accepted_by,body,status,memory) VALUES
            ('{p}','{ADMIN}','{ADMIN}','For the whole project','active',true);
         INSERT INTO decisions(project_id,author,accepted_by,body,status,stream_id,memory)
            SELECT '{p}','{ADMIN}','{ADMIN}','Related '||n,'active',s.id,true
            FROM streams s,generate_series(1,12) n WHERE s.name='Reports';
         INSERT INTO decision_related(decision_id,stream_id,score,set_by)
            SELECT id,'{stream}',split_part(body,' ',2)::int/20.0,'engine' FROM decisions WHERE body LIKE 'Related %';
         INSERT INTO preferences(login,body) VALUES('{ADMIN}','A private habit');"
    ))
    .await;
    stream
}

/// The list for a clean-up: the caller's own decisions with what they said,
/// the related ones as lines. For a planner in a chat, and nobody else's words.
async fn a_planner_reads_and_cleans_up_a_list(c: Case) {
    stream_seven(&c).await;
    let g = c.grant(ADMIN, c.project, "PLN").await;
    let long = "word ".repeat(200);
    c.exec(&format!(
        "UPDATE runs SET prompt='Charge in euros. {long}THE END' WHERE id='{run}';
         INSERT INTO run_requests(project_id,login,request_id,payload_hash,run_id)
            VALUES('{p}','{ADMIN}','{run}','','{run}');
         UPDATE decisions SET sources=jsonb_build_array(jsonb_build_object('run','{run}','message','prompt:{run}'))
            WHERE body IN ('Prices in euros','Related 12');
         UPDATE decisions SET distil='rests',distil_why='separate',later=true WHERE body LIKE 'An older record%'",
        p = c.project,
        run = g.run
    ))
    .await;
    let number = async |title: &str| -> i32 {
        c.scalar(&format!(
            "SELECT number FROM decision_numbers JOIN decisions ON id=decision_id WHERE decision_title(body)='{title}'"
        ))
        .await
    };
    let (euros, record) = (number("Prices in euros").await, number("An older record").await);
    let list = json!({"kind":"clean_up","number":1});
    let r = read(&g, list.clone()).await;
    assert!(r.ok && r.text.contains("Stream #1 · Billing (2)"), "{}", r.text);
    assert!(r.text.contains(&format!("Decision #{euros} · Prices in euros")), "{}", r.text);
    assert!(r.text.contains("revision 1 · ") && r.text.contains("written by the engine"), "{}", r.text);
    assert_eq!(r.text.matches("they said: “Charge in euros.").count(), 1, "{}", r.text);
    assert!(!r.text.contains("THE END") && !r.text.contains("LONG"), "{}", r.text);
    assert!(r.text.contains(" · a long record, left as it is"), "{}", r.text);
    assert!(r.text.contains("for context only (12):") && r.text.contains("Related 12"), "{}", r.text);
    assert!(!r.text.contains("teammate") && !r.text.contains("whole project\n"), "{}", r.text);
    // All of it with the number, for the one who said it.
    let one = json!({"kind":"decision","number":euros});
    assert!(read(&g, one.clone()).await.text.contains("THE END"));
    let whole = read(&g, json!({"kind":"clean_up"})).await;
    assert!(whole.ok && whole.text.contains("the whole project (1)") && whole.text.contains("For the whole project"), "{}", whole.text);
    assert!(!read(&g, json!({"kind":"clean_up","number":99})).await.ok);

    // A teammate's planner has the teammate's list, and a DEV none.
    let member = c.grant(MEMBER, c.project, "PLN").await;
    let theirs = read(&member, list.clone()).await;
    assert!(theirs.ok && theirs.text.contains("What a teammate decided"), "{}", theirs.text);
    for r in [theirs, read(&member, one.clone()).await] {
        assert!(!r.text.contains("Charge in euros"), "{}", r.text);
    }
    let dev = c.grant(ADMIN, c.project, "DEV").await;
    assert!(!read(&dev, list.clone()).await.ok);
    assert!(!read(&dev, one.clone()).await.text.contains("Charge in euros"));
    // Nor does a step of reviewed work, which only reads.
    let step = async |tool: &str, args: Value| Turn::new(g.clone(), false).call(tool, "call", args).await.ok;
    assert!(!step(READ, list).await);

    // The write takes the shape the skill names, and only from that planner.
    let named = |n: i32| json!([{"number":n,"revision":1}]);
    let clean = |changes: Value| json!({"action":"clean_up_decisions","stream":1,"changes":changes});
    let retire = clean(json!([{"change":"retire","entries":named(record)}]));
    assert!(!write(&dev, retire.clone()).await.ok && !step(WRITE, retire).await);
    for (bad, says) in [
        (json!({"action":"clean_up_decisions","changes":[]}), "Name the one list"),
        (clean(json!([{"change":"drop","entries":named(euros)}])), "Send changes as"),
        (clean(json!([{"change":"move","entries":named(euros)}])), "A move takes stream"),
        (clean(json!([{"change":"retire","entries":named(euros),"global":true}])), "Only a preference"),
        (clean(json!([{"change":"reword","entries":named(record),"body":"Short"}])), "is a long record"),
    ] {
        let r = write(&g, bad).await;
        assert!(!r.ok && r.text.contains(says), "{r:?}");
    }
    let r = write(
        &g,
        clean(json!([{"change":"move","entries":named(euros),"stream":0},{"change":"retire","entries":named(record)}])),
    )
    .await;
    assert!(r.ok && r.text.contains("2 → 0"), "{r:?}");
    assert_eq!(
        c.scalar::<i64>("SELECT count(*) FROM decisions WHERE body='Prices in euros' AND stream_id IS NULL AND status='active'").await,
        1
    );

    // Written by the API, one line is no long record: it is read whole, its
    // condition at the end too, also once reworded and on the receipt.
    let wordy = |start: &str| format!("{start:.<178}, except on Sundays.");
    let (first, second) = (wordy("Invoices go out daily"), wordy("Bills go out daily"));
    assert_eq!(first.len(), 198);
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,accepted_by,body,status,stream_id,memory)
            SELECT '{}','{ADMIN}','{ADMIN}','{first}','active',stream_id,false FROM stream_numbers WHERE number=1",
        c.project
    ))
    .await;
    let list = json!({"kind":"clean_up","number":1});
    let r = read(&g, list.clone()).await;
    assert!(r.text.contains(&format!(" · {first}\n")) && !r.text.contains("long record"), "{}", r.text);
    let number: i32 = c
        .scalar(&format!("SELECT number FROM decision_numbers JOIN decisions ON id=decision_id WHERE body='{first}'"))
        .await;
    let r = write(&g, clean(json!([{"change":"reword","entries":named(number),"body":second}]))).await;
    assert!(r.ok, "{r:?}");
    let r = read(&g, list).await;
    assert!(r.text.contains(&format!(" · {second}\n")), "{}", r.text);
    let receipts = crate::decisions::store::receipts(&c.app.db, ADMIN, Some(c.project)).await.unwrap();
    let reworded = receipts.iter().find(|r| r["action"] == "reworded").unwrap();
    assert_eq!((&reworded["others"][0]["body"], &reworded["entry"]["body"]), (&json!(first), &json!(second)));
}

/// Every list is there in short lines, with counts where a limit cuts, for
/// the caller and nobody else.
async fn a_streams_context_comes_in_short_lines(c: Case) {
    let stream = stream_seven(&c).await;
    let number = async |kind: &str, title: &str| -> i32 {
        let (table, name) = match kind {
            "decision" => ("decisions", "decision_title(body)"),
            kind => (if kind == "flag" { "flags" } else { "features" }, "title"),
        };
        c.scalar(&format!(
            "SELECT number FROM {kind}_numbers JOIN {table} ON id={kind}_id WHERE {name}='{title}'"
        ))
        .await
    };
    let admin = c.grant(ADMIN, c.project, "PLN").await;
    let one = json!({"kind":"context","number":1});
    let r = read(&admin, one.clone()).await;
    assert!(r.ok && r.text.len() <= MAX_TEXT, "{}", r.text);
    let day: String = c
        .scalar("SELECT to_char(now() AT TIME ZONE 'UTC','FMDD FMMonth YYYY')")
        .await;
    let invoices = number("feature", "Invoices").await;
    let (euros, record) = (
        number("decision", "Prices in euros").await,
        number("decision", "An older record").await,
    );
    let related = number("decision", "Related 12").await;
    let start = format!(
        "{}Stream #1 · Billing: What is billed.
Read {day}. This chat has it now. Changes come as a note; read one item with its kind and number.

Stream decisions (yours, 2):
- Decision #{euros} · Prices in euros · from Feature #{invoices}
- Decision #{record} · An older record

Related decisions (10 of 12):
- Decision #{related} · Related 12 · from Stream #2
",
        read::HEAD
    );
    assert!(r.text.starts_with(&start), "{}\n\n{start}", r.text);
    let features = format!(
        "
Teammates: 1 decision in this stream. Read them with kind stream, number 1.

Features (2 open, 10 of 12 shipped, 1 retired):
- Feature #{invoices} · Invoices · next · Sends invoices.
- Feature #{} · Ideas · brainstorm · {}word…
- Feature #{} · Shipped 1 · shipped
",
        number("feature", "Ideas").await,
        "word ".repeat(31),
        number("feature", "Shipped 1").await
    );
    assert!(r.text.contains(&features), "{}\n\n{features}", r.text);
    let flags = format!(
        "
Open flags (20 of 25):
- Flag #{} · Cents are lost · high priority · Feature #{invoices}
- Flag #",
        number("flag", "Cents are lost").await
    );
    assert!(r.text.contains(&flags), "{}\n\n{flags}", r.text);
    for absent in [
        "LONG",
        "teammate decided",
        "whole project",
        "private habit",
        "Dropped",
        "Elsewhere",
        "Settled",
        "Related 2 ",
        "Shipped 11",
    ] {
        assert!(!r.text.contains(absent), "{absent}: {}", r.text);
    }

    // The member's own, and the others' as a count.
    let member = c.grant(MEMBER, c.project, "DEV").await;
    let r = read(&member, one.clone()).await;
    assert!(
        r.text.contains("(yours, 1):\n- Decision #")
            && r.text.contains("What a teammate decided")
            && r.text.contains("Teammates: 2 decisions in this stream.")
            && !r.text.contains("euros")
            && !r.text.contains("older record")
            && !r.text.contains("Related"),
        "{}",
        r.text
    );

    // The card's stream needs no number, and its decisions are in the
    // session's start. A chat without a card names the stream.
    let mut carded = c.grant(ADMIN, c.project, "DEV").await;
    carded.feature = Some(
        c.scalar("SELECT id FROM features WHERE title='Invoices'")
            .await,
    );
    let r = read(&carded, json!({"kind":"context"})).await;
    assert!(
        r.ok && r.text.contains(
            "\n\nThis session has this stream's decisions from its start.\n\nFeatures (2 open"
        ) && !r.text.contains("euros")
            && !r.text.contains("Teammates"),
        "{}",
        r.text
    );
    let plain = c.grant(ADMIN, c.project, "DEV").await;
    let r = read(&plain, json!({"kind":"context"})).await;
    assert!(!r.ok && r.text == context::NO_CARD, "{}", r.text);
    let r = read(&plain, json!({"kind":"context","number":9})).await;
    assert!(
        !r.ok && r.text == "No stream numbered 9 in this project.",
        "{}",
        r.text
    );
    // Another project's chat has no such stream, and a removed member none at all.
    let r = read(&c.grant(ADMIN, c.other, "DEV").await, one.clone()).await;
    assert!(!r.ok && !r.text.contains("Billing"), "{}", r.text);
    c.exec(&format!(
        "DELETE FROM members WHERE login='{MEMBER}' AND project_id='{}'",
        c.project
    ))
    .await;
    let r = read(&c.grant(MEMBER, c.project, "DEV").await, one.clone()).await;
    assert!(
        !r.ok && r.text == "Project access was removed.",
        "{}",
        r.text
    );

    // More than one answer holds: whole lines go and the counts say so.
    c.exec(&format!(
        "INSERT INTO features(project_id,stream_id,title,summary,status)
            SELECT '{}','{stream}','Open '||n||repeat(' wide',30),repeat('x',400),'next' FROM generate_series(1,90) n",
        c.project
    ))
    .await;
    let r = read(&plain, one).await;
    assert!(
        r.ok && r.text.len() <= MAX_TEXT && !r.text.contains("Shortened"),
        "{}",
        r.text
    );
    assert!(
        r.text.contains("(yours, 2):")
            && r.text.contains(" of 92 open, 0 of 12 shipped, 1 retired):"),
        "{}",
        r.text
    );
}

/// The row is the count: for the chat in all its sessions, for a step with
/// the repair that goes on in its session, and for a subagent.
async fn a_streams_context_comes_once_per_thread(c: Case) {
    stream_seven(&c).await;
    let one = || json!({"kind":"context","number":1});
    let day: String = c
        .scalar("SELECT to_char(now() AT TIME ZONE 'UTC','FMDD FMMonth YYYY')")
        .await;
    let had = format!(
        "This chat already has the context of Stream #1, read on {day}. Changes come as a note. Read one item with its kind and number."
    );
    let full = |r: &Reply| r.ok && r.text.contains("Open flags (");

    // Two at once in one chat.
    let g = c.grant(ADMIN, c.project, "PLN").await;
    let (a, b) = tokio::join!(read(&g, one()), read(&g, one()));
    assert!(a.ok && b.ok);
    let (packet, sentence) = if full(&a) { (a, b) } else { (b, a) };
    assert!(full(&packet), "{}", packet.text);
    assert_eq!(sentence.text, had);
    assert_eq!(read(&g, one()).await.text, had);
    assert_eq!(
        c.scalar::<i64>("SELECT count(*) FROM stream_contexts")
            .await,
        1
    );
    // Another stream is another count.
    assert!(full(&read(&g, json!({"kind":"context","number":2})).await));
    // A later turn of the chat, in another session, has it too.
    let chat: Uuid = c
        .scalar(&format!(
            "SELECT conversation_id FROM runs WHERE id='{}'",
            g.run
        ))
        .await;
    c.exec("UPDATE runs SET status='complete'").await;
    let later: Uuid = c
        .scalar(&format!(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify) VALUES('{chat}','ask','more','true','true') RETURNING id"
        ))
        .await;
    let fresh = Grant {
        run: later,
        launch: Uuid::new_v4(),
        ..g.clone()
    };
    assert_eq!(read(&fresh, one()).await.text, had);
    // Every kind of turn has the kind, on every harness.
    for provider in ["codex", "claude", "opencode"] {
        for kind in ["ask", "build", "sprint", "review"] {
            let lead = crate::models::Lead {
                provider: provider.into(),
                model: None,
                effort: None,
            };
            let job = Job {
                records: Some(g.clone()),
                ..Job::bare(
                    ("codex".as_ref(), "claude".as_ref()),
                    kind,
                    &lead,
                    String::new(),
                )
            };
            let (grant, write) = offered(&job).unwrap();
            let kinds =
                Turn::new(grant, write).specs()[0].schema["properties"]["kind"]["enum"].clone();
            assert!(
                kinds.as_array().unwrap().contains(&json!("context")),
                "{provider} {kind}"
            );
        }
    }
    assert!(GUIDANCE.contains(context_guidance!()) && READ_GUIDANCE.contains(context_guidance!()));
    // A subagent of it has not, and its lists are not the chat's.
    let helper = Grant {
        launch: Uuid::new_v4(),
        ..g.read_only()
    };
    assert!(full(&read(&helper, one()).await));
    assert_eq!(read(&helper, one()).await.text, had);

    // Reviewed work: DEV builds in the chat's session, REV reads for itself
    // and a repair goes on in the session of the step that began it.
    let work = c.grant(ADMIN, c.project, "DEV").await;
    c.exec(&format!(
        "UPDATE runs SET kind='build',status='running',delivery='{{}}' WHERE id='{}'",
        work.run
    ))
    .await;
    let step = async |step: &str, session: Option<Uuid>, before: Option<Uuid>| {
        c.exec(&format!(
            "UPDATE runs SET status='complete' WHERE parent_run='{}' AND status='running'",
            work.run
        ))
        .await;
        let id: Uuid = c
            .scalar(&format!(
                "INSERT INTO runs(parent_run,kind,step,prompt,dev,verify,status,created_at)
                 VALUES('{}','step','{step}','','','','running',clock_timestamp()) RETURNING id",
                work.run
            ))
            .await;
        let turn = Grant {
            step: step == "review",
            session: before,
            launch: Uuid::new_v4(),
            ..work.clone()
        };
        let reply = read(&turn, one()).await;
        assert_eq!(read(&turn, one()).await.text, had, "{step}");
        if let Some(session) = session {
            c.exec(&format!(
                "UPDATE runs SET session_id='{session}' WHERE id='{id}'"
            ))
            .await;
        }
        (id, full(&reply))
    };
    let (dev, fixer) = (Uuid::new_v4(), Uuid::new_v4());
    let work_chat: Uuid = c
        .scalar(&format!(
            "SELECT conversation_id FROM runs WHERE id='{}'",
            work.run
        ))
        .await;
    assert!(step("develop", Some(dev), None).await.1);
    assert_eq!(
        c.scalar::<i64>(&format!(
            "SELECT count(*) FROM stream_contexts WHERE thread='{work_chat}'"
        ))
        .await,
        1
    );
    assert!(step("review", Some(Uuid::new_v4()), None).await.1);
    assert!(!step("repair", Some(dev), Some(dev)).await.1);
    // One that started fresh reads, and the next one in its session has it.
    assert!(step("repair", Some(fixer), None).await.1);
    let (again, read_again) = step("repair", Some(fixer), Some(fixer)).await;
    assert!(!read_again);
    // A step that starts over in a new session lost what the first had read.
    let over = |session| Grant {
        session,
        launch: Uuid::new_v4(),
        ..work.clone()
    };
    c.exec(&format!(
        "UPDATE runs SET session_id=NULL WHERE id='{again}'"
    ))
    .await;
    assert!(full(&read(&over(None), one()).await));
    assert!(full(&read(&over(None), one()).await));
    // A unit in a new session began with the chat's own start, which has it.
    assert!(!step("unit", None, None).await.1);

    // The rows go with the chat.
    c.exec(&format!(
        "DELETE FROM runs WHERE parent_run='{0}'; DELETE FROM runs WHERE id='{0}'; DELETE FROM conversations WHERE id='{work_chat}'",
        work.run
    ))
    .await;
    assert_eq!(
        c.scalar::<i64>(&format!(
            "SELECT count(*) FROM stream_contexts WHERE conversation_id='{work_chat}'"
        ))
        .await,
        0
    );
}

#[test]
fn only_planner_chats_describe_decision_clean_up() {
    for planner in [false, true] {
        let tools = specs(true, planner);
        let kinds = tools[0].schema["properties"]["kind"]["enum"]
            .as_array()
            .unwrap();
        let write = &tools[1];
        let fields = write.schema["properties"].as_object().unwrap();
        let actions = fields["action"]["enum"].as_array().unwrap();
        assert_eq!(kinds.contains(&json!("clean_up")), planner);
        assert_eq!(actions.contains(&json!("clean_up_decisions")), planner);
        assert_eq!(fields.contains_key("changes"), planner);
        assert_eq!(write.description.contains("decisions-maintenance"), planner);
    }
}
