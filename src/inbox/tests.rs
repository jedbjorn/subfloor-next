use super::*;
use crate::Change;
use sqlx::PgPool;

async fn one<T>(db: &PgPool, sql: &str) -> T
where
    T: for<'r> sqlx::Decode<'r, Postgres> + sqlx::Type<Postgres> + Send + Unpin,
{
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

async fn end(db: &PgPool, run: Uuid, status: &str, began: bool) {
    sqlx::query("UPDATE runs SET status='running' WHERE id=$1")
        .bind(run)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET status=$2,began=$3,answer=CASE WHEN $3 THEN 'Done.' ELSE '' END,finished_at=now() WHERE id=$1")
        .bind(run)
        .bind(status)
        .bind(began)
        .execute(db)
        .await
        .unwrap();
}

/// What an open screen heard since: what it is about, one for each write.
fn heard(events: &mut tokio::sync::broadcast::Receiver<Change>) -> Vec<String> {
    std::iter::from_fn(|| events.try_recv().ok())
        .map(|change| match change {
            Change::Shared(what) => format!("{what:?}"),
            _ => "not for everyone".into(),
        })
        .map(|what| {
            let about = what.split("about: ").nth(1).unwrap_or(&what);
            about.split([',', ' ']).next().unwrap().to_owned()
        })
        .collect()
}

/// An answer, a request of ADM and the end of a release wait while the chat
/// works. Its next turn brings all three. One that never began hands them on,
/// and nothing is said twice.
#[tokio::test]
async fn what_waits_comes_in_one_turn_and_once() -> Result<()> {
    let Some(cluster) = crate::test_db::Cluster::start() else {
        eprintln!("inbox test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await?;
    sqlx::raw_sql(
        "INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/nowhere','one','small','Local','');
         INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
         INSERT INTO operators(login) VALUES ('tester');
         INSERT INTO members(project_id,login,role) SELECT id,'tester','admin' FROM projects;
         INSERT INTO conversations(project_id,owner_login,role,title) SELECT id,'tester',r,r FROM projects,unnest(ARRAY['DEV','ADM']) r;
         INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,provider,workload)
            SELECT id,'ask','Work','Local','','running','codex','medium' FROM conversations;
         INSERT INTO question_answers(owner_login,project_id,role,conversation_id,title,body,asked_run,submission,items,questions)
            SELECT c.owner_login,c.project_id,'DEV',c.id,'work','The answer is blue.',r.id,gen_random_uuid(),'[]','{}'
            FROM conversations c JOIN runs r ON r.conversation_id=c.id WHERE c.role='DEV';
         INSERT INTO role_messages(thread_id,hops,kind,subject,body,from_role,from_project,from_conversation,from_run,
                owner_login,to_role,to_project,wake)
            SELECT gen_random_uuid(),1,'request','The box','Use the spare box.','ADM',c.project_id,c.id,r.id,
                'tester','DEV',c.project_id,true FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE c.role='ADM';
         INSERT INTO releases(project_id,login,conversation_id,version,notes,prerelease,repository,status)
            SELECT project_id,owner_login,id,'1.4.0','Notes',false,'example/example','running' FROM conversations WHERE role='DEV';
         UPDATE releases SET status='published',url='https://example.com/v1.4.0',finished_at=now();",
    )
    .execute(&db)
    .await?;
    let app = crate::test_db::app(db.clone());
    let mut events = app.events.subscribe();
    let newest = "SELECT r.id FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE c.role='DEV' ORDER BY r.created_at DESC,r.id DESC LIMIT 1";
    let turns = "SELECT count(*) FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE c.role='DEV'";

    // The chat works: everything waits.
    assert!(!deliver(&app).await?);
    assert!(heard(&mut events).is_empty());
    let first: Uuid = one(&db, newest).await;
    end(&db, first, "complete", true).await;

    // One turn, started for the answer. It reads the rest.
    assert!(deliver(&app).await?);
    assert!(!deliver(&app).await?);
    assert_eq!(heard(&mut events), ["Some(Queue)"]);
    assert_eq!(one::<i64>(&db, turns).await, 2);
    let second: Uuid = one(&db, newest).await;
    let prompt: String = one(&db, newest.replacen("r.id", "r.prompt", 1).as_str()).await;
    assert!(prompt.contains("The answer is blue."), "{prompt}");
    let text = read(&app, second, false).await?;
    assert_eq!(heard(&mut events), ["Some(Work)"]);
    for part in [
        "Use the spare box.",
        "sc message reply",
        "Release 1.4.0 is published. https://example.com/v1.4.0",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("The answer is blue."), "{text}");

    // Cut off and started over: the same again, unless its session has it.
    let text = read(&app, second, false).await?;
    assert!(
        !text.contains("spare box.") && !text.contains("1.4.0"),
        "{text}"
    );
    assert!(heard(&mut events).is_empty());
    let over = read(&app, second, true).await?;
    assert!(
        over.contains("spare box.") && over.contains("1.4.0"),
        "{over}"
    );
    heard(&mut events);

    // It never began. The request it read starts a turn of its own, once, and
    // the release comes along.
    end(&db, second, "failed", false).await;
    assert!(deliver(&app).await?);
    assert!(!deliver(&app).await?);
    assert_eq!(heard(&mut events), ["Some(Queue)"]);
    let third: Uuid = one(&db, newest).await;
    let prompt: String = one(&db, newest.replacen("r.id", "r.prompt", 1).as_str()).await;
    assert!(prompt.contains("Use the spare box."), "{prompt}");
    let text = read(&app, third, true).await?;
    assert!(
        !text.contains("spare box.") && text.contains("1.4.0"),
        "{text}"
    );
    heard(&mut events);

    // Its answer goes back to who asked, and then all is told.
    crate::messages::answered(&app, third, "It uses the spare box now.").await;
    assert_eq!(heard(&mut events), ["Some(Work)"]);
    let reply: String = one(&db, "SELECT body FROM role_messages WHERE from_role='DEV'").await;
    assert_eq!(reply, "It uses the spare box now.");
    end(&db, third, "complete", true).await;
    assert!(!deliver(&app).await?);
    assert_eq!(one::<i64>(&db, turns).await, 3);

    // A published release alone starts no turn. One that stopped or needs a
    // person does, and says so, unless the person stopped it.
    for (version, status, says) in [
        ("1.5.0", "published", None),
        ("1.5.1", "stopped", None),
        ("1.6.0", "failed", Some("Release 1.6.0 stopped: No room.")),
        (
            "1.7.0",
            "held",
            Some("Release 1.7.0 waits for a person: Ready."),
        ),
    ] {
        let before = one::<i64>(&db, turns).await;
        sqlx::query(
            "INSERT INTO releases(project_id,login,conversation_id,version,notes,prerelease,repository,status,problem)
             SELECT project_id,owner_login,id,$1,'Notes',false,'example/example','running','No room.'
             FROM conversations WHERE role='DEV'",
        )
        .bind(version)
        .execute(&db)
        .await?;
        let (status, stopped) = match status {
            "stopped" => ("failed", true),
            other => (other, false),
        };
        sqlx::query("UPDATE releases SET cancel_requested=$2 WHERE version=$1")
            .bind(version)
            .bind(stopped)
            .execute(&db)
            .await?;
        sqlx::query("UPDATE releases SET status=$2,cancel_requested=false WHERE version=$1")
            .bind(version)
            .bind(status)
            .execute(&db)
            .await?;
        assert_eq!(deliver(&app).await?, says.is_some(), "{version}");
        let told = usize::from(says.is_some());
        assert_eq!(heard(&mut events), vec!["Some(Queue)"; told], "{version}");
        let started = one::<i64>(&db, turns).await - before;
        assert_eq!(started, i64::from(says.is_some()), "{version}");
        if let Some(says) = says {
            let run: Uuid = one(&db, newest).await;
            let text = read(&app, run, true).await?;
            assert_eq!(heard(&mut events), ["Some(Work)"], "{version}");
            assert!(text.contains(says), "{text}");
            // The one that was published before comes along, once.
            assert_eq!(
                text.contains("Release 1.5.0 is published."),
                version == "1.6.0",
                "{text}"
            );
            end(&db, run, "complete", true).await;
        }
    }
    Ok(())
}

/// DevOps has no session. What it answered or did is its receipt, also when
/// its turn then stopped; a turn that did neither hands its news on.
#[tokio::test]
async fn devops_hears_what_it_answered_once() -> Result<()> {
    let Some(cluster) = crate::test_db::Cluster::start() else {
        eprintln!("inbox test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(login) VALUES ('local') ON CONFLICT DO NOTHING;
         INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/nowhere','one','small','Local','');
         INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
         INSERT INTO conversations(owner_login,role,title) VALUES ('local','OPS','Box');
         INSERT INTO conversations(project_id,owner_login,role,title) SELECT id,'local','ADM','Box' FROM projects;
         INSERT INTO role_messages(thread_id,hops,kind,subject,body,from_role,from_project,from_conversation,owner_login,to_role,wake)
            SELECT gen_random_uuid(),1,'info','The box','The spare box is free.','ADM',project_id,id,'local','OPS',false
            FROM conversations WHERE role='ADM';",
    )
    .execute(&db)
    .await?;
    let app = crate::test_db::app(db.clone());
    for (status, answer, hears) in [
        ("failed", "", true),
        ("blocked", "Cleaned it. The reboot did not work.", true),
        ("complete", "Done.", false),
    ] {
        let run: Uuid = one(
            &db,
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
             SELECT id,'ask','Look','Local','','running' FROM conversations WHERE role='OPS' RETURNING id",
        )
        .await;
        let text = read(&app, run, true).await?;
        assert_eq!(text.contains("spare box"), hears, "{status}: {text}");
        sqlx::query("UPDATE runs SET status=$2,answer=$3,finished_at=now() WHERE id=$1")
            .bind(run)
            .bind(status)
            .bind(answer)
            .execute(&db)
            .await?;
    }
    // A turn that acted and was cut before its answer heard it too.
    sqlx::raw_sql("UPDATE runs SET answer='',setup_taken=true WHERE status='blocked'")
        .execute(&db)
        .await?;
    let holder: Uuid = one(&db, "SELECT delivered_run FROM role_messages").await;
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT unheard($1,NULL,false)")
            .bind(holder)
            .fetch_one(&db)
            .await?
    );
    Ok(())
}
