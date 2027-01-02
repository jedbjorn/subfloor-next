//! Exercise the real conductor with a missing approval and a failing queue.
//! No scheduler, model or elapsed retry interval is needed.
use super::*;
use crate::{Config, auth::Operator, connections::Access, test_db::Cluster};
use axum::extract::{Extension, Path, State};
use clap::Parser;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::{broadcast, watch};

async fn setup(db: sqlx::PgPool) -> Result<App> {
    sqlx::migrate!().run(&db).await?;
    seed(&db).await?;
    Ok(app(db))
}

async fn seed(db: &sqlx::PgPool) -> Result<()> {
    sqlx::raw_sql(
        "INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/sample','Sample','small','Local','true');
         INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
         INSERT INTO operators(login) VALUES ('tester');
         INSERT INTO members(project_id,login,role) SELECT id,'tester','user' FROM projects;
         INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'tester','Sample','DEV' FROM projects;"
    ).execute(db).await?;
    Ok(())
}

fn app(db: sqlx::PgPool) -> App {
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

fn plan() -> Value {
    json!({"stage":"development","reviewer":{"provider":"codex"},"decisions":"",
        "workload":"big","rounds":[],"flow":2,"max_units":3})
}

async fn answer(app: &App, card: &Value, choice: &str) -> Result<()> {
    let _ = standstill::answer(
        State(app.clone()),
        Extension(Operator("tester".into())),
        Path(serde_json::from_value(card["id"].clone())?),
        axum::Json(serde_json::from_value(json!({"choice":choice}))?),
    )
    .await
    .unwrap();
    Ok(())
}

#[tokio::test]
async fn ten_failed_joins_stop_only_that_item() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let db = &app.db;
    let repo = tempfile::tempdir()?;
    crate::runner::init_repo(repo.path()).await?;
    let tip = crate::runner::base_revision(repo.path(), &repo.path().join("not-started")).await?;
    sqlx::query("UPDATE projects SET path=$1")
        .bind(repo.path().to_str())
        .execute(db)
        .await?;
    let mut sprint = plan();
    sprint["parallel"] = json!(true);
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,sprint_branch)
        SELECT id,'sprint','Sample','Local','true','running',$1,$2 FROM conversations RETURNING id",
    )
    .bind(sprint)
    .bind(&tip)
    .fetch_one(db)
    .await?;
    sqlx::raw_sql("INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id)
        SELECT id,1,1,'First','Build','build',conversation_id FROM runs;
        INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'tester','Unit','DEV' FROM projects;")
        .execute(db).await?;
    let mut unit = plan();
    unit["part"] = json!({"sprint":id,"unit":1,"of":1,"local":true});
    let run: Uuid = sqlx::query_scalar("INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,sprint_run,sprint_item,diff)
        SELECT c.id,'build','Unit','Local','true','verified',$1,w.run_id,w.id,'patch'
        FROM work_items w, conversations c WHERE c.title='Unit' RETURNING id")
        .bind(unit).fetch_one(db).await?;
    sqlx::query("UPDATE work_items SET unit_run=$1")
        .bind(run)
        .execute(db)
        .await?;
    let line = || {
        sqlx::query_scalar::<_, String>("SELECT progress FROM runs WHERE kind='sprint'")
            .fetch_one(db)
    };
    for n in 1..=10 {
        parallel::tend(&app, id).await?;
        assert!(line().await?.contains("approval is not on record"));
        if n == 1 {
            parallel::attempted(&app, id, 1, "join", Ok(())).await?;
            parallel::tend(&app, id).await?;
        }
        let state: String = sqlx::query_scalar("SELECT state FROM work_items")
            .fetch_one(db)
            .await?;
        assert_eq!(state, if n == 10 { "stopped" } else { "active" });
    }
    parallel::tend(&app, id).await?;
    let cards = standstill::list(db, "tester").await?;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["what"], line().await?);
    assert!(cards[0]["why"].as_str().unwrap().contains("cannot join"));
    assert!(cards[0]["buttons"]["skip"].is_null());
    parallel::tend(&app, id).await?;
    assert!(!FAILURES.lock().unwrap().contains_key(&Attempt::Unit(id, 1)));
    answer(&app, &cards[0], "go").await?;
    parallel::tend(&app, id).await?;
    parallel::tend(&app, id).await?;
    assert!(line().await?.contains("approval is not on record"));
    assert!(standstill::list(db, "tester").await?.is_empty());
    Attempt::Unit(id, 1).succeeded();
    Ok(())
}

async fn refuse_steps(db: &sqlx::PgPool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE SEQUENCE attempts;
        CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN PERFORM nextval('attempts'); RAISE EXCEPTION 'No room for a step'; END $$;
        CREATE TRIGGER refuse BEFORE INSERT ON runs FOR EACH ROW EXECUTE FUNCTION refuse();",
    )
    .execute(db)
    .await?;
    Ok(())
}

#[tokio::test]
async fn a_failed_report_does_not_wake_its_own_worker() -> Result<()> {
    use tokio::time::{Duration, timeout};

    // The wake is process-wide. Other tests answer cards and wake it too.
    if std::env::var_os("SF_REPORT_FIXTURE").is_none() {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "conductor::standstill_tests::a_failed_report_does_not_wake_its_own_worker",
                "--nocapture",
            ])
            .env("SF_REPORT_FIXTURE", "1")
            .env_remove("SF_PR_WATCH_SCALE")
            .status()?;
        anyhow::ensure!(status.success());
        return Ok(());
    }
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let db = &app.db;
    let mut sprint = plan();
    sprint["parallel"] = json!(true);
    sqlx::query(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
         SELECT id,'sprint','Sample','Local','true','running',$1 FROM conversations",
    )
    .bind(sprint)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id)
         SELECT id,1,1,'Report','Investigate','report',conversation_id FROM runs",
    )
    .execute(db)
    .await?;
    refuse_steps(db).await?;
    let mut updates = app.events.subscribe();
    let (stop, rx) = watch::channel(false);
    let worker = tokio::spawn(parallel::worker(app.clone(), rx));
    timeout(Duration::from_secs(60), async {
        loop {
            updates.recv().await?;
            let line: String = sqlx::query_scalar("SELECT progress FROM runs")
                .fetch_one(db)
                .await?;
            if line.contains("No room for a step") {
                return anyhow::Ok(());
            }
        }
    })
    .await??;
    tokio::time::sleep(Duration::from_millis(250)).await;
    stop.send(true)?;
    worker.await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT last_value FROM attempts")
            .fetch_one(db)
            .await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_failed_queue_keeps_the_ended_step_and_waits_for_a_person() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let db = &app.db;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
        SELECT id,'build','Sample','Local','true','running',$1 FROM conversations RETURNING id",
    )
    .bind(plan())
    .fetch_one(db)
    .await?;
    let step = sqlx::query_scalar(
        "INSERT INTO runs(parent_run,kind,step,prompt,dev,verify,status)
        VALUES ($1,'step','plan','Plan','Local','true','running') RETURNING id",
    )
    .bind(id)
    .fetch_one(db)
    .await?;
    refuse_steps(db).await?;
    advance_after(
        &app,
        id,
        Some(Ended {
            step,
            error: None,
            stopping: false,
        }),
    )
    .await?;
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT status='complete' FROM runs WHERE id=$1")
            .bind(step)
            .fetch_one(db)
            .await?
    );
    for _ in 1..10 {
        assert!(standstill::list(db, "tester").await?.is_empty());
        advance(&app).await?;
    }
    let cards = standstill::list(db, "tester").await?;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["buttons"], json!({"go":"Try again","stop":"Stop"}));
    assert!(
        cards[0]["why"]
            .as_str()
            .unwrap()
            .contains("No room for a step")
    );
    advance(&app).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT last_value FROM attempts")
            .fetch_one(db)
            .await?,
        10
    );
    sqlx::query("DROP TRIGGER refuse ON runs")
        .execute(db)
        .await?;
    answer(&app, &cards[0], "go").await?;
    advance(&app).await?;
    advance(&app).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT step FROM runs WHERE status='queued'")
            .fetch_all(db)
            .await?,
        ["develop"]
    );
    Ok(())
}

#[tokio::test]
async fn a_stopped_review_waits_for_other_work_and_only_a_person_can_continue() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    for action in ["go", "skip", "stop", "chat"] {
        stopped_unit(&app, action, false).await?;
        sqlx::query("DELETE FROM runs").execute(&app.db).await?;
        sqlx::query("DELETE FROM conversations WHERE title='Unit'")
            .execute(&app.db)
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn go_on_rechecks_the_saved_tree_when_the_runner_was_blocked() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    stopped_unit(&app, "go", true).await
}

async fn stopped_unit(app: &App, action: &str, blocked_check: bool) -> Result<()> {
    let db = &app.db;
    let mut sprint = plan();
    sprint["parallel"] = json!(true);
    sprint["yolo"] = json!(true);
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
         SELECT id,'sprint','Sample','Local','true','running',$1 FROM conversations RETURNING id",
    )
    .bind(sprint)
    .fetch_one(db)
    .await?;
    sqlx::raw_sql(
        "INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id,state,requires)
         SELECT id,n,n,'Unit','Build','build',conversation_id,
            CASE WHEN n=1 THEN 'active' ELSE 'pending' END,
            CASE WHEN n=3 THEN ARRAY[2] ELSE '{}'::int[] END
         FROM runs,generate_series(1,3) n;
         INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'tester','Unit','DEV' FROM projects;"
    ).execute(db).await?;
    let mut unit = plan();
    unit["part"] = json!({"sprint":id,"unit":2,"of":3,"local":true});
    unit["repairs"] = json!(0);
    if blocked_check {
        unit["stage"] = json!("blocked");
        unit["rounds"] = json!([{
            "developer":{"provider":"codex"},"base":"original","tree":"saved",
            "has_patch":true,"binary_omitted":false,"check":"blocked","verification":"Runner unavailable"
        }]);
    } else {
        unit["stage"] = json!("changes_requested");
        unit["rounds"] = json!([{
            "developer":{"provider":"codex"},"base":"original","tree":"saved",
            "has_patch":true,"binary_omitted":false,"check":"passed","verification":"ok",
            "verdict":"changes_requested","gaps":"","evidence":"No note.",
            "findings":[{"severity":"medium","title":"Add the missing note.","body":"It is not there."}]
        }]);
    }
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,sprint_run,sprint_item,finished_at)
         SELECT c.id,'build','Unit','Local','true','blocked',$1,w.run_id,w.id,'2026-01-01 04:44:12.345+00'
         FROM work_items w, conversations c WHERE c.title='Unit' AND w.unit=2 RETURNING id",
    ).bind(unit).fetch_one(db).await?;
    sqlx::query("UPDATE work_items SET unit_run=$1 WHERE unit=2")
        .bind(run)
        .execute(db)
        .await?;
    parallel::tend(app, id).await?;
    assert!(standstill::list(db, "tester").await?.is_empty());
    sqlx::query("UPDATE work_items SET state='done' WHERE unit=1")
        .execute(db)
        .await?;
    parallel::tend(app, id).await?;
    let cards = standstill::list(db, "tester").await?;
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    // Unit 1 kept the sprint busy long after unit 2 stopped.
    let (progress, same_time): (String, bool) = sqlx::query_as(
        "SELECT r.progress,s.since=u.finished_at FROM runs r
         JOIN standstills s ON s.subject=r.id JOIN runs u ON u.sprint_run=r.id
         WHERE r.id=$1 AND s.state='open'",
    )
    .bind(id)
    .fetch_one(db)
    .await?;
    assert!(
        progress.ends_with("unit 2 stopped · 04:44 UTC"),
        "{progress}"
    );
    assert_eq!(card["what"], progress);
    assert!(same_time);
    if !blocked_check {
        assert_eq!(card["why"], "Add the missing note. It is not there.");
    }
    assert!(
        card["meanwhile"]
            .as_str()
            .unwrap()
            .contains("Unit 3 waits for unit 2")
    );
    assert_eq!(card["buttons"]["skip"], "Leave it out");

    if action == "chat" {
        let mut tx = db.begin().await?;
        let (item, next) = sqlx::query_as(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,delivery,sprint_run,sprint_item)
             SELECT conversation_id,kind,'Go on',dev,verify,delivery,sprint_run,sprint_item FROM runs WHERE id=$1
             RETURNING sprint_item,id",
        ).bind(run).fetch_one(&mut *tx).await?;
        parallel::takes_over(&mut tx, item, next).await?;
        tx.commit().await?;
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT state='closed' AND answer IS NULL FROM standstills WHERE subject=$1"
            )
            .bind(id)
            .fetch_one(db)
            .await?
        );
        return Ok(());
    }

    answer(app, card, action).await?;
    parallel::tend(app, id).await?;
    assert!(standstill::list(db, "tester").await?.is_empty());
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT applied_at IS NOT NULL FROM standstills WHERE subject=$1"
        )
        .bind(id)
        .fetch_one(db)
        .await?
    );
    if action == "stop" {
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT status='cancelled' FROM runs WHERE id=$1")
                .bind(id)
                .fetch_one(db)
                .await?
        );
        return Ok(());
    }
    if action == "skip" {
        assert_eq!(
            sqlx::query_scalar::<_, i32>(
                "SELECT unit FROM work_items WHERE skipped AND state='done' ORDER BY unit"
            )
            .fetch_all(db)
            .await?,
            [2, 3]
        );
        return Ok(());
    }
    advance(app).await?;
    let steps = sqlx::query_as::<_, (String, i32, Value)>(
        "SELECT s.step,s.step_round,r.delivery#>'{rounds,0}'
         FROM runs s JOIN runs r ON r.id=s.parent_run WHERE r.id=$1 AND s.status='queued'",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    assert_eq!(steps.len(), 1);
    let (step, index, round) = &steps[0];
    assert_eq!(*index, 0);
    assert_eq!(round["tree"], "saved");
    if blocked_check {
        assert_eq!(step, "check");
        assert_eq!(round["check"], "pending");
        assert!(round["verdict"].is_null());
    } else {
        assert_eq!(step, "repair");
        assert_eq!(round["verdict"], "changes_requested");
    }
    Ok(())
}

/// An upgraded database may hold open sprints from before the sprint branch.
/// One with a pull request per unit ends and asks for nothing, unless it had
/// ended before: then its record stays as it is. One with a
/// single checkout goes on as work does now. Finished ones are not touched.
#[tokio::test]
async fn an_old_sprint_left_open_ends_with_the_update() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("PostgreSQL unavailable");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    let all = sqlx::migrate!();
    let own = all
        .migrations
        .iter()
        .find(|m| m.description == "old sprints go")
        .expect("the migration")
        .version;
    let mut before = sqlx::migrate!();
    before.migrations.to_mut().retain(|m| m.version < own);
    before.run(&db).await?;
    let app = app(db);
    let db = &app.db;
    seed(db).await?;
    let mut old = plan();
    old.as_object_mut().unwrap().remove("flow");
    old["planner"] = json!({"provider":"codex"});
    let mut apart = old.clone();
    apart["parallel"] = json!(true);
    let add = async |title: &str, status: &str, plan: &Value| -> Result<Uuid> {
        Ok(sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
             SELECT id,'sprint',$1,'Local','true',$2,$3 FROM conversations WHERE title='Sample' RETURNING id",
        )
        .bind(title)
        .bind(status)
        .bind(plan)
        .fetch_one(db)
        .await?)
    };
    let open = add("Open", "running", &apart).await?;
    let done = add("Done", "verified", &apart).await?;
    let single = add("One checkout", "blocked", &old).await?;
    let waiting = add("Waiting", "blocked", &apart).await?;
    let ended = add("Ended", "blocked", &apart).await?;
    sqlx::query(
        "UPDATE runs SET progress='It crashed too often.',finished_at='2026-12-01',
            resume_at=CASE id WHEN $1 THEN now()+interval '1 hour' END WHERE id IN ($1,$2)",
    )
    .bind(waiting)
    .bind(ended)
    .execute(db)
    .await?;
    let record = async || -> Result<Value> {
        Ok(
            sqlx::query_scalar("SELECT to_jsonb(r) FROM runs r WHERE id=$1")
                .bind(ended)
                .fetch_one(db)
                .await?,
        )
    };
    let kept = record().await?;
    sqlx::query(
        "INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id)
         SELECT id,n,n,'Unit','Build','build',conversation_id FROM runs,generate_series(1,2) n WHERE id=$1",
    )
    .bind(open)
    .execute(db)
    .await?;
    let mut part = plan();
    part.as_object_mut().unwrap().remove("flow");
    part["part"] = json!({"sprint":open,"unit":1,"of":2});
    let units: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,sprint_run,sprint_item,sprint_launched)
         SELECT conversation_id,'build','Unit','Local','true',CASE unit WHEN 1 THEN 'verified' ELSE 'blocked' END,
            $1,run_id,id,true FROM work_items ORDER BY unit RETURNING id",
    )
    .bind(part)
    .fetch_all(db)
    .await?;
    // The ended one's last unit had stopped.
    sqlx::query(
        "WITH item AS (INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id,state)
            SELECT id,1,1,'Unit','Build','build',conversation_id,'stopped' FROM runs WHERE id=$1
            RETURNING id,run_id,conversation_id),
         unit AS (INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,sprint_run,sprint_item,sprint_launched)
            SELECT conversation_id,'build','Unit','Local','true','failed',(SELECT delivery FROM runs WHERE id=$2),
                run_id,id,true FROM item RETURNING id)
         SELECT 1 FROM unit",
    )
    .bind(ended)
    .bind(units[0])
    .execute(db)
    .await?;
    sqlx::query(
        "UPDATE work_items w SET unit_run=r.id FROM runs r WHERE r.sprint_item=w.id AND w.run_id=$1",
    )
    .bind(ended)
    .execute(db)
    .await?;
    // This card was written by the old server, before cards recorded a step.
    sqlx::query(
        "INSERT INTO standstills(subject,run_id,project_id,owner_login,audience,href,kind,what,why,meanwhile,go_label,stop_label)
         SELECT r.id,r.id,c.project_id,c.owner_login,'personal','?review='||r.id,'stopped_unit',
                'Unit 2 stopped','No space left.','Nothing waits.','Go on with unit 2','Stop the sprint'
         FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1",
    )
    .bind(open)
    .execute(db)
    .await?;
    assert_eq!(standstill::list(db, "tester").await?.len(), 1);

    all.run(db).await?;
    let ended_record = record().await?;
    let state = async |id: Uuid| -> Result<(String, Value)> {
        Ok(
            sqlx::query_as("SELECT status,delivery FROM runs WHERE id=$1")
                .bind(id)
                .fetch_one(db)
                .await?,
        )
    };
    assert_eq!(state(open).await?.0, "cancelled");
    assert_eq!(state(units[0]).await?.0, "verified");
    assert_eq!(state(units[1]).await?.0, "cancelled");
    assert!(standstill::list(db, "tester").await?.is_empty());
    let (status, record) = state(done).await?;
    assert!(status == "verified" && record["flow"].is_null());
    let (status, record) = state(single).await?;
    assert!(status == "blocked" && record["flow"] == 2);
    assert_eq!(state(waiting).await?.0, "cancelled");
    let mut kept = kept;
    kept["commands_open"] = json!(false);
    kept["tries"] = json!(0);
    kept["retry_at"] = Value::Null;
    kept["machine_wait_since"] = Value::Null;
    kept["direct_candidate"] = Value::Null;
    kept["box_waits"] = json!([]);
    assert_eq!(ended_record, kept);
    // A turn in that unit's chat is work of its own, not a unit of a sprint that is over.
    let mut tx = db.begin().await?;
    let chat = sqlx::query_scalar("SELECT conversation_id FROM runs WHERE id=$1")
        .bind(ended)
        .fetch_one(&mut *tx)
        .await?;
    assert!(parallel::unit_of(&mut tx, chat).await?.is_none());
    tx.rollback().await?;
    // Nothing looks after it any more.
    parallel::tend(&app, open).await?;
    advance(&app).await?;
    let steps: i64 = sqlx::query_scalar("SELECT count(*) FROM runs WHERE parent_run IS NOT NULL")
        .fetch_one(db)
        .await?;
    assert_eq!((state(open).await?.0.as_str(), steps), ("cancelled", 0));
    Ok(())
}

#[tokio::test]
async fn a_machine_loan_preserves_the_runner_retries() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
         SELECT id,'sprint','Example','Local','true','running',$1 FROM conversations RETURNING id",
    )
    .bind(plan())
    .fetch_one(&app.db)
    .await?;
    advance_one(&app, run).await?;
    let step =
        sqlx::query_scalar("UPDATE runs SET status='running' WHERE parent_run=$1 RETURNING id")
            .bind(run)
            .fetch_one(&app.db)
            .await?;
    let work = crate::environments::boxes::exclusion::Work::Step(step);
    for _ in 0..4 {
        let busy = crate::environments::boxes::exclusion::acquire(&app, work, || async {
            Err::<(), _>(crate::runner::dev::MachineBusy("Waiting for the example box.").into())
        }).await.unwrap_err();
        assert!(busy.is::<crate::runner::dev::MachineBusy>());
        assert!(retry_step(&app, run, step, "Waiting for the example box.", true).await?);
        let (status, tries): (String, i32) =
            sqlx::query_as("SELECT status,tries FROM runs WHERE id=$1")
                .bind(step)
                .fetch_one(&app.db)
                .await?;
        assert_eq!((status.as_str(), tries), ("queued", 0));
        sqlx::query("UPDATE runs SET status='running' WHERE id=$1")
            .bind(step)
            .execute(&app.db)
            .await?;
    }
    sqlx::query("UPDATE runs SET machine_wait_since=now()-interval '16 minutes' WHERE id=$1")
        .bind(step)
        .execute(&app.db)
        .await?;
    assert!(retry_step(&app, run, step, "Waiting for the example box.", true).await?);
    let (status, tries, still_waiting): (String, i32, bool) = sqlx::query_as(
        "SELECT status,tries,machine_wait_since<=now()-interval '16 minutes' AND retry_at>now()
         FROM runs WHERE id=$1",
    )
    .bind(step)
    .fetch_one(&app.db)
    .await?;
    assert_eq!((status.as_str(), tries, still_waiting), ("queued", 0, true));
    let check_in = || async {
        crate::checkin::list(State(app.clone()), Extension(Operator("tester".into())))
            .await
            .unwrap()
            .0
    };
    let waiting = check_in().await;
    assert_eq!(waiting["questions"][0]["id"], json!(run));
    assert_eq!(waiting["questions"][0]["progress"], "Waiting for the example box.");
    assert_eq!(waiting["questions"][0]["machine_wait"], true);
    assert_eq!(waiting["waiting"], 1);
    assert_eq!(waiting["active"], json!([]));
    sqlx::query("UPDATE runs SET status='running' WHERE id=$1")
        .bind(step)
        .execute(&app.db)
        .await?;
    let working = check_in().await;
    assert_eq!(working["questions"][0]["id"], json!(run));
    assert_eq!(working["active"], json!([]));
    let work = crate::environments::boxes::exclusion::Work::Step(step);
    crate::environments::boxes::exclusion::acquire(&app, work, || async { Ok(()) }).await?;
    let resumed = check_in().await;
    assert_eq!(resumed["questions"], json!([]));
    assert_eq!(resumed["active"][0]["id"], json!(run));
    assert!(retry_step(&app, run, step, "The example runner failed.", false).await?);
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT tries FROM runs WHERE id=$1")
            .bind(step)
            .fetch_one(&app.db)
            .await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_restarted_sprint_clears_its_box_wait() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,box_waits,machine_wait_since)
         SELECT id,'sprint','Example','Local','true','running',$1,ARRAY[gen_random_uuid()],
             now()-interval '16 minutes' FROM conversations RETURNING id",
    ).bind(plan()).fetch_one(&app.db).await?;
    advance_one(&app, run).await?;
    let check_in = || async {
        crate::checkin::list(State(app.clone()), Extension(Operator("tester".into())))
            .await.unwrap().0
    };
    assert_eq!(check_in().await["questions"][0]["id"], json!(run));
    recover::recover(&app).await?;
    let state: (String, bool) = sqlx::query_as(
        "SELECT status,cardinality(box_waits)=0 AND machine_wait_since IS NULL FROM runs WHERE id=$1",
    ).bind(run).fetch_one(&app.db).await?;
    assert_eq!(state, ("running".into(), true));
    assert_eq!(check_in().await["questions"], json!([]));
    Ok(())
}

#[tokio::test]
async fn a_direct_candidate_survives_failure_cancellation_and_the_last_restart() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let db = &app.db;
    for status in ["failed", "cancelled", "blocked"] {
        let run: Uuid = sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,started_at,
                 direct_candidate,machine_wait_since,cancel_requested,crashes)
             SELECT id,'build','Example','Local','true','running',now(),$1,now(),
                 $2='cancelled',CASE WHEN $2='blocked' THEN 2 ELSE 0 END
             FROM conversations RETURNING id",
        )
        .bind(json!({"earlier":"Earlier example", "answer":"Example answer", "diff":"Example patch"}))
        .bind(status)
        .fetch_one(db)
        .await?;
        if status == "blocked" {
            sqlx::query("UPDATE server_alive SET clean=false,at=now()")
                .execute(db).await?;
            crate::resume::recover(&app).await?;
        } else {
            crate::jobs::fail(db, run, "Example check failed", false).await?;
        }
        let (actual, answer, diff, cleared, crashes): (String, String, String, bool, i32) =
            sqlx::query_as("SELECT status,answer,diff,direct_candidate IS NULL AND machine_wait_since IS NULL,crashes
                            FROM runs WHERE id=$1")
                .bind(run).fetch_one(db).await?;
        assert_eq!(actual, status);
        assert_eq!(answer, "Earlier example\n\nExample answer");
        assert_eq!(diff, "Example patch");
        assert!(cleared);
        assert_eq!(crashes, if status == "blocked" { 3 } else { 0 });
    }
    Ok(())
}

#[tokio::test]
async fn resume_runs_the_unavailable_check_before_a_live_drive() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        return Ok(());
    };
    let app = setup(cluster.pool("postgres").await).await?;
    let mut delivery = plan();
    delivery["stage"] = json!("blocked");
    delivery["live_drive"] = json!("echo example");
    delivery["rounds"] = json!([{
        "developer":{"provider":"codex"},"base":"example-base","tree":"example-tree",
        "has_patch":true,"binary_omitted":false,"check":"unavailable","verification":"Example missing runner",
        "verdict":"approved","evidence":"Example review","gaps":"","findings":[]
    }]);
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery)
         SELECT id,'sprint','Example','Local','true','blocked',$1 FROM conversations RETURNING id",
    )
    .bind(delivery)
    .fetch_one(&app.db)
    .await?;
    let mut tx = app.db.begin().await?;
    crate::delivery::manage::go_on(&mut tx, run).await?;
    tx.commit().await?;
    advance_one(&app, run).await?;
    let step: String =
        sqlx::query_scalar("SELECT step FROM runs WHERE parent_run=$1 AND status='queued'")
            .bind(run)
            .fetch_one(&app.db)
            .await?;
    assert_eq!(step, "check");
    Ok(())
}

#[tokio::test]
async fn an_old_blocked_step_does_not_create_new_check_in_work() -> Result<()> {
    let Some(cluster) = Cluster::start() else {
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    let mut before = sqlx::migrate!();
    before.migrations.to_mut().retain(|m| m.version < 230);
    before.run(&db).await?;
    seed(&db).await?;
    let app = app(db);
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,interrupted,finished_at)
         SELECT id,'sprint','Example','Local','true','blocked',$1,true,now()-interval '30 days' FROM conversations RETURNING id",
    ).bind(plan()).fetch_one(&app.db).await?;
    let question: Uuid = sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,created_at,question)
         SELECT id,'ask','Example','Local','true','blocked',now()-interval '30 days','Run the example command?'
         FROM conversations RETURNING id",
    )
    .fetch_one(&app.db)
    .await?;
    sqlx::query(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
         SELECT id,'ask','Example','Local','true','complete' FROM conversations",
    )
    .execute(&app.db)
    .await?;
    sqlx::migrate!().run(&app.db).await?;
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT question_set_aside FROM runs WHERE id=$1")
            .bind(question)
            .fetch_one(&app.db)
            .await?
    );
    advance(&app).await?;
    assert!(standstill::list(&app.db, "tester").await?.is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM runs WHERE id=$1")
            .bind(run)
            .fetch_one(&app.db)
            .await?,
        "blocked"
    );
    Ok(())
}
