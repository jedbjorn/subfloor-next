//! The findings store against a real database: collapse, the last ten
//! places, auto-close on rotation, reopening, and who may see and handle.
use super::*;
use crate::{Config, connections::Access, test_db::Cluster, vault::detect::Direction};
use clap::Parser;
use std::sync::Arc;
use tokio::sync::{broadcast, watch};

const ADMIN: &str = "admin@example.test";
const ALICE: &str = "alice@example.test";
const BOB: &str = "bob@example.test";
const OUTSIDER: &str = "outsider@example.test";

fn app(db: PgPool) -> App {
    App {
        cfg: Arc::new(Config::parse_from(["subfloord", "--state", "/nonexistent"])),
        db,
        events: broadcast::channel(64).0,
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

    /// A chat of `login` in `project` (None: a DevOps chat) and one run.
    async fn run(&self, login: &str, project: Option<Uuid>, title: &str) -> Uuid {
        sqlx::query_scalar(
            "WITH c AS (INSERT INTO conversations(project_id,owner_login,role,title)
                VALUES($1,$2,CASE WHEN $1::uuid IS NULL THEN 'OPS' ELSE 'DEV' END,$3) RETURNING id)
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify)
             SELECT id,'ask','request','true','true' FROM c RETURNING id",
        )
        .bind(project)
        .bind(login)
        .bind(title)
        .fetch_one(&self.app.db)
        .await
        .unwrap()
    }

    async fn see(&self, run: Uuid, kind: Kind, fingerprint: &str, surface: &'static str) {
        let sighting = Sighting {
            pattern: None,
            surface,
            detail: format!("{surface} detail"),
            direction: Direction::Command,
            passage: None,
        };
        record(&self.app, Scope::run(run), kind, fingerprint, &sighting)
            .await
            .unwrap();
    }

    async fn list(&self, login: &str) -> Vec<Value> {
        visible(&self.app.db, login, None, None).await.unwrap()
    }

    async fn handle(&self, login: &str, id: &str) -> Result<Value, StatusCodeOnly> {
        handle(
            State(self.app.clone()),
            Extension(Operator(login.into())),
            Path(id.parse().unwrap()),
        )
        .await
        .map(|Json(v)| v)
        .map_err(|e| StatusCodeOnly(e.0.as_u16()))
    }

    async fn reopen(&self, login: &str, id: &str) -> Result<Value, StatusCodeOnly> {
        reopen(
            State(self.app.clone()),
            Extension(Operator(login.into())),
            Path(id.parse().unwrap()),
        )
        .await
        .map(|Json(v)| v)
        .map_err(|e| StatusCodeOnly(e.0.as_u16()))
    }
}

#[derive(Debug, PartialEq)]
struct StatusCodeOnly(u16);

const GITHUB: Kind = Kind::Shape("GitHub token");

#[test]
fn findings_store() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("exposure database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let admin = cluster.pool("postgres").await;
        sqlx::query("CREATE DATABASE template_exposure")
            .execute(&admin)
            .await
            .unwrap();
        let template = cluster.pool("template_exposure").await;
        sqlx::migrate!().run(&template).await.unwrap();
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
        let case = async || {
            // Keep just one copy in the disposable cluster's bounded scratch space.
            sqlx::query("DROP DATABASE IF EXISTS exposure WITH (FORCE)")
                .execute(&admin)
                .await
                .unwrap();
            sqlx::query("CREATE DATABASE exposure TEMPLATE template_exposure")
                .execute(&admin)
                .await
                .unwrap();
            let db = cluster.pool("exposure").await;
            let mut ids = vec![];
            for i in 0..2 {
                ids.push(
                    sqlx::query_scalar::<_, Uuid>(
                        "INSERT INTO projects(path,name,mode,dev,verify)
                         VALUES ($1,$2,'small','true','true') RETURNING id",
                    )
                    .bind(format!("/nowhere/exposure/{i}"))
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
                "INSERT INTO operators(login) VALUES('local'),('{ADMIN}'),('{ALICE}'),('{BOB}'),('{OUTSIDER}');
                 INSERT INTO members(project_id,login,role) VALUES
                    ('{p}','local','admin'),('{p}','{ADMIN}','admin'),
                    ('{p}','{ALICE}','user'),('{p}','{BOB}','user'),('{o}','{OUTSIDER}','admin')",
                p = case.project,
                o = case.other
            ))
            .await;
            case
        };
        repeats_collapse_with_the_last_ten_places(case().await).await;
        exceptions_quiet_only_matching_warnings(case().await).await;
        server_exceptions_belong_only_to_the_owner(case().await).await;
        unshaped_exceptions_are_exact(case().await).await;
        rotation_closes_and_handled_reopens(case().await).await;
        who_sees_and_handles(case().await).await;
        a_mark_goes_only_when_the_text_was_compared(case().await).await;
        steps_mark_their_envelope_and_titles_are_cleaned(case().await).await;
        places_kept_before_are_cleaned_once(case().await).await;
        passages_hold_no_value_and_go_with_the_warning(case().await).await;
    });
}

async fn passages_hold_no_value_and_go_with_the_warning(c: Case) {
    let value = ["Winter", "Garden", "4711"].concat();
    let beside = ["Summer", "Harbour", "0815"].concat();
    let text =
        format!("$ ./deploy {value}\nDB_PASS={beside} password={value} --now\nthen again\n{value}");
    let alice = c.run(ALICE, Some(c.project), "deploy").await;
    let bob = c.run(BOB, Some(c.project), "other").await;
    let open = async |login: &str| {
        let mut list = c.list(login).await;
        list.retain(|f| f["status"] == "open");
        list
    };
    let kept = async || -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM exposure_findings f,jsonb_array_elements(f.sightings) p
             WHERE jsonb_typeof(p->'passage')='object'",
        )
        .fetch_one(&c.app.db)
        .await
        .unwrap()
    };
    // The whole rows and the whole answers, searched for every piece of both.
    let clean = async |place: &str| {
        let rows: String = sqlx::query_scalar(
            "SELECT coalesce(string_agg(to_jsonb(f)::text,' '),'') FROM exposure_findings f",
        )
        .fetch_one(&c.app.db)
        .await
        .unwrap();
        let mut all = rows;
        for login in [LOCAL, ADMIN, ALICE, BOB] {
            all += &list(State(c.app.clone()), Extension(Operator(login.into())), Query(View::default()))
                .await
                .unwrap()
                .0
                .to_string();
        }
        for secret in [&value, &beside] {
            for i in 0..=secret.len() - 4 {
                let piece = &secret[i..i + 4];
                // Digits alone also turn up in times and IDs.
                let own = !piece.bytes().all(|b| b.is_ascii_hexdigit());
                assert!(!own || !all.contains(piece), "{place}: piece {i}");
            }
        }
    };
    detect::scan_command(&c.app, alice, text.clone()).await;
    clean("found").await;
    let mine = open(ALICE).await.remove(0);
    let place = &mine["places"][0];
    assert_eq!(place["passage"]["length"], 16);
    assert_eq!(place["passage"]["before"], "…\n… password=");
    assert_eq!(place["passage"]["after"], "…\nthen again");
    assert_eq!(place["own"], true);
    // The place's own access: an admin may read it, not open the chat; Bob neither.
    let admin = &open(ADMIN).await[0]["places"][0];
    assert_eq!(admin["passage"], place["passage"]);
    assert!(admin.get("own").is_none());
    assert!(open(BOB).await.is_empty());
    // Seen by Bob too: each gets the lines of a place they may see.
    detect::scan_command(&c.app, bob, format!("bobs line\npassword={value}")).await;
    clean("seen twice").await;
    assert_eq!(kept().await, 2);
    assert_eq!(
        open(BOB).await[0]["places"][0]["passage"]["before"],
        "bobs line\npassword="
    );
    assert_eq!(
        open(ALICE).await[0]["places"][0]["passage"],
        place["passage"]
    );
    let admin = &open(ADMIN).await[0]["places"];
    assert!(admin[0]["passage"].is_object() && admin[1].get("passage").is_none());
    // A deleted chat takes its lines, and only its own.
    c.exec(&format!(
        "DELETE FROM runs WHERE id='{bob}'; DELETE FROM conversations WHERE title='other'"
    ))
    .await;
    assert_eq!(kept().await, 1);
    let left = &open(ADMIN).await[0]["places"];
    assert!(left[0].get("passage").is_none());
    assert_eq!(left.as_array().unwrap().len(), 2);
    // Handled: gone. Reopened: a warning without lines, as an older one.
    let id = mine["id"].as_str().unwrap();
    c.handle(ALICE, id).await.unwrap();
    assert_eq!(kept().await, 0);
    let again = c.reopen(ALICE, id).await.unwrap();
    assert!(again["finding"]["places"][0].get("passage").is_none());
    // An exception and a rotation take them as well.
    let next = c.run(ALICE, Some(c.project), "next").await;
    detect::scan_command(&c.app, next, text).await;
    assert_eq!(kept().await, 1);
    let _ = except(
        State(c.app.clone()),
        Extension(Operator(ALICE.into())),
        Path(id.parse().unwrap()),
    )
    .await
    .unwrap();
    assert_eq!(kept().await, 0);
    let entry = Uuid::new_v4();
    c.exec(&format!(
        "INSERT INTO exposure_findings(fingerprint,entry_id,first_seen,sightings) VALUES
            ('999999999999','{entry}',now()-interval '1 minute','[{{\"at\":1,\"passage\":{{\"before\":\"\",\"length\":9,\"after\":\"\"}}}}]');
         INSERT INTO vault_events(entry_id,action,remote) VALUES('{entry}','rotate',false)"
    ))
    .await;
    assert_eq!(kept().await, 1);
    assert_eq!(c.list(LOCAL).await[0]["handled_by"], "rotation");
    assert_eq!(kept().await, 0);
    clean("handled").await;
}

async fn places_kept_before_are_cleaned_once(c: Case) {
    let run = c.run(ALICE, Some(c.project), "deploy").await;
    c.see(run, GITHUB, "777777777777", "shell").await;
    c.see(run, GITHUB, "888888888888", "shell").await;
    let key = format!("{}-{}", "glpat", "x7Kq2mVb9TzR4wLcY8nD");
    // As the version before kept it, and a row of this one beside it.
    c.exec(&format!(
        "UPDATE exposure_findings SET tidy=fingerprint<>'777777777777',
            sightings=jsonb_set(sightings,'{{0,detail}}',to_jsonb('deploy {key} now'::text))"
    ))
    .await;
    tidy(&c.app.db).await.unwrap();
    let details: Vec<String> = sqlx::query_scalar(
        "SELECT sightings#>>'{0,detail}' FROM exposure_findings WHERE tidy ORDER BY fingerprint",
    )
    .fetch_all(&c.app.db)
    .await
    .unwrap();
    assert_eq!(details[0], "deploy … now");
    assert!(
        details[1].contains(&key),
        "cleaned once, not at every start"
    );
    let kept: Value = sqlx::query_scalar(
        "SELECT sightings->0 FROM exposure_findings WHERE fingerprint='777777777777'",
    )
    .fetch_one(&c.app.db)
    .await
    .unwrap();
    assert_eq!(kept["run"], json!(run));
    assert_eq!(kept["surface"], "shell");
}

async fn repeats_collapse_with_the_last_ten_places(c: Case) {
    let first = c.run(ALICE, Some(c.project), "first").await;
    let second = c.run(ALICE, Some(c.project), "second").await;
    c.see(first, GITHUB, "aaaaaaaaaaaa", "answer").await;
    c.see(second, GITHUB, "aaaaaaaaaaaa", "check").await;
    let list = c.list(ADMIN).await;
    assert_eq!(list.len(), 1);
    let f = &list[0];
    assert_eq!(
        (f["count"].as_i64(), f["kind"].as_str()),
        (Some(2), Some("shape"))
    );
    assert_eq!(f["rule"], "GitHub token");
    // Newest first, with where and how.
    assert_eq!(f["places"][0]["surface"], "check");
    assert_eq!(f["places"][0]["run"], json!(second));
    assert_eq!(f["places"][1]["chat_title"], "first");
    assert_eq!(f["places"][1]["direction"], "command");
    assert!(f["first_seen"].as_str() <= f["last_seen"].as_str());
    for _ in 0..12 {
        c.see(first, GITHUB, "aaaaaaaaaaaa", "answer").await;
    }
    let f = &c.list(ADMIN).await[0];
    assert_eq!(f["count"], 14);
    assert_eq!(f["places"].as_array().unwrap().len(), 10);
    // Another secret, and the same secret in another project, are separate.
    c.see(first, GITHUB, "bbbbbbbbbbbb", "answer").await;
    let elsewhere = c.run(OUTSIDER, Some(c.other), "theirs").await;
    c.see(elsewhere, GITHUB, "aaaaaaaaaaaa", "answer").await;
    assert_eq!(c.list(ADMIN).await.len(), 2);
    assert_eq!(c.list(OUTSIDER).await.len(), 1);
}

async fn rotation_closes_and_handled_reopens(c: Case) {
    let entry = Uuid::new_v4();
    let vault = Kind::Vault {
        entry,
        previous: false,
    };
    let run = c.run("local", Some(c.project), "chat").await;
    // A rotation before the finding was seen does not close it.
    c.exec(&format!(
        "INSERT INTO vault_events(entry_id,action,remote,at) VALUES('{entry}','rotate',false,now()-interval '1 hour')"
    ))
    .await;
    c.see(run, vault, "cccccccccccc", "answer").await;
    let f = &c.list("local").await[0];
    assert_eq!(
        (f["status"].as_str(), f["kind"].as_str()),
        (Some("open"), Some("vault"))
    );
    assert_eq!(f["entry_exists"], false);
    c.exec(&format!(
        "UPDATE exposure_findings SET first_seen=now()-interval '1 minute';
         INSERT INTO vault_events(entry_id,action,remote) VALUES('{entry}','rotate',false)"
    ))
    .await;
    let f = &c.list("local").await[0];
    assert_eq!(
        (f["status"].as_str(), f["handled_by"].as_str()),
        (Some("handled"), Some("rotation"))
    );
    assert_eq!(
        c.reopen("local", f["id"].as_str().unwrap()).await,
        Err(StatusCodeOnly(409))
    );
    assert!(attention(&c.app.db, "local").await.unwrap().is_empty());
    // The old value seen again stays closed.
    c.see(run, vault, "cccccccccccc", "check").await;
    let f = &c.list("local").await[0];
    assert_eq!(
        (f["status"].as_str(), f["count"].as_i64()),
        (Some("handled"), Some(2))
    );
    // A value already rotated out (grace window) needs no rotation.
    let old = Kind::Vault {
        entry,
        previous: true,
    };
    c.see(run, old, "dddddddddddd", "answer").await;
    let list = c.list("local").await;
    let f = list
        .iter()
        .find(|f| f["places"][0]["surface"] == "answer" && f["count"] == 1)
        .unwrap();
    assert_eq!(f["handled_by"], "rotation");
    // Marked handled by hand, then seen again: open again.
    c.see(run, GITHUB, "eeeeeeeeeeee", "answer").await;
    let id = c
        .list("local")
        .await
        .into_iter()
        .find(|f| f["kind"] == "shape")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let handled = c.handle("local", &id).await.unwrap();
    assert_eq!(handled["finding"]["handled_by"], "local");
    c.see(run, GITHUB, "eeeeeeeeeeee", "check").await;
    let f = c
        .list("local")
        .await
        .into_iter()
        .find(|f| f["id"] == id.as_str())
        .unwrap();
    assert_eq!(f["status"], "open");
    assert!(f.get("handled_by").is_none());
}

async fn who_sees_and_handles(c: Case) {
    let alice = c.run(ALICE, Some(c.project), "alice chat").await;
    let bob = c.run(BOB, Some(c.project), "bob chat").await;
    let ops = c.run("local", None, "devops").await;
    c.see(alice, GITHUB, "111111111111", "answer").await;
    c.see(bob, GITHUB, "111111111111", "answer").await;
    c.see(bob, GITHUB, "222222222222", "answer").await;
    let entry = Uuid::new_v4();
    c.see(
        alice,
        Kind::Vault {
            entry,
            previous: false,
        },
        "333333333333",
        "answer",
    )
    .await;
    c.see(ops, GITHUB, "444444444444", "chat message").await;
    // Alice: the shared finding only, and only her own place in it.
    let mine = c.list(ALICE).await;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["count"], 2);
    assert_eq!(mine[0]["places"].as_array().unwrap().len(), 1);
    assert_eq!(mine[0]["places"][0]["run"], json!(alice));
    // Bob: both of his. The admin: both project shapes, never a vault or server one.
    assert_eq!(c.list(BOB).await.len(), 2);
    let admin = c.list(ADMIN).await;
    assert_eq!(admin.len(), 2);
    assert!(
        admin
            .iter()
            .all(|f| f["kind"] == "shape" && f["project_id"] == json!(c.project))
    );
    assert_eq!(
        admin.iter().find(|f| f["count"] == 2).unwrap()["places"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // The owner: everything, the DevOps one with no project.
    let owner = c.list("local").await;
    assert_eq!(owner.len(), 4);
    assert!(owner.iter().any(|f| f["project_id"].is_null()));
    assert_eq!(attention(&c.app.db, "local").await.unwrap().len(), 4);
    assert_eq!(attention(&c.app.db, ALICE).await.unwrap().len(), 1);
    assert!(c.list(OUTSIDER).await.is_empty());
    assert!(attention(&c.app.db, OUTSIDER).await.unwrap().is_empty());
    // Bob cannot handle what he cannot see; Alice can handle hers.
    let vault_id = owner.iter().find(|f| f["kind"] == "vault").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(c.handle(ALICE, &vault_id).await, Err(StatusCodeOnly(404)));
    let bobs = c
        .list(BOB)
        .await
        .into_iter()
        .find(|f| f["count"] == 1)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(c.handle(ALICE, &bobs).await, Err(StatusCodeOnly(404)));
    assert_eq!(c.handle(OUTSIDER, &bobs).await, Err(StatusCodeOnly(404)));
    let shared = mine[0]["id"].as_str().unwrap();
    let done = c.handle(ALICE, shared).await.unwrap();
    assert_eq!(done["finding"]["status"], "handled");
    assert_eq!(done["finding"]["handled_by"], ALICE);
    // Handling twice is harmless and keeps the first handler.
    let again = c.handle(ADMIN, shared).await.unwrap();
    assert_eq!(again["finding"]["handled_by"], ALICE);
    c.handle(BOB, &bobs).await.unwrap();
    c.handle("local", &vault_id).await.unwrap();
    let server = owner.iter().find(|f| f["project_id"].is_null()).unwrap()["id"]
        .as_str()
        .unwrap();
    c.handle("local", server).await.unwrap();
    assert!(attention(&c.app.db, "local").await.unwrap().is_empty());

    // History retains older findings and orders them by handling, not sighting.
    c.exec(&format!(
        "UPDATE exposure_findings SET handled_at=now()-interval '2 days',last_seen=now() WHERE id='{shared}'"
    ))
    .await;
    let history = c.list(ADMIN).await;
    assert_eq!(history[0]["id"], bobs);
    assert_eq!(history[1]["id"], shared);

    // Reopen uses exactly the same scope as Handle, also in history.
    for (caller, id) in [
        (ALICE, &*bobs),
        (OUTSIDER, &bobs),
        (ALICE, &vault_id),
        (ADMIN, server),
    ] {
        assert_eq!(c.reopen(caller, id).await, Err(StatusCodeOnly(404)));
    }
    let reopened = c.reopen(ALICE, shared).await.unwrap();
    let f = &reopened["finding"];
    assert_eq!(f["status"], "open");
    assert!(f.get("handled_by").is_none());
    assert!(f.get("handled_at").is_none());
    assert_eq!(f["count"], mine[0]["count"]);
    assert_eq!(f["places"], mine[0]["places"]);
    let open = attention(&c.app.db, ALICE).await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].0, Some(c.project));
    assert_eq!(
        c.reopen(ADMIN, &bobs).await.unwrap()["finding"]["status"],
        "open"
    );
}

async fn steps_mark_their_envelope_and_titles_are_cleaned(c: Case) {
    let token = format!("{}_{}", "ghp", "Zx9".repeat(12));
    let envelope = c
        .run(ALICE, Some(c.project), &format!("use {token} please"))
        .await;
    let step: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(kind,prompt,dev,verify,parent_run,step) VALUES('step','s','true','true',$1,'develop') RETURNING id",
    )
    .bind(envelope)
    .fetch_one(&c.app.db)
    .await
    .unwrap();
    c.see(step, GITHUB, "555555555555", "answer").await;
    let f = &c.list(ALICE).await[0];
    assert_eq!(f["places"][0]["run"], json!(envelope));
    let title = f["places"][0]["chat_title"].as_str().unwrap();
    assert!(
        !title.contains(&token) && title.starts_with("use …"),
        "{title}"
    );
    // Nothing known at all: a server-wide finding for the owner.
    record(
        &c.app,
        Scope::default(),
        GITHUB,
        "666666666666",
        &Sighting {
            pattern: None,
            surface: "error",
            detail: String::new(),
            direction: Direction::Host,
            passage: None,
        },
    )
    .await
    .unwrap();
    assert!(
        c.list("local")
            .await
            .iter()
            .any(|f| f["project_id"].is_null())
    );
    assert_eq!(c.list(ALICE).await.len(), 1);
    // A busy scanner's skipped text is noted against its turn.
    unscanned(&c.app, Scope::run(envelope), 3).await.unwrap();
    let skipped: i32 = sqlx::query_scalar("SELECT skipped FROM exposure_gaps WHERE run_id=$1")
        .bind(envelope)
        .fetch_one(&c.app.db)
        .await
        .unwrap();
    assert_eq!(skipped, 3);
}

/// Full memory: the turn that found no room stays marked for good.
async fn a_mark_goes_only_when_the_text_was_compared(c: Case) {
    let (kept, full) = (
        c.run(ALICE, Some(c.project), "kept").await,
        c.run(ALICE, Some(c.project), "full").await,
    );
    let most = "a ".repeat(20 << 20);
    detect::locked_meanwhile(&c.app, [(kept, most.clone()), (full, most)]).await;
    let marked: Vec<Uuid> = sqlx::query_scalar("SELECT run_id FROM exposure_gaps")
        .fetch_all(&c.app.db)
        .await
        .unwrap();
    assert_eq!(marked, [full]);
}

async fn exceptions_quiet_only_matching_warnings(c: Case) {
    let run = c.run(ALICE, Some(c.project), "test").await;
    let elsewhere = c.run(OUTSIDER, Some(c.other), "other").await;
    let actor = |name: &str| Extension(Operator(name.into()));
    let state = State(c.app.clone());
    let history = async |login: &str| {
        exceptions(state.clone(), actor(login), Query(Listing::default()))
            .await
            .unwrap()
            .0
    };
    let change = async |login: &str, id, enabled| {
        change_exception(
            state.clone(),
            actor(login),
            Path(id),
            Json(Change { enabled }),
        )
        .await
    };
    let scan = async |text: String| detect::scan_command(&c.app, run, text).await;
    let marker = format!("{}/failed/1234567890.123456", Uuid::new_v4());
    let board = format!("AssertionError: {{'board': {{'history': False, 'token': '{marker}'}}}}");
    scan(format!("{board}\n{board}")).await;
    assert!(c.list(ADMIN).await.is_empty());
    assert!(attention(&c.app.db, ADMIN).await.unwrap().is_empty());
    let log = history(ALICE).await;
    assert_eq!(log[0]["builtin"], "Board marker");
    assert_eq!(log[0]["count"], 2);
    assert_eq!(history(BOB).await, json!([]));
    let id = log[0]["id"].as_str().unwrap().parse().unwrap();
    let places = matches(
        state.clone(),
        actor(ADMIN),
        Path(id),
        Query(Page { before: None }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(places[0]["run"], json!(run));
    assert_eq!(places[0]["direction"], "command");
    assert!(places[0]["at"].is_string());
    assert!(change(OUTSIDER, id, false).await.is_err());
    let _ = change(ADMIN, id, false).await.unwrap();
    scan(board.clone()).await;
    let warning = c.list(ALICE).await.pop().unwrap();
    let wid = warning["id"].as_str().unwrap();
    c.handle(ALICE, wid).await.unwrap();
    let _ = change(ADMIN, id, true).await.unwrap();
    scan(board).await;
    assert_eq!(history(ALICE).await[0]["count"], 3);
    scan(format!("token={}/blocked/42", Uuid::new_v4())).await;
    scan("token = str(uuid.uuid4())".into()).await;
    scan("secret: secrets.token_hex(24)".into()).await;
    assert_eq!(history(ADMIN).await.as_array().unwrap().len(), 4);
    assert!(attention(&c.app.db, ADMIN).await.unwrap().is_empty());

    let first = format!("build/{}/15", Uuid::new_v4());
    let next = format!("retry/{}/16", Uuid::new_v4());
    scan(format!("job_token={first}")).await;
    let warning = &c.list(ALICE).await[0];
    assert_eq!(warning["places"][0]["pattern"]["key"], "job_token");
    let id = warning["id"].as_str().unwrap().parse().unwrap();
    assert!(except(state.clone(), actor(BOB), Path(id)).await.is_err());
    let saved = except(state.clone(), actor(ALICE), Path(id))
        .await
        .unwrap()
        .0;
    assert_eq!(saved["finding"]["status"], "handled");
    assert_eq!(saved["finding"]["places"][0]["excepted"], true);
    scan(format!("job_token={next}")).await;
    assert!(attention(&c.app.db, ADMIN).await.unwrap().is_empty());
    detect::scan_command(&c.app, elsewhere, format!("job_token={next}")).await;
    assert_eq!(c.list(OUTSIDER).await.len(), 1);
    scan(format!("other_token={next} job_token={next}/more")).await;
    assert_eq!(attention(&c.app.db, ADMIN).await.unwrap().len(), 2);

    let log = history(ALICE).await;
    let custom = log
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["builtin"].is_null())
        .unwrap();
    let rule = custom["id"].as_str().unwrap().parse().unwrap();
    assert!(change(BOB, rule, false).await.is_err());
    let _ = change(ALICE, rule, false).await.unwrap();
    scan(format!("job_token={first}")).await;
    assert_eq!(attention(&c.app.db, ADMIN).await.unwrap().len(), 3);
    // A handled warning can create the same exception from History.
    c.handle(ALICE, warning["id"].as_str().unwrap())
        .await
        .unwrap();
    let _ = except(state.clone(), actor(ALICE), Path(id)).await.unwrap();
    scan(format!("job_token={first}")).await;
    assert_eq!(attention(&c.app.db, ADMIN).await.unwrap().len(), 2);

    let rows: String = sqlx::query_scalar(
        "SELECT string_agg(row::text,' ') FROM (
            SELECT to_jsonb(f) AS row FROM exposure_findings f UNION ALL
            SELECT to_jsonb(e) FROM exposure_exceptions e UNION ALL
            SELECT to_jsonb(x) FROM exposure_matches x) t",
    )
    .fetch_one(&c.app.db)
    .await
    .unwrap();
    for value in [marker, first, next] {
        assert!(!rows.contains(&value));
        assert!(
            !json!([log, places, saved, c.list(ADMIN).await])
                .to_string()
                .contains(&value)
        );
    }
}

async fn server_exceptions_belong_only_to_the_owner(c: Case) {
    let ops = c.run(LOCAL, None, "DevOps").await;
    let project = c.run(ALICE, Some(c.project), "project").await;
    let state = State(c.app.clone());
    let actor = |name: &str| Extension(Operator(name.into()));
    let list = async |login: &str, server| {
        exceptions(
            state.clone(),
            actor(login),
            Query(Listing {
                project: None,
                server,
            }),
        )
        .await
        .unwrap()
        .0
    };
    detect::scan_command(&c.app, ops, format!("token={}/failed/42", Uuid::new_v4())).await;
    assert!(c.list(LOCAL).await.is_empty());
    let log = list(LOCAL, false).await;
    assert_eq!(log[0]["builtin"], "Board marker");
    assert_eq!(log[0]["count"], 1);
    assert!(log[0]["project"].is_null());
    assert_eq!(list(ADMIN, false).await, json!([]));
    assert_eq!(list(ADMIN, true).await, json!([]));

    let text = |n| format!("job_token=sample/{n}/example");
    detect::scan_command(&c.app, ops, text(1)).await;
    let id = c.list(LOCAL).await[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(except(state.clone(), actor(ADMIN), Path(id)).await.is_err());
    let saved = except(state.clone(), actor(LOCAL), Path(id))
        .await
        .unwrap()
        .0;
    assert_eq!(saved["finding"]["places"][0]["excepted"], true);
    let settings = list(LOCAL, true).await;
    let rule = settings
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["builtin"].is_null())
        .unwrap();
    assert_eq!(rule["count"], 0);
    assert_eq!(rule["manage"], true);
    let rule = rule["id"].as_str().unwrap().parse().unwrap();
    detect::scan_command(&c.app, ops, text(2)).await;
    assert!(attention(&c.app.db, LOCAL).await.unwrap().is_empty());
    let places = async |login: &str| {
        matches(
            state.clone(),
            actor(login),
            Path(rule),
            Query(Page { before: None }),
        )
        .await
        .unwrap()
        .0
    };
    assert_eq!(places(LOCAL).await[0]["run"], json!(ops));
    assert_eq!(places(ADMIN).await, json!([]));
    detect::scan_command(&c.app, project, text(2)).await;
    assert_eq!(c.list(ALICE).await[0]["status"], "open");
    let remove = async |login: &str| {
        change_exception(
            state.clone(),
            actor(login),
            Path(rule),
            Json(Change { enabled: false }),
        )
        .await
    };
    assert!(remove(ADMIN).await.is_err());
    let _ = remove(LOCAL).await.unwrap();
    detect::scan_command(&c.app, ops, text(1)).await;
    assert_eq!(
        visible(&c.app.db, LOCAL, Some(id), None).await.unwrap()[0]["status"],
        "open"
    );
}

async fn unshaped_exceptions_are_exact(c: Case) {
    let run = c.run(ALICE, Some(c.project), "examples").await;
    let next = c.run(ALICE, Some(c.project), "again").await;
    let state = State(c.app.clone());
    let actor = || Extension(Operator(ALICE.into()));
    let block = |n| {
        format!(
            "-----BEGIN {0} KEY-----\nexample {n}\n-----END {0} KEY-----",
            "PRIVATE"
        )
    };
    let pipe = |n| format!("password=example{n}|other456");
    let text = |n| format!("{}\n{}", block(n), pipe(n));
    detect::scan_command(&c.app, run, text(1)).await;
    let warnings = c.list(ALICE).await;
    assert_eq!(warnings.len(), 2);
    for warning in warnings {
        let id = warning["id"].as_str().unwrap().parse().unwrap();
        let saved = except(state.clone(), actor(), Path(id)).await.unwrap().0;
        assert_eq!(saved["finding"]["places"][0]["excepted"], true);
        assert!(saved["finding"]["places"][0]["pattern"]["shape"].is_null());
    }
    detect::scan_command(&c.app, next, text(1)).await;
    assert!(attention(&c.app.db, ALICE).await.unwrap().is_empty());
    let history = exceptions(state.clone(), actor(), Query(Listing::default()))
        .await
        .unwrap()
        .0;
    assert_eq!(history.as_array().unwrap().len(), 2);
    assert!(
        !json!([history, c.list(ALICE).await])
            .to_string()
            .contains("fingerprint")
    );
    let stored: String =
        sqlx::query_scalar("SELECT jsonb_agg(pattern)::text FROM exposure_exceptions")
            .fetch_one(&c.app.db)
            .await
            .unwrap();
    assert!(!stored.contains("example"));
    detect::scan_command(&c.app, next, text(2)).await;
    assert_eq!(attention(&c.app.db, ALICE).await.unwrap().len(), 2);
    detect::scan_command(&c.app, next, format!("other_{}", pipe(1))).await;
    assert_eq!(attention(&c.app.db, ALICE).await.unwrap().len(), 3);

    // A warning predating the pattern field can still be marked from History.
    c.exec("UPDATE exposure_findings SET sightings=jsonb_build_array((sightings->0)-'pattern') WHERE status='open'").await;
    let old = c
        .list(ALICE)
        .await
        .into_iter()
        .find(|f| f["rule"] == detect::PRIVATE_KEY && f["status"] == "open")
        .unwrap();
    let old_id = old["id"].as_str().unwrap();
    c.handle(ALICE, old_id).await.unwrap();
    let id = old_id.parse().unwrap();
    let _ = except(state, actor(), Path(id)).await.unwrap();
    detect::scan_command(&c.app, run, block(2)).await;
    assert_eq!(attention(&c.app.db, ALICE).await.unwrap().len(), 2);
}
