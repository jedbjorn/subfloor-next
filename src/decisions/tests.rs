//! The store against a real database: the upgrade from the shape before it,
//! the shape the database holds, the one limit, and each engine action with
//! its Undo and its refusal.
use super::*;
use crate::test_db::Cluster;
use sqlx::migrate::Migrator;

mod worker;

const OWNER: &str = "owner@example.test";
const MEMBER: &str = "member@example.test";

/// The migrations before this store, and all of them. Found by its name, so
/// that its number can move.
fn migrations() -> (Migrator, Migrator) {
    let all = sqlx::migrate!();
    let own = all
        .migrations
        .iter()
        .find(|m| m.description == "own entries")
        .expect("the store's migration")
        .version;
    let mut before = sqlx::migrate!();
    before.migrations.to_mut().retain(|m| m.version < own);
    (before, all)
}

async fn text(db: &PgPool, sql: &str) -> String {
    sqlx::query_scalar::<_, String>(sql)
        .fetch_one(db)
        .await
        .unwrap()
}

/// What agents are told and what the tool takes: one line, no quote of the
/// person and no approval. A filing for a feature is no longer a field.
#[test]
fn filing_asks_for_no_quote() {
    let guidance = decision_guidance!();
    // The guidance and the tool's description, as the spec gives them.
    assert_eq!(guidance, "Record what the person settled that would change a future agent's choices a month from now. If unsure, skip it. Use record_decision for a new or changed approach, requirement, prohibition, constraint or strong stance about what is built. It belongs to the stream of this chat's feature, so it holds for later work in that area; set project when it is about the whole project. Use record_preference for how the person wants their agents to work with them. It holds in this project; set global when their words say everywhere. Skip routine orders, tasks, bugs, observations, spec details, tentative ideas, repeats and your own choices. Write their intent with its conditions as one line in body (280 characters maximum), in your words or theirs. Do not quote them: the app attaches what they said. No private details. It is in force at once. Never ask for a confirmation or repeat the receipt.");
    for said in ["Do not quote them: the app attaches what they said", "It is in force at once", "280"] {
        assert!(guidance.contains(said), "{said}");
    }
    for gone in ["exact words", "words (", "approv", "Approv"] {
        assert!(!guidance.contains(gone), "{gone}");
    }
    let write = crate::records::specs(true).into_iter().find(|s| s.name == crate::records::WRITE).unwrap();
    let fields = write.schema["properties"].as_object().unwrap();
    assert!(!fields.contains_key("words") && fields.contains_key("project") && fields.contains_key("global"));
    assert!(!write.description.contains("words") && !write.description.contains("feature number only"));
    let tool = "record_decision (body: what the person settled, in one line; project true when it is about the whole project, not only the area of this chat's feature), record_preference (body; global true when it holds in all their projects)";
    assert!(write.description.contains(tool));
}

#[tokio::test]
async fn upgrade_gives_every_entry_to_its_person() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("decision upgrade skipped: PostgreSQL server tools are not installed");
        return;
    };
    let db = cluster.pool("postgres").await;
    let (before, all) = migrations();
    before.run(&db).await.unwrap();
    // As the release before left it: a decision one person wrote and another
    // accepted, a proposal from chat that waits, one a member wrote by hand,
    // a proposal from a v1 import, and two preferences.
    sqlx::raw_sql(&format!(
        "ALTER TABLE projects DROP CONSTRAINT active_assignment;
         INSERT INTO operators(login) VALUES('{OWNER}'),('{MEMBER}');
         INSERT INTO projects(id,path,name,mode,dev,verify)
            VALUES('00000000-0000-0000-0000-000000000001','/nowhere/upgrade','p','small','true','true');
         INSERT INTO members(project_id,login,role) SELECT id,'{OWNER}','admin' FROM projects;
         INSERT INTO members(project_id,login,role) SELECT id,'{MEMBER}','user' FROM projects;
         INSERT INTO streams(id,project_id,name) SELECT '00000000-0000-0000-0000-000000000051',id,'Area' FROM projects;
         INSERT INTO streams(id,project_id,name) SELECT '00000000-0000-0000-0000-000000000052',id,'Elsewhere' FROM projects;
         INSERT INTO features(id,project_id,title,status,stream_id) SELECT '00000000-0000-0000-0000-0000000000f1',id,'Card','next',
            '00000000-0000-0000-0000-000000000051' FROM projects;
         INSERT INTO conversations(id,project_id,owner_login,role,title)
            SELECT '00000000-0000-0000-0000-0000000000c1',id,'{MEMBER}','DEV','chat' FROM projects;
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify)
            VALUES('00000000-0000-0000-0000-0000000000a1','00000000-0000-0000-0000-0000000000c1','ask','Totals in euros','true','true');
         INSERT INTO decisions(id,project_id,author,accepted_by,body,status,later,stream_id) SELECT
            '00000000-0000-0000-0000-0000000000d1',id,'{MEMBER}','{OWNER}','# Accepted\nA long record.','active',true,
            '00000000-0000-0000-0000-000000000052' FROM projects;
         INSERT INTO decisions(id,project_id,author,accepted_by,body,status,memory,memory_feature,impact) SELECT
            '00000000-0000-0000-0000-0000000000d6',id,'{OWNER}','{OWNER}','Approved from chat, for one card.','active',true,
            '00000000-0000-0000-0000-0000000000f1',0.7 FROM projects;
         INSERT INTO feature_decisions(feature_id,decision_id)
            VALUES('00000000-0000-0000-0000-0000000000f1','00000000-0000-0000-0000-0000000000d6');
         INSERT INTO decisions(id,project_id,author,body,status,memory,memory_feature,impact,deferred,sources,created_at) SELECT
            '00000000-0000-0000-0000-0000000000d2',id,'{MEMBER}','Totals in euros.','proposed',true,
            '00000000-0000-0000-0000-0000000000f1',0.9,true,
            '[{{\"run\":\"00000000-0000-0000-0000-0000000000a1\",\"message\":\"prompt:00000000-0000-0000-0000-0000000000a1\"}}]',
            now()-interval '1 day' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status,memory,impact,supersedes,created_at) SELECT
            '00000000-0000-0000-0000-0000000000d5',id,'{OWNER}','Totals in dollars instead.','proposed',true,0.8,
            '00000000-0000-0000-0000-0000000000d1',now()-interval '2 days' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status,supersedes) SELECT
            '00000000-0000-0000-0000-0000000000d3',id,'{MEMBER}','By hand, waiting.','proposed',
            '00000000-0000-0000-0000-0000000000d1' FROM projects;
         INSERT INTO decision_links(decision_id,feature_id) VALUES
            ('00000000-0000-0000-0000-0000000000d2','00000000-0000-0000-0000-0000000000f1'),
            ('00000000-0000-0000-0000-0000000000d3','00000000-0000-0000-0000-0000000000f1');
         INSERT INTO decisions(id,project_id,author,body,status) SELECT
            '00000000-0000-0000-0000-0000000000d4',id,'{OWNER}','From v1.','proposed' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status) SELECT
            '00000000-0000-0000-0000-0000000000d8',id,'{OWNER}','Replaced long ago.','superseded' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status,supersedes) SELECT
            '00000000-0000-0000-0000-0000000000d7',id,'{MEMBER}','Too late to replace it.','proposed',
            '00000000-0000-0000-0000-0000000000d8' FROM projects;
         INSERT INTO legacy_imports(id,project_id,token,summary,project_stamp,fingerprint) SELECT
            '00000000-0000-0000-0000-0000000000e1',id,'t','{{}}','','' FROM projects;
         INSERT INTO legacy_items(import_id,kind,source_id,id,details) VALUES
            ('00000000-0000-0000-0000-0000000000e1','decision',1,'00000000-0000-0000-0000-0000000000d4','{{}}');
         INSERT INTO decision_submissions(project_id,login,body,relation,unjudged,outcome) SELECT
            id,'{MEMBER}','Old history.','new','off','hint' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status,created_at) SELECT
            '00000000-0000-0000-0000-0000000000da',id,'{OWNER}',
            E'# Six matters\n\n1. One.\n2. Two.\n3. Three.\n4. Four.\n5. Five.\n6. Six.','active',now()-interval '9 days' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status,created_at) SELECT
            '00000000-0000-0000-0000-0000000000db',id,'{OWNER}',repeat('One long line. ',20),'active',now()-interval '8 days' FROM projects;
         INSERT INTO decisions(id,project_id,author,body,status) SELECT
            '00000000-0000-0000-0000-0000000000dc',id,'{OWNER}','Short, written by hand.','active' FROM projects;
         INSERT INTO preferences(login,body,impact) VALUES('{OWNER}','Short replies.',0.9),('{MEMBER}','Tables first.',0.7)"
    ))
    .execute(&db)
    .await
    .unwrap();
    all.run(&db).await.unwrap();

    let entry = |id: &str| {
        format!(
            "SELECT concat_ws(' ',owner,status,coalesce(mark,'-'),coalesce(right(stream_id::text,2),'-'),
                coalesce(right(made_on::text,2),'-'))
             FROM entries WHERE id='00000000-0000-0000-0000-0000000000{id}'"
        )
    };
    // The decision is the accepter's, with its text, its Later mark and the
    // stream it had.
    assert_eq!(
        text(&db, &entry("d1")).await,
        format!("{OWNER} active later 52 -")
    );
    assert_eq!(
        text(&db, "SELECT body FROM decisions WHERE id='00000000-0000-0000-0000-0000000000d1'").await,
        "# Accepted\nA long record."
    );
    // Every long decision in force is in force and unchanged, is not counted
    // as written by hand, and has not had its pass, the oldest first. That is
    // a state of the record: none of them has a job. A short one has none.
    assert_eq!(
        text(&db, "SELECT string_agg(concat_ws(' ',right(id::text,2),status,distil,by_hand,distil_from<=now()),',' ORDER BY created_at,id)
                   FROM decisions WHERE distil IS NOT NULL").await,
        "da active waits f t,db active waits f t,d1 active waits f t"
    );
    assert_eq!(
        text(&db, "SELECT body FROM decisions WHERE id='00000000-0000-0000-0000-0000000000da'").await,
        "# Six matters\n\n1. One.\n2. Two.\n3. Three.\n4. Four.\n5. Five.\n6. Six."
    );
    assert_eq!(text(&db, &entry("dc")).await, format!("{OWNER} active - - -"));
    // The chat proposal is in force for its author, in the stream of the
    // feature it was made on. So is the one that was approved for that card.
    assert_eq!(text(&db, &entry("d2")).await, format!("{MEMBER} active - 51 f1"));
    assert_eq!(text(&db, &entry("d6")).await, format!("{OWNER} active - 51 f1"));
    // A line holds for its stream and is on no card. A longer record is on
    // the card its author chose. No feature scopes a decision any more.
    assert_eq!(
        text(&db, "SELECT string_agg(right(decision_id::text,2),',' ORDER BY decision_id) FROM feature_decisions").await,
        "d3"
    );
    assert_eq!(
        text(&db, "SELECT count(*)::text FROM decisions WHERE memory_feature IS NOT NULL").await,
        "0"
    );
    // Both chat proposals are queued like new filings, the oldest first, and
    // retire nothing by themselves. The one without a stream is asked for it.
    assert_eq!(
        text(&db, "SELECT string_agg(concat_ws(' ',right(entry_id::text,2),why,owner,coalesce(right(run_id::text,2),'-'),unplaced),
                       ',' ORDER BY queued_at) FROM entry_jobs WHERE finished_at IS NULL").await,
        format!("d5 upgrade {OWNER} - t,d2 upgrade {MEMBER} a1 f")
    );
    assert_eq!(text(&db, &entry("d5")).await, format!("{OWNER} active - - -"));
    assert_eq!(
        text(&db, "SELECT count(*)::text FROM decisions WHERE supersedes IS NOT NULL AND status='active'").await,
        "0"
    );
    // A member's own waiting proposal is theirs and in force. Nothing judges it.
    assert_eq!(text(&db, &entry("d3")).await, format!("{MEMBER} active - - -"));
    // One that was to replace a decision already out of force stays out.
    assert_eq!(text(&db, &entry("d7")).await, format!("{MEMBER} obsolete - - -"));
    // The v1 proposal is still one.
    assert_eq!(text(&db, &entry("d4")).await, format!("{OWNER} proposed - - -"));
    // Both preferences are global and in force, and none is queued.
    assert_eq!(
        text(&db, "SELECT string_agg(owner||' '||current||' '||(project_id IS NULL),',' ORDER BY owner)
                   FROM entries WHERE kind='preference'").await,
        format!("{MEMBER} true true,{OWNER} true true")
    );
    assert_eq!(
        text(&db, "SELECT count(*)::text FROM entry_jobs WHERE kind='preference'").await,
        "0"
    );
    // The limit is 20, and the approval tables are gone.
    assert_eq!(
        text(&db, "SELECT entry_limit::text FROM decision_settings").await,
        "20"
    );
    assert_eq!(
        text(&db, "SELECT count(*)::text FROM pg_class WHERE relname IN
                   ('decision_submissions','decision_consolidations','waiting_decisions')").await,
        "0"
    );
    // What work is given: each person's own, and nobody else's.
    assert_eq!(
        text(&db, &format!("SELECT string_agg(right(id::text,2),',' ORDER BY id) FROM entries_given('{MEMBER}',
                   '00000000-0000-0000-0000-000000000001') WHERE kind='decision'")).await,
        "d2,d3"
    );
}

fn app(db: PgPool) -> App {
    use clap::Parser;
    App {
        cfg: std::sync::Arc::new(crate::Config::parse_from([
            "subfloord",
            "--state",
            "/nonexistent",
        ])),
        db,
        events: tokio::sync::broadcast::channel(4).0,
        input: Default::default(),
        permissions: tokio::sync::watch::channel(()).0,
        markdown: Default::default(),
        access: std::sync::Arc::new(std::sync::RwLock::new(crate::connections::Access {
            owner: "local".into(),
            host: None,
            port: None,
            operators: false,
        })),
        harness: Default::default(),
    }
}

const P: &str = "00000000-0000-0000-0000-000000000001";
const Q: &str = "00000000-0000-0000-0000-000000000002";
/// Two streams of P and one of Q. F1 is a card of S1, F2 of S2, F3 of none.
const S1: &str = "00000000-0000-0000-0000-000000000051";
const S2: &str = "00000000-0000-0000-0000-000000000052";
const SQ: &str = "00000000-0000-0000-0000-000000000053";
const F1: &str = "00000000-0000-0000-0000-0000000000f1";
const F2: &str = "00000000-0000-0000-0000-0000000000f2";
const F3: &str = "00000000-0000-0000-0000-0000000000f3";

fn id(text: &str) -> Uuid {
    text.parse().unwrap()
}

struct Case {
    app: App,
    turns: std::cell::Cell<u32>,
}

impl Case {
    async fn text(&self, sql: &str) -> String {
        text(&self.app.db, sql).await
    }

    async fn exec(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.app.db).await.unwrap();
    }

    /// A turn the person started in a chat of their own, with what they said.
    async fn turn(&self, login: &str, said: &str) -> Uuid {
        let n = self.turns.get() + 1;
        self.turns.set(n);
        let (run, chat) = (Uuid::from_u128(0xa000 + n as u128), Uuid::from_u128(0xc000 + n as u128));
        self.exec(&format!(
            "INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{chat}','{P}','{login}','DEV','chat');
             INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,feature_id,status) VALUES('{run}','{chat}','ask','{said}','true','true','{F1}','complete');
             INSERT INTO run_requests(project_id,login,request_id,payload_hash,run_id) VALUES('{P}','{login}','{run}','','{run}')"
        ))
        .await;
        run
    }

    /// File one line from a turn of `login`, as a chat on the card F1 does.
    async fn file(&self, login: &str, body: &str, preference: bool, wide: bool) -> store::Entry {
        let run = self.turn(login, "What I said about it").await;
        self.file_in(login, run, body, preference, wide).await.unwrap();
        self.filed(run).await
    }

    /// File a decision from a chat on this card, or on none.
    async fn file_on(&self, card: Option<&str>, body: &str) -> store::Entry {
        let run = self.turn(OWNER, "What I said about it").await;
        let filing = Filing {
            feature: card.map(id),
            ..filing(OWNER, run, body, false, false)
        };
        file(&self.app, &filing).await.unwrap();
        self.filed(run).await
    }

    async fn filed(&self, run: Uuid) -> store::Entry {
        let found: Uuid = sqlx::query_scalar("SELECT item_id FROM run_record_writes WHERE run_id=$1")
            .bind(run)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
        self.entry(found).await
    }

    async fn file_in(&self, login: &str, run: Uuid, body: &str, preference: bool, wide: bool) -> Result<&'static str, String> {
        file(&self.app, &filing(login, run, body, preference, wide)).await
    }

    async fn entry(&self, id: Uuid) -> store::Entry {
        store::entry(&self.app.db, id).await.unwrap().unwrap()
    }

    /// How an entry stands: in force or why not, by whose hand, its mark and stream.
    async fn state(&self, id: Uuid) -> String {
        self.text(&format!(
            "SELECT concat_ws(' ',CASE WHEN current THEN 'current' ELSE coalesce(retired_why,status) END,
                CASE WHEN by_hand THEN 'hand' END,mark,right(stream_id::text,2)) FROM entries WHERE id='{id}'"
        ))
        .await
    }

    /// What the open pass of an entry has to do.
    async fn waits(&self, entry: Uuid) -> String {
        self.text(&format!(
            "SELECT coalesce(string_agg(concat_ws(' ',why,CASE WHEN text_changed THEN 'text' END,
                CASE WHEN unplaced THEN 'unplaced' END),','),'') FROM entry_jobs
             WHERE entry_id='{entry}' AND finished_at IS NULL"
        ))
        .await
    }

    /// The cards a decision is on.
    async fn cards(&self, decision: Uuid) -> String {
        self.text(&format!(
            "SELECT coalesce(string_agg(right(feature_id::text,2),',' ORDER BY feature_id),'')
             FROM feature_decisions WHERE decision_id='{decision}'"
        ))
        .await
    }

    async fn log(&self, entry: Uuid) -> String {
        self.text(&format!(
            "SELECT coalesce(string_agg(concat_ws(':',event,action,reason),',' ORDER BY id),'') FROM entry_log WHERE entry_id='{entry}'"
        ))
        .await
    }
}

/// A filing from a chat on the card F1.
fn filing<'a>(login: &'a str, run: Uuid, body: &'a str, preference: bool, wide: bool) -> Filing<'a> {
    Filing {
        project: id(P),
        login,
        run,
        role: "DEV",
        feature: Some(id(F1)),
        body,
        preference,
        wide,
    }
}

fn status<T: std::fmt::Debug>(result: Api<T>) -> u16 {
    result.unwrap_err().0.as_u16()
}

#[tokio::test]
async fn the_store_holds_the_shape_and_every_action_has_its_undo() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("decision store tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    let c = Case {
        app: app(db.clone()),
        turns: Default::default(),
    };
    c.exec(&format!(
        "ALTER TABLE projects DROP CONSTRAINT active_assignment;
         INSERT INTO operators(login) VALUES('{OWNER}'),('{MEMBER}');
         INSERT INTO projects(id,path,name,mode,dev,verify) VALUES('{P}','/nowhere/p','p','small','true','true'),
            ('{Q}','/nowhere/q','q','small','true','true');
         INSERT INTO members(project_id,login,role) VALUES('{P}','{OWNER}','admin'),('{P}','{MEMBER}','user'),('{Q}','{OWNER}','admin');
         INSERT INTO streams(id,project_id,name) VALUES('{S1}','{P}','Own'),('{S2}','{P}','Other'),('{SQ}','{Q}','Far');
         INSERT INTO features(id,project_id,title,status,stream_id) VALUES('{F1}','{P}','Home','next','{S1}'),
            ('{F2}','{P}','Other','next','{S2}'),('{F3}','{P}','Loose','next',NULL)"
    ))
    .await;
    let pass = store::Pass::default();

    // The database holds the shape.
    for refused in [
        format!("INSERT INTO decisions(project_id,author,body,status) VALUES(NULL,'{OWNER}','A global decision','active')"),
        format!("INSERT INTO decisions(project_id,author,body,status,memory) VALUES('{P}','{OWNER}','two\nlines','active',true)"),
        format!("INSERT INTO decisions(project_id,author,body,status,memory) VALUES('{P}','{OWNER}',repeat('é',281),'active',true)"),
        format!("INSERT INTO decisions(project_id,author,body,status,later,read_as) VALUES('{P}','{OWNER}','Two marks','active',true,'one_case')"),
        format!("INSERT INTO preferences(login,body) VALUES('{OWNER}',repeat('é',281))"),
        format!("INSERT INTO preferences(login,body) VALUES('{OWNER}','two\nlines')"),
        format!("INSERT INTO preferences(login,body,mark) VALUES('{OWNER}','A mark of its own','sometimes')"),
        "UPDATE decision_settings SET entry_limit=4".to_owned(),
        "UPDATE decision_settings SET entry_limit=51".to_owned(),
    ] {
        assert!(sqlx::raw_sql(&refused).execute(&db).await.is_err(), "{refused}");
    }
    // The one limit: 20 at the start, and every list reads the same number.
    assert_eq!(store::limit(&db).await.unwrap(), 20);
    c.exec("UPDATE decision_settings SET entry_limit=10").await;
    assert_eq!(store::limit(&db).await.unwrap(), 10);

    // Filing: in force at once, with the person's messages of the turn as
    // evidence, also when the line shares no word with them.
    let run = c.turn(OWNER, "Totals in euros please").await;
    let answer = c.file_in(OWNER, run, "Show every amount in the common currency.", false, false).await.unwrap();
    assert!(answer.contains("in force"), "{answer}");
    assert_eq!(
        c.text(&format!(
            "SELECT concat_ws(' ',e.owner,e.kind,e.current,right(e.stream_id::text,2),right(e.made_on::text,2),e.by_hand,
                e.sources->0->>'message',j.why,j.unplaced,j.run_id,w.title,w.action)
             FROM entries e JOIN entry_jobs j ON j.entry_id=e.id
             JOIN run_record_writes w ON w.item_id=e.id WHERE w.run_id='{run}'"
        ))
        .await,
        format!("{OWNER} decision t 51 f1 f prompt:{run} filed f {run} Decision recorded noted")
    );
    // Whole project, a project preference and a global one, each in its
    // place. The card stays on a decision as where it was made, no more.
    let whole = c.file(OWNER, "Ship weekly.", false, true).await;
    let here = c.file(OWNER, "Short replies here.", true, false).await;
    let everywhere = c.file(OWNER, "Tables first.", true, true).await;
    assert_eq!((whole.stream_id, whole.made_on, whole.project_id), (None, Some(id(F1)), Some(id(P))));
    assert_eq!((here.project_id, here.stream_id, here.made_on), (Some(id(P)), None, None));
    assert_eq!(everywhere.project_id, None);
    assert_eq!((c.waits(whole.id).await, c.waits(here.id).await), ("filed text".into(), "filed text".into()));
    // A chat without a card, or on a card of no stream: filed and in force
    // without a stream, and the pass is asked for it.
    let loose = c.file_on(None, "Dates are ISO everywhere.").await;
    let cardless = c.file_on(Some(F3), "Names are lower case.").await;
    assert_eq!((loose.current, loose.stream_id, loose.made_on), (true, None, None));
    assert_eq!((cardless.stream_id, cardless.made_on), (None, Some(id(F3))));
    assert_eq!((c.waits(loose.id).await, c.waits(cardless.id).await), ("filed text unplaced".into(), "filed text unplaced".into()));
    // Where the person said nothing, nothing is saved.
    let silent = Uuid::from_u128(0xdead);
    c.exec(&format!(
        "INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{silent}','{P}','{OWNER}','DEV','woken');
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status)
            VALUES('{silent}','{silent}','ask','A role wrote this','true','true','complete')"
    ))
    .await;
    let before = c.text("SELECT count(*)::text FROM entries").await;
    assert_eq!(c.file_in(OWNER, silent, "Nobody said this.", false, false).await.unwrap_err(), UNSAID);
    assert_eq!(c.file_in(OWNER, run, "two\nlines", false, false).await.unwrap_err(), "Give one line of at most 280 characters.");
    assert_eq!(c.text("SELECT count(*)::text FROM entries").await, before);
    // A step of reviewed work: the launch request is not the person's words,
    // a live update is.
    let work = c.turn(OWNER, "Launch request a role filled in").await;
    c.exec(&format!("UPDATE runs SET kind='build',delivery='{{}}' WHERE id='{work}'")).await;
    assert_eq!(c.file_in(OWNER, work, "From the launch request.", false, false).await.unwrap_err(), UNSAID);
    c.exec(&format!(
        "INSERT INTO run_inputs(id,run_id,body) VALUES('00000000-0000-0000-0000-00000000beef','{work}','Keep the old export too')"
    ))
    .await;
    c.file_in(OWNER, work, "The old export stays.", false, false).await.unwrap();
    assert_eq!(
        c.text(&format!("SELECT e.sources::text FROM entries e JOIN run_record_writes w ON w.item_id=e.id WHERE w.run_id='{work}'")).await,
        format!("[{{\"run\": \"{work}\", \"message\": \"input:00000000-0000-0000-0000-00000000beef\"}}]")
    );
    let said = evidence(&db, OWNER, &c.entry(whole.id).await.sources).await.unwrap();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].1, "What I said about it");
    assert!(evidence(&db, MEMBER, &whole.sources).await.unwrap().is_empty());

    // The read rule: a member reads a teammate's decision, never a
    // preference and never the evidence. Work is given its own person's only.
    let reads = |kind: &'static str, evidence: bool| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, bool>("SELECT entry_read_by($1,$2,$3,$4,$5)")
                .bind(MEMBER).bind(OWNER).bind(kind).bind(id(P)).bind(evidence)
                .fetch_one(&db).await.unwrap()
        }
    };
    assert!(reads("decision", false).await);
    assert!(!reads("decision", true).await && !reads("preference", false).await);
    assert_eq!(c.text(&format!("SELECT count(*)::text FROM entries_given('{MEMBER}','{P}')")).await, "0");
    assert_eq!(
        c.text(&format!("SELECT string_agg(kind,',' ORDER BY kind) FROM entries_given('{OWNER}','{Q}')")).await,
        "preference"
    );
    assert_eq!(status(store::one(&c.app, MEMBER, here.id).await), 404);
    let seen = store::one(&c.app, MEMBER, whole.id).await.unwrap();
    assert!(seen["entry"]["mine"] == false && seen.get("evidence").is_none(), "{seen}");
    assert_eq!(status(store::edit(&c.app, MEMBER, whole.id, store::Edit { revision: 1, lift_mark: true, ..Default::default() }).await), 403);
    assert_eq!(status(store::retire_own(&c.app, MEMBER, whole.id, 1).await), 403);
    assert_eq!(status(store::retire_own(&c.app, MEMBER, here.id, 1).await), 404);

    // Reworded, its refusal when the entry changed, and its Undo.
    let first = c.file(OWNER, "Prices in euros.", false, false).await;
    let stale = store::Seen { revision: first.revision + 1, ..first.seen() };
    assert!(store::reworded(&c.app, &pass, stale, "Prices in euros, no decimals.").await.unwrap().is_none());
    assert_eq!((c.state(first.id).await, c.log(first.id).await), ("current 51".into(), "refused:reworded:changed".into()));
    let done = store::reworded(&c.app, &pass, first.seen(), "Prices in euros, no decimals.").await.unwrap().unwrap();
    assert_eq!((c.state(first.id).await, c.state(done.entry).await), ("reworded 51".into(), "current 51".into()));
    assert_eq!(c.text(&format!("SELECT entry_now('{}')::text", first.id)).await, done.entry.to_string());
    assert_ne!(
        c.text(&format!("SELECT number::text FROM decision_numbers WHERE decision_id='{}'", done.entry)).await,
        c.text(&format!("SELECT number::text FROM decision_numbers WHERE decision_id='{}'", first.id)).await
    );
    let shown = store::receipts(&db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(shown[0]["action"], "reworded");
    assert_eq!(shown[0]["entry"]["body"], "Prices in euros, no decimals.");
    assert_eq!(shown[0]["others"][0]["body"], "Prices in euros.");
    assert!(store::receipts(&db, MEMBER, Some(id(P))).await.unwrap().is_empty());
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!((c.state(first.id).await, c.state(done.entry).await), ("current hand 51".into(), "undone 51".into()));
    assert_eq!(status(store::undo(&c.app, OWNER, done.receipt.unwrap()).await), 409);
    assert_eq!(status(store::undo(&c.app, MEMBER, done.receipt.unwrap()).await), 404);
    assert_eq!(c.log(done.entry).await, "action:reworded,undone:reworded");

    // Combined: one line for the new entry and its inputs, with the evidence
    // of all of them. Undo brings each back.
    let (a, b) = (c.file(OWNER, "Prices in euros.", false, false).await, c.file(OWNER, "Prices without decimals.", false, false).await);
    let new = c.file(OWNER, "Two decimals after all.", false, false).await;
    let done = store::combined(&c.app, &pass, new.seen(), &[a.seen(), b.seen()], "Prices in euros with two decimals.").await.unwrap().unwrap();
    for old in [&a, &b, &new] {
        assert_eq!(c.state(old.id).await, "combined 51");
    }
    assert_eq!(c.entry(done.entry).await.sources.len(), 3);
    assert_eq!(store::one(&c.app, OWNER, a.id).await.unwrap()["now"]["body"], "Prices in euros with two decimals.");
    assert_eq!(store::one(&c.app, OWNER, done.entry).await.unwrap()["from"].as_array().unwrap().len(), 3);
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    for old in [&a, &b, &new] {
        assert_eq!(c.state(old.id).await, "current hand 51");
    }
    assert_eq!(c.state(done.entry).await, "undone 51");

    // Replaced whole, with the person winning a race: an edit between the
    // engine's read and its save drops the engine's result.
    let (old, new) = (c.file(OWNER, "Store reports in Postgres.", false, true).await, c.file(OWNER, "Store reports in SQLite.", false, true).await);
    let edited = store::edit(&c.app, OWNER, old.id, store::Edit { revision: old.revision, body: Some("Store reports in Postgres 18.".into()), ..Default::default() }).await.unwrap();
    assert!(store::replaced(&c.app, &pass, old.seen(), new.seen()).await.unwrap().is_none());
    assert_eq!((c.state(old.id).await, c.state(edited).await, c.state(new.id).await), ("edited".into(), "current hand".into(), "current".into()));
    let edited = c.entry(edited).await;
    let done = store::replaced(&c.app, &pass, edited.seen(), new.seen()).await.unwrap().unwrap();
    assert_eq!(c.state(edited.id).await, "replaced hand");
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!((c.state(edited.id).await, c.state(new.id).await), ("current hand".into(), "current".into()));
    // A global preference that covers a project one retires it as now global.
    let done = store::replaced(&c.app, &pass, here.seen(), everywhere.seen()).await.unwrap().unwrap();
    assert_eq!(c.state(here.id).await, "now_global");
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(here.id).await, "current hand");

    // A repeat: the new entry leaves, the old one keeps its text and number.
    let again = c.file(OWNER, "Reports live in SQLite.", false, true).await;
    let done = store::repeat(&c.app, &pass, again.seen(), new.seen()).await.unwrap().unwrap();
    assert_eq!((done.entry, c.state(again.id).await), (new.id, "repeat".into()));
    assert_eq!(c.entry(new.id).await.revision, new.revision);
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(again.id).await, "current hand");

    // Widened to the whole project, and back in its stream.
    let narrow = c.file(OWNER, "Everything ships behind a switch.", false, false).await;
    let done = store::widened(&c.app, &pass, narrow.seen()).await.unwrap().unwrap();
    assert_eq!(c.state(narrow.id).await, "current");
    assert!(store::widened(&c.app, &pass, narrow.seen()).await.unwrap().is_none());
    assert_eq!(store::receipts(&db, OWNER, Some(id(P))).await.unwrap()[0]["streams"][0]["name"], "Own");
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(narrow.id).await, "current hand 51");
    assert_eq!(c.entry(narrow.id).await.made_on, Some(id(F1)));

    // Placed: a decision filed without a stream gets one, of its project
    // only. Undo takes it back to none.
    assert_eq!(status(store::placed(&c.app, &pass, c.entry(narrow.id).await.seen(), id(S2)).await), 400);
    assert_eq!(status(store::placed(&c.app, &pass, loose.seen(), id(SQ)).await), 400);
    assert_eq!(status(store::placed(&c.app, &pass, c.entry(here.id).await.seen(), id(S2)).await), 400);
    let stale = store::Seen { revision: loose.revision + 1, ..loose.seen() };
    assert!(store::placed(&c.app, &pass, stale, id(S2)).await.unwrap().is_none());
    let done = store::placed(&c.app, &pass, loose.seen(), id(S2)).await.unwrap().unwrap();
    assert_eq!((c.state(loose.id).await, c.log(loose.id).await), ("current 52".into(), "refused:placed:changed,action:placed".into()));
    let shown = store::receipts(&db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!((&shown[0]["action"], &shown[0]["streams"][0]["id"]), (&json!("placed"), &json!(S2)));
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(loose.id).await, "current hand");
    // The person places one themselves: nothing is left to ask. An edit of
    // the text alone leaves the question open.
    let asked = store::edit(&c.app, OWNER, cardless.id, store::Edit { revision: cardless.revision, body: Some("Names are lower case, always.".into()), ..Default::default() }).await.unwrap();
    assert_eq!(c.waits(asked).await, "edited text unplaced");
    let asked = c.entry(asked).await;
    let chosen = store::Edit { revision: asked.revision, place: Some("stream".into()), stream: Some(id(S2)), ..Default::default() };
    store::edit(&c.app, OWNER, asked.id, chosen).await.unwrap();
    assert_eq!((c.state(asked.id).await, c.waits(asked.id).await), ("current hand 52".into(), "edited text".into()));
    let far = store::Edit { revision: asked.revision + 1, place: Some("stream".into()), stream: Some(id(SQ)), ..Default::default() };
    assert_eq!(status(store::edit(&c.app, OWNER, asked.id, far).await), 400);

    // Related: Jev's marks with their scores. A mark the person removed, by
    // Undo as well, does not come back.
    let marks = |d: Uuid| {
        let c = &c;
        async move {
            c.text(&format!(
                "SELECT coalesce(string_agg(concat_ws(' ',right(stream_id::text,2),set_by,removed_by,score),',' ORDER BY stream_id),'')
                 FROM decision_related WHERE decision_id='{d}'"
            ))
            .await
        }
    };
    let home = c.file(OWNER, "Exports are CSV first.", false, false).await;
    let done = store::related(&c.app, &pass, home.seen(), &[(id(S2), 0.7), (id(S1), 0.9), (id(SQ), 0.9)]).await.unwrap().unwrap();
    assert_eq!(marks(home.id).await, "52 engine 0.7");
    let home = c.entry(home.id).await;
    assert_eq!(store::decisions(&c.app, OWNER, Some(id(P))).await.unwrap().iter().find(|d| d["id"] == home.id.to_string()).unwrap()["related"][0]["by"], "engine");
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    let home = c.entry(home.id).await;
    let again = store::related(&c.app, &pass, home.seen(), &[(id(S2), 0.8)]).await.unwrap().unwrap();
    assert!(again.receipt.is_none());
    assert_eq!(marks(home.id).await, "52 engine person 0.7");
    // Reworded, the person's choice goes with the new line.
    let home = c.entry(home.id).await;
    let reworded = store::reworded(&c.app, &pass, home.seen(), "Exports are CSV first, then JSON.").await.unwrap().unwrap();
    assert_eq!(marks(reworded.entry).await, "52 engine person 0.7");

    // Left a list at the limit: retired, and back by hand, so it is not the
    // next to leave. For a related list only the mark goes.
    let weak = c.file(OWNER, "A passing remark.", false, true).await;
    let done = store::left(&c.app, &pass, weak.seen(), None).await.unwrap().unwrap();
    assert_eq!(c.state(weak.id).await, "limit");
    assert_eq!(store::receipts(&db, OWNER, Some(id(P))).await.unwrap()[0]["limit"], 10);
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(weak.id).await, "current hand");
    let far = c.file(OWNER, "Logs stay for a year.", false, false).await;
    store::related(&c.app, &pass, far.seen(), &[(id(S2), 0.61)]).await.unwrap().unwrap();
    let far = c.entry(far.id).await;
    // Work on a card is read the decisions of its stream, those related to
    // it and those of the whole project, of its own person only.
    let reads = |card: &'static str, login: &'static str| {
        let c = &c;
        async move {
            let run = c.turn(login, "Work on a card").await;
            c.exec(&format!("UPDATE runs SET feature_id='{card}' WHERE id='{run}'")).await;
            let given = review_decisions(&c.app.db, id(P), run, login).await.unwrap();
            given.iter().map(|d| d["body"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        }
    };
    // The lists of a stream, in one place: its own, related, whole project.
    let lists = |stream: &'static str| {
        let c = &c;
        async move {
            c.text(&format!(
                "SELECT string_agg(l.list,',' ORDER BY l.list) FROM decisions_for('{OWNER}','{P}',{stream}) l
                 WHERE l.id IN ('{}','{}','{}')",
                far.id, whole.id, narrow.id
            ))
            .await
        }
    };
    assert_eq!(lists("'00000000-0000-0000-0000-000000000051'").await, "project,stream,stream");
    assert_eq!(lists("'00000000-0000-0000-0000-000000000052'").await, "project,related");
    assert_eq!(lists("NULL").await, "project");
    assert_eq!(c.text(&format!("SELECT count(*)::text FROM decisions_for('{MEMBER}','{P}','{S1}')")).await, "0");
    // A stream that was split passes its decisions and its related marks on
    // to each substream, as that substream's own and related ones. They take
    // no place under a substream's limit; a decision of the substream does.
    let (half, part, card) = (Uuid::from_u128(0x5a), Uuid::from_u128(0x5b), Uuid::from_u128(0xf5a));
    c.exec(&format!(
        "INSERT INTO streams(id,project_id,parent_id,name) VALUES('{half}','{P}','{S1}','Half of own'),('{part}','{P}','{S2}','Part of other');
         INSERT INTO streams(id,project_id,parent_id,name) VALUES('00000000-0000-0000-0000-00000000005c','{P}','{half}','A quarter');
         INSERT INTO features(id,project_id,title,status,stream_id) VALUES('{card}','{P}','Half','next','{half}')"
    ))
    .await;
    let inner = c.file_on(None, "Only for the half.").await;
    c.exec(&format!("UPDATE decisions SET stream_id='{half}' WHERE id='{}'", inner.id)).await;
    let split = |stream: Uuid| {
        let c = &c;
        async move {
            c.text(&format!(
                "SELECT string_agg(l.list||' '||l.counts,',' ORDER BY l.list,l.counts) FROM decisions_for('{OWNER}','{P}','{stream}') l
                 WHERE l.id IN ('{}','{}','{}','{}')",
                far.id, whole.id, narrow.id, inner.id
            ))
            .await
        }
    };
    assert_eq!(split(half).await, "project true,stream false,stream false,stream true");
    assert_eq!(split(id("00000000-0000-0000-0000-00000000005c")).await, "project true,stream false,stream false,stream false");
    assert_eq!(split(part).await, "project true,related false");
    assert_eq!(split(id(S1)).await, "project true,stream true,stream true");
    assert_eq!(split(id(S2)).await, "project true,related true");
    // A decision stays in its stream when the card it was made on moves.
    c.exec(&format!("UPDATE features SET stream_id='{S2}' WHERE id='{F1}'")).await;
    assert_eq!((c.state(narrow.id).await, c.entry(narrow.id).await.made_on), ("current hand 51".into(), Some(id(F1))));
    c.exec(&format!("UPDATE features SET stream_id='{S1}' WHERE id='{F1}'")).await;
    let (own, other) = (reads(F1, OWNER).await, reads(F2, OWNER).await);
    assert!(own.contains(&far.body) && other.contains(&far.body) && own.contains(&whole.body) && other.contains(&whole.body));
    assert!(own.contains(&narrow.body) && !other.contains(&narrow.body), "{other:?}");
    assert!(reads(F1, MEMBER).await.is_empty());
    let done = store::left(&c.app, &pass, far.seen(), Some(id(S2))).await.unwrap().unwrap();
    assert_eq!((marks(far.id).await, c.state(far.id).await), ("52 engine engine 0.61".into(), "current 51".into()));
    assert!(!reads(F2, OWNER).await.contains(&far.body));
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(marks(far.id).await, "52 person 0.61");

    // A mark: it stays on its list, replaces nothing, and "It stands" lifts it.
    let once = c.file(OWNER, "Merge when green.", false, true).await;
    let done = store::marked(&c.app, &pass, once.seen(), "one_case").await.unwrap().unwrap();
    assert_eq!(c.state(once.id).await, "current one_case");
    let marked = c.entry(once.id).await;
    assert_eq!(status(store::replaced(&c.app, &pass, new.seen(), marked.seen()).await), 400);
    store::undo(&c.app, OWNER, done.receipt.unwrap()).await.unwrap();
    assert_eq!(c.state(once.id).await, "current hand");
    let later = c.entry(once.id).await;
    store::marked(&c.app, &pass, later.seen(), "later").await.unwrap().unwrap();
    assert_eq!(c.text(&format!("SELECT later::text FROM decisions WHERE id='{}'", once.id)).await, "true");

    // The person's own changes: kind and place in place, each in force at
    // once, and one pass queued however often they edit.
    let moving = c.file(OWNER, "Answer in tables.", false, false).await;
    let change = |id: Uuid, revision: i32, kind: &'static str, place: &'static str| {
        let app = &c.app;
        async move {
            let edit = store::Edit {
                revision,
                kind: Some(kind.into()),
                place: Some(place.into()),
                project: Some(self::id(P)),
                stream: Some(self::id(S1)),
                ..Default::default()
            };
            let now = store::edit(app, OWNER, id, edit).await?;
            Ok::<_, crate::ApiError>(store::entry(&app.db, now).await.unwrap().unwrap())
        }
    };
    assert_eq!(status(change(moving.id, moving.revision, "decision", "global").await), 400);
    let pref = change(moving.id, moving.revision, "preference", "project").await.unwrap();
    assert_eq!((pref.kind.as_str(), pref.project_id, pref.current, pref.by_hand), ("preference", Some(id(P)), true, true));
    assert_eq!(c.state(moving.id).await, "edited 51");
    let global = change(pref.id, pref.revision, "preference", "global").await.unwrap();
    assert_eq!((global.id, global.project_id), (pref.id, None));
    assert_eq!(status(change(pref.id, pref.revision, "preference", "project").await), 409);
    let back = change(global.id, global.revision, "decision", "stream").await.unwrap();
    assert_eq!((back.kind.as_str(), back.stream_id, back.current), ("decision", Some(id(S1)), true));
    let wide = change(back.id, back.revision, "decision", "project").await.unwrap();
    assert_eq!((wide.id, wide.stream_id), (back.id, None));
    assert_eq!(status(change(wide.id, wide.revision, "preference", "stream").await), 400);
    assert_eq!(
        c.text(&format!("SELECT count(*)::text||' '||string_agg(why,',') FROM entry_jobs WHERE entry_id='{}' AND finished_at IS NULL", wide.id)).await,
        "1 edited"
    );
    assert_eq!(c.text(&format!("SELECT string_agg(ended,',') FROM entry_jobs WHERE entry_id='{}'", moving.id)).await, "edited");
    assert_eq!(c.log(moving.id).await, "moved");
    // Related streams by hand, and Retire.
    assert_eq!(status(store::edit(&c.app, OWNER, wide.id, store::Edit { revision: wide.revision, relate: vec![id(S2)], ..Default::default() }).await), 400);
    let home = change(wide.id, wide.revision, "decision", "stream").await.unwrap();
    let related = store::Edit { revision: home.revision, relate: vec![id(S2)], ..Default::default() };
    store::edit(&c.app, OWNER, home.id, related).await.unwrap();
    assert_eq!(marks(home.id).await, "52 person");
    let home = c.entry(home.id).await;
    for not_related in [S1, SQ] {
        assert_eq!(status(store::edit(&c.app, OWNER, home.id, store::Edit { revision: home.revision, relate: vec![id(not_related)], ..Default::default() }).await), 400);
    }
    store::retire_own(&c.app, OWNER, home.id, home.revision).await.unwrap();
    assert_eq!(c.state(home.id).await, "retired hand 51");
    assert_eq!(c.text(&format!("SELECT count(*)::text FROM entry_jobs WHERE entry_id='{}' AND finished_at IS NULL", home.id)).await, "0");
    let listed = store::retired(&c.app, OWNER, id(P)).await.unwrap();
    assert!(listed["decisions"].as_array().unwrap().iter().any(|d| d["id"] == home.id.to_string() && d["retired_why"] == "retired"));

    // A record written directly is that member's own and in force, of any
    // length. Only its owner replaces it. A long one is not counted as
    // written by hand: it has not had its pass, and that is a state of the
    // record, not a job. It waits as long as an edit does.
    let mut tx = db.begin().await.unwrap();
    let long = store::write(&mut tx, id(P), MEMBER, &"A long record. ".repeat(40), None).await.unwrap();
    assert_eq!(status(store::write(&mut tx, id(P), OWNER, "Not mine to replace.", Some(long)).await), 403);
    let short = store::write(&mut tx, id(P), MEMBER, "A short one, written directly.", None).await.unwrap();
    tx.commit().await.unwrap();
    let long = c.entry(long).await;
    assert_eq!((long.owner.as_str(), long.current, long.line, long.by_hand), (MEMBER, true, false, false));
    // How a long record stands: its state, the reason it rests for, and
    // whether the engine may take it now.
    let pass_of = |record: Uuid| {
        let c = &c;
        async move {
            c.text(&format!(
                "SELECT concat_ws(' ',coalesce(distil,'-'),distil_why,CASE WHEN distil_from<=clock_timestamp() THEN 'now'
                    WHEN distil_from>clock_timestamp()+interval '4 minutes' THEN 'in five minutes' END)
                 FROM decisions WHERE id='{record}'"
            ))
            .await
        }
    };
    assert_eq!((pass_of(long.id).await, pass_of(short).await), ("waits in five minutes".into(), "-".into()));
    assert_eq!((c.waits(long.id).await, c.entry(short).await.distil), ("".into(), None));
    // On a card and in a stream, as a planner puts it. Its owner's edit
    // keeps both under the new number, and starts the wait again.
    c.exec(&format!(
        "INSERT INTO feature_decisions(feature_id,decision_id) VALUES('{F2}','{}'); UPDATE decisions SET stream_id='{S2}' WHERE id='{}'",
        long.id, long.id
    ))
    .await;
    let longer = store::edit(&c.app, MEMBER, long.id, store::Edit { revision: long.revision, body: Some("A longer record.\nIn two lines.".into()), ..Default::default() }).await.unwrap();
    assert_eq!((c.cards(long.id).await, c.cards(longer).await, c.state(longer).await), ("".into(), "f2".into(), "current hand 52".into()));
    let longer = c.entry(longer).await;
    assert!(!longer.line && longer.long());
    assert_eq!((pass_of(longer.id).await, c.waits(longer.id).await), ("waits in five minutes".into(), "".into()));
    // It is an entry like any other, but no single line holds it: it is not
    // reworded, is no input of a combined line, and while it waits it takes
    // no place under the limit and does not leave.
    let line = c.file(MEMBER, "Something else of theirs.", false, false).await;
    assert_eq!(status(store::reworded(&c.app, &pass, longer.seen(), "The long record, as one line.").await), 400);
    assert_eq!(status(store::combined(&c.app, &pass, line.seen(), &[longer.seen()], "Both in one line.").await), 400);
    assert_eq!(status(store::left(&c.app, &pass, longer.seen(), None).await), 400);
    assert_eq!(
        c.text(&format!("SELECT list||' '||counts FROM decisions_for('{MEMBER}','{P}','{S2}') WHERE id='{}'", longer.id)).await,
        "stream false"
    );
    // A pass that fails leaves it as it is, in force, and it rests with the
    // reason. Nothing distils it then. Try again is its owner's, and starts
    // exactly one more pass, at once.
    let lines = |texts: &'static [&'static str], project: bool| -> Vec<store::Line<'static>> {
        texts.iter().map(|body| store::Line { body, impact: Some(0.7), project }).collect()
    };
    let three = lines(&["First matter.", "Second matter.", "Third matter."], false);
    store::left_as_is(&c.app, &pass, longer.seen(), "separate").await.unwrap().unwrap();
    let rests = c.entry(longer.id).await;
    assert_eq!((pass_of(longer.id).await, rests.revision, rests.body.as_str(), rests.current), ("rests separate".into(), longer.revision, "A longer record.\nIn two lines.", true));
    assert_eq!(c.log(longer.id).await, "refused:distilled:separate");
    let shown = store::one(&c.app, MEMBER, longer.id).await.unwrap();
    assert_eq!((&shown["entry"]["distil"], &shown["entry"]["distil_why"]), (&json!("rests"), &json!("separate")));
    assert_eq!(status(store::distilled(&c.app, &pass, longer.seen(), &three).await), 400);
    assert_eq!(status(store::again(&c.app, OWNER, longer.id, longer.revision).await), 403);
    store::again(&c.app, MEMBER, longer.id, longer.revision).await.unwrap();
    assert_eq!(pass_of(longer.id).await, "waits now");
    assert_eq!(status(store::again(&c.app, MEMBER, longer.id, longer.revision).await), 409);
    assert_eq!(c.log(longer.id).await, "refused:distilled:separate,again:distilled");
    // The person wins a race: an edit while the pass runs drops its result,
    // stands, and starts one more pass after the wait.
    store::edit(&c.app, MEMBER, longer.id, store::Edit { revision: longer.revision, relate: vec![id(S1)], ..Default::default() }).await.unwrap();
    assert!(store::distilled(&c.app, &pass, longer.seen(), &three).await.unwrap().is_none());
    assert_eq!((c.state(longer.id).await, pass_of(longer.id).await), ("current hand 52".into(), "waits in five minutes".into()));
    assert!(c.log(longer.id).await.ends_with("related_added,refused:distilled:changed"));
    // Distilled: its lines take its place, each in force in the record's
    // stream, its owner's, written by the engine, with the record as its
    // evidence and the related stream the person chose. Each has its pass
    // queued. The record is retired, off its card, and reads "distilled into".
    let longer = c.entry(longer.id).await;
    assert_eq!(status(store::distilled(&c.app, &pass, longer.seen(), &[]).await), 400);
    assert_eq!(status(store::distilled(&c.app, &pass, longer.seen(), &lines(&["1", "2", "3", "4", "5", "6", "7", "8", "9"], false)).await), 400);
    assert_eq!(status(store::distilled(&c.app, &pass, longer.seen(), &lines(&["Two\nlines"], false)).await), 400);
    let (done, made) = store::distilled(&c.app, &pass, longer.seen(), &three).await.unwrap().unwrap();
    assert_eq!((made.len(), done.entry), (3, longer.id));
    for line in &made {
        let e = c.entry(*line).await;
        assert_eq!((e.owner.as_str(), e.line, e.by_hand, e.impact, e.distilled_from), (MEMBER, true, false, Some(0.7), Some(longer.id)));
        assert_eq!((c.state(*line).await, c.cards(*line).await, c.waits(*line).await, marks(*line).await), ("current 52".into(), "".into(), "distilled text".into(), "51 person".into()));
    }
    assert_eq!((c.state(longer.id).await, c.cards(longer.id).await), ("distilled hand 52".into(), "".into()));
    let record = store::one(&c.app, OWNER, longer.id).await.unwrap();
    assert_eq!(record["entry"]["distilled_into"].as_array().unwrap().len(), 3);
    let first = store::one(&c.app, OWNER, made[0]).await.unwrap();
    assert_eq!((&first["entry"]["distilled_from"]["id"], &first["entry"]["distilled_from"]["number"]), (&json!(longer.id), &record["entry"]["number"]));
    let receipt = store::receipts(&db, MEMBER, Some(id(P))).await.unwrap().remove(0);
    assert_eq!((&receipt["action"], &receipt["entry"]["id"], receipt["others"].as_array().unwrap().len()), (&json!("distilled"), &json!(longer.id), 3));
    assert_eq!(receipt["others"][0]["stream"]["id"], json!(S2));
    assert!(c.log(longer.id).await.ends_with("action:distilled"));
    assert_eq!(
        c.text(&format!("SELECT string_agg(list||' '||counts,',') FROM decisions_for('{MEMBER}','{P}','{S2}') WHERE id=ANY('{{{},{},{}}}')", made[0], made[1], made[2])).await,
        "stream true,stream true,stream true"
    );
    // Undo: the record is back in force as it was, on its card, and rests,
    // so it is not distilled again. Its lines in force leave for it. One the
    // person had retired meanwhile stays as they left it.
    let gone = c.entry(made[2]).await;
    store::retire_own(&c.app, MEMBER, gone.id, gone.revision).await.unwrap();
    assert_eq!(status(store::undo(&c.app, OWNER, done.receipt.unwrap()).await), 404);
    store::undo(&c.app, MEMBER, done.receipt.unwrap()).await.unwrap();
    assert_eq!((c.state(longer.id).await, c.cards(longer.id).await, pass_of(longer.id).await), ("current hand 52".into(), "f2".into(), "rests undone".into()));
    assert_eq!((c.state(made[0]).await, c.state(made[1]).await, c.state(made[2]).await), ("undone 52".into(), "undone 52".into(), "retired 52".into()));
    assert_eq!(c.text(&format!("SELECT (replaced_by='{}')::text FROM decisions WHERE id='{}'", longer.id, made[0])).await, "true");
    assert_eq!((c.waits(made[0]).await, c.text(&format!("SELECT ended FROM entry_jobs WHERE entry_id='{}'", made[0])).await), ("".into(), "undone".into()));
    assert_eq!(c.entry(longer.id).await.body, "A longer record.\nIn two lines.");
    assert_eq!(status(store::distilled(&c.app, &pass, c.entry(longer.id).await.seen(), &three).await), 400);
    assert_eq!(status(store::undo(&c.app, MEMBER, done.receipt.unwrap()).await), 409);
    // A record for later, on cards of two streams and one of none, with no
    // stream of its own: its lines are in the first card's stream, made on
    // that card, related to the other's stream by the person's hand, and
    // for later.
    let mut tx = db.begin().await.unwrap();
    let linked = store::write(&mut tx, id(P), OWNER, "On two cards.\nFor later.", None).await.unwrap();
    let loose = store::write(&mut tx, id(P), OWNER, "On no card.\nOf no stream.", None).await.unwrap();
    tx.commit().await.unwrap();
    c.exec(&format!(
        "INSERT INTO feature_decisions(feature_id,decision_id) VALUES('{F2}','{linked}'),('{F1}','{linked}'),('{F3}','{linked}');
         UPDATE decisions SET later=true,distil_from=clock_timestamp() WHERE id IN ('{linked}','{loose}')"
    ))
    .await;
    let (_, made) = store::distilled(&c.app, &pass, c.entry(linked).await.seen(), &lines(&["One of two.", "Two of two."], true)).await.unwrap().unwrap();
    for line in &made {
        assert_eq!((c.state(*line).await, marks(*line).await, c.entry(*line).await.made_on, c.waits(*line).await), ("current later 51".into(), "52 person".into(), Some(id(F1)), "distilled text".into()));
    }
    // One with neither: a line read as for the whole project stays there,
    // and the pass of each other one asks for its stream.
    let both = [store::Line { body: "For everything.", impact: None, project: true }, store::Line { body: "For one area.", impact: None, project: false }];
    let (_, made) = store::distilled(&c.app, &pass, c.entry(loose).await.seen(), &both).await.unwrap().unwrap();
    assert_eq!((c.state(made[0]).await, c.waits(made[0]).await), ("current later".into(), "distilled text".into()));
    assert_eq!((c.state(made[1]).await, c.waits(made[1]).await), ("current later".into(), "distilled text unplaced".into()));
    let how = store::own_log(&db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(how["long_waiting"]["count"], 0);
    // A long proposal from a v1 import, accepted: the accepter's, in force,
    // and it may have its pass at once.
    let imported = Uuid::from_u128(0xd1);
    c.exec(&format!(
        "INSERT INTO decisions(id,project_id,author,body,status) VALUES('{imported}','{P}','{MEMBER}',E'# From v1\\nWith its reasons.','proposed');
         INSERT INTO legacy_imports(id,project_id,token,summary,project_stamp,fingerprint)
            VALUES('00000000-0000-0000-0000-0000000000e1','{P}','t','{{}}','','');
         INSERT INTO legacy_items(import_id,kind,source_id,id,details)
            VALUES('00000000-0000-0000-0000-0000000000e1','decision',1,'{imported}','{{}}')"
    ))
    .await;
    let mut tx = db.begin().await.unwrap();
    store::accept(&mut tx, id(P), imported, OWNER).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!((c.entry(imported).await.owner.as_str(), c.state(imported).await, pass_of(imported).await), (OWNER, "current".into(), "waits now".into()));
    let how = store::own_log(&db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(how["long_waiting"]["count"], 1);
    // No line is ever on a card: saving a card would refuse it.
    assert_eq!(c.text("SELECT count(*)::text FROM feature_decisions f JOIN decisions d ON d.id=f.decision_id WHERE d.memory").await, "0");
    assert_eq!(c.text("SELECT count(*)::text FROM decisions WHERE memory_feature IS NOT NULL").await, "0");

    // Where a receipt shows: under the newest reply of its chat when the
    // pass ran, or held until the reply of the person's next turn.
    let chat = c.turn(OWNER, "The chat it was filed in").await;
    let filed = c.file(OWNER, "One more.", false, true).await;
    let live = store::Pass {
        conversation: sqlx::query_scalar("SELECT conversation_id FROM runs WHERE id=$1").bind(chat).fetch_one(&db).await.unwrap(),
        ..pass
    };
    let shown = store::marked(&c.app, &live, filed.seen(), "later").await.unwrap().unwrap();
    let held = c.file(OWNER, "And another.", false, true).await;
    let waits = store::marked(&c.app, &store::Pass { held: true, ..pass }, held.seen(), "later").await.unwrap().unwrap();
    let placed = |receipt: Option<Uuid>| {
        let db = db.clone();
        async move {
            let all = store::receipts(&db, OWNER, Some(id(P))).await.unwrap();
            all.into_iter().find(|r| r["id"] == receipt.unwrap().to_string()).unwrap()["run_id"].clone()
        }
    };
    assert_eq!(placed(shown.receipt).await, chat.to_string());
    assert!(placed(waits.receipt).await.is_null());
    // Turns the host starts in the person's chats are not their next turn: a
    // unit of a sprint it launched, and the follow-up of a background job.
    let (unit, follow_up) = (Uuid::from_u128(0xb001), Uuid::from_u128(0xb002));
    c.exec(&format!(
        "INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{unit}','{P}','{OWNER}','DEV','unit 1');
         INSERT INTO work_items(id,run_id,unit,position,title,task,kind,conversation_id)
            VALUES(9001,'{chat}',1,1,'Unit','Build it','build','{unit}');
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status,delivery,sprint_run,sprint_item,sprint_launched)
            VALUES('{unit}','{unit}','build','Unit 1','true','true','complete','{{}}','{chat}',9001,true);
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status,job_parent)
            SELECT '{follow_up}',conversation_id,'ask','A job finished','true','true','complete','{chat}' FROM runs WHERE id='{chat}'"
    ))
    .await;
    assert!(placed(waits.receipt).await.is_null());
    let next = c.turn(OWNER, "The next thing I ask").await;
    assert_eq!(placed(waits.receipt).await, next.to_string());
    assert_eq!(placed(shown.receipt).await, chat.to_string());

    // The log: numbers, codes and identifiers. No column can hold a line or
    // a message, and the only text is the owner's login, held by a key.
    assert_eq!(
        c.text(
            "SELECT string_agg(table_name||'.'||column_name||' '||data_type,',' ORDER BY 1)
             FROM information_schema.columns WHERE table_name IN ('entry_log','entry_log_scores')
               AND data_type NOT IN ('bigint','integer','smallint','real','boolean','uuid','timestamp with time zone','USER-DEFINED')"
        )
        .await,
        "entry_log.owner text"
    );
    assert_eq!(
        c.text(
            "SELECT string_agg(a.attname,',') FROM pg_constraint k JOIN pg_attribute a ON a.attrelid=k.conrelid AND a.attnum=ANY(k.conkey)
             WHERE k.conrelid='entry_log'::regclass AND k.contype='f' AND k.confrelid='operators'::regclass"
        )
        .await,
        "owner"
    );
    assert_eq!(c.text("SELECT count(*)::text FROM pg_type t JOIN pg_attribute a ON a.atttypid=t.oid
        WHERE a.attrelid IN ('entry_log'::regclass,'entry_log_scores'::regclass) AND a.attnum>0 AND t.typtype NOT IN ('b','e')").await, "0");
    let own = store::own_log(&db, OWNER, Some(id(P))).await.unwrap();
    assert!(own["counts"].as_array().unwrap().iter().any(|n| n["event"] == "undone" && n["action"] == "widened" && n["within"] == "day"), "{own}");
    assert!(!own.to_string().contains("euros") && !store::totals(&db).await.unwrap().is_empty());
    // A person's log is their own: no row of a teammate's entry.
    let theirs = store::own_log(&db, MEMBER, Some(id(P))).await.unwrap();
    let theirs = theirs["rows"].as_array().unwrap();
    assert_eq!(theirs.len().to_string(), c.text(&format!("SELECT count(*)::text FROM entry_log WHERE owner='{MEMBER}'")).await);
    for row in theirs {
        let entry: Uuid = row["entry_id"].as_str().unwrap().parse().unwrap();
        assert_eq!(c.entry(entry).await.owner, MEMBER);
    }
}
