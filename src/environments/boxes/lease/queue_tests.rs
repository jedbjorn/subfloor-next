//! Queue through promotion against isolated PostgreSQL. Guest preparation
//! after promotion belongs to the transport fixture.
use super::*;
use crate::test_db::Cluster;

const POOL: &str = r#"
    INSERT INTO dev_machines(name,kind,address,platform) VALUES
        ('A','tailscale','a.test','linux'),('B','tailscale','b.test','linux'),
        ('C','tailscale','c.test','macos'),
        ('Private','tailscale','private.test','linux');
    INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines ON CONFLICT DO NOTHING;
    INSERT INTO test_boxes(machine_id,reset,platform,os,peer_id,live,online)
        SELECT id,'rolling',platform,'["tool=git"]',name,true,true
        FROM dev_machines WHERE name IN ('A','B','C');
    INSERT INTO box_aliases SELECT machine_id,machine_id FROM test_boxes;
    INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/nowhere','one','small','Local','');
    INSERT INTO project_environments(project_id,machine_id)
        SELECT id,machine_id FROM projects WHERE name='one';
    INSERT INTO operators(login) VALUES ('tester');
    INSERT INTO members(project_id,login,role) SELECT id,'tester','admin' FROM projects;
    INSERT INTO conversations(project_id,owner_login,role,title)
        SELECT id,'tester','DEV','queue' FROM projects;
    INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
        SELECT id,'build','test','Local','','running' FROM conversations;
    INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,minutes,
            request_key,seen_until,platform,capabilities)
        SELECT NULL,2,'run',r.id,c.project_id,'tester','DEV',30,gen_random_uuid(),
            now()+interval '1 hour','linux','{git}'
        FROM dev_machines d CROSS JOIN runs r JOIN conversations c ON c.id=r.conversation_id WHERE d.name='A';
    UPDATE box_queue q SET grant_id=m.grant_id,environment_revision=p.environment_revision
        FROM projects p JOIN members m ON m.project_id=p.id WHERE q.project_id=p.id AND q.login=m.login;
    INSERT INTO box_leases(machine_id,holder_kind,phase,until,heartbeat_until)
        SELECT id,'operator','held',now()+interval '1 hour',now()+interval '1 hour'
        FROM dev_machines WHERE name IN ('A','B');
"#;

#[tokio::test]
async fn a_grant_withdraws_only_waiters_it_satisfies() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else { return Ok(()) };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    sqlx::raw_sql(
        "INSERT INTO box_queue(lane,holder_kind,run_id,project_id,login,role,
                                request_key,seen_until,platform,capabilities)
         SELECT lane,holder_kind,run_id,project_id,login,role,
                gen_random_uuid(),seen_until,w.platform,w.capabilities
         FROM box_queue CROSS JOIN (VALUES ('macos','{git}'::text[]),
                                           ('linux','{example-tool}'::text[])) w(platform,capabilities)",
    ).execute(&db).await?;
    let (run, machine) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT r.id,d.id FROM runs r CROSS JOIN dev_machines d WHERE d.name='A'",
    ).fetch_one(&db).await?;
    withdraw_satisfied(&db, run, machine, None).await?;
    let rows = sqlx::query_as::<_, (String, Vec<String>, String)>(
        "SELECT platform,capabilities,status FROM box_queue ORDER BY platform,capabilities",
    ).fetch_all(&db).await?;
    assert_eq!(rows, [
        ("linux".into(), vec!["example-tool".into()], "waiting".into()),
        ("linux".into(), vec!["git".into()], "cancelled".into()),
        ("macos".into(), vec!["git".into()], "waiting".into()),
    ]);
    Ok(())
}

#[tokio::test]
async fn checkout_cleanup_keeps_projects_with_an_incomplete_last_return() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else { return Ok(()) };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    sqlx::query("UPDATE runs SET status='failed'").execute(&db).await?;
    let (machine, project) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT d.id,p.id FROM dev_machines d CROSS JOIN projects p WHERE d.name='A' AND p.name='one'",
    ).fetch_one(&db).await?;
    let lease = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO box_events(machine_id,project_id,lease_id,kind)
         VALUES($1,$2,$3,'result_copy_failed'),($1,$2,$3,'released')",
    ).bind(machine).bind(project).bind(lease).execute(&db).await?;
    assert!(closed_checkouts(&db, machine, None).await?.is_empty());
    sqlx::query("INSERT INTO box_events(machine_id,project_id,lease_id,kind)
        VALUES($1,$2,gen_random_uuid(),'released')").bind(machine).bind(project).execute(&db).await?;
    assert_eq!(closed_checkouts(&db, machine, None).await?, [project]);
    Ok(())
}

#[tokio::test]
async fn pool_grants_first_compatible_once_and_rechecks_authority() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("queue test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    let named = |name: &str| {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM dev_machines WHERE name=$1")
            .bind(name.to_owned())
            .fetch_one(&db)
    };
    let a = named("A").await?;
    let b = named("B").await?;
    let q: Uuid = sqlx::query_scalar("SELECT id FROM box_queue")
        .fetch_one(&db)
        .await?;
    assert!(candidates(&db).await?.is_empty());
    sqlx::query("DELETE FROM box_leases WHERE machine_id=$1")
        .bind(b)
        .execute(&db)
        .await?;
    assert_eq!(candidates(&db).await?, [(q, b)]);
    sqlx::query("UPDATE runs SET cancel_requested=true")
        .execute(&db)
        .await?;
    assert!(!promote(&db, q, b).await?);
    sqlx::raw_sql(
        "UPDATE runs SET cancel_requested=false; DELETE FROM members WHERE login='tester'",
    )
    .execute(&db)
    .await?;
    assert!(!promote(&db, q, b).await?);
    sqlx::raw_sql(
        "INSERT INTO members(project_id,login,role) SELECT id,'tester','admin' FROM projects;
                   DELETE FROM box_leases",
    )
    .execute(&db)
    .await?;
    // A re-invitation does not revive the old grant.
    assert!(!promote(&db, q, b).await?);
    sqlx::raw_sql(
        "UPDATE box_queue SET grant_id=(SELECT grant_id FROM members WHERE login='tester');
         UPDATE projects SET environment_revision=environment_revision+1",
    )
    .execute(&db)
    .await?;
    // A settings change does not revoke the new grant.
    assert_eq!(candidates(&db).await?, [(q, a), (q, b)]);
    sqlx::query("UPDATE box_queue SET machine_id=$1")
        .bind(a)
        .execute(&db)
        .await?;
    assert_eq!(candidates(&db).await?, [(q, a)]);
    assert!(!promote(&db, q, b).await?);
    sqlx::raw_sql(
        "UPDATE box_queue SET machine_id=NULL;
        UPDATE test_boxes SET online=false WHERE peer_id='A'",
    )
    .execute(&db)
    .await?;
    assert_eq!(candidates(&db).await?, [(q, b), (q, a)]);
    sqlx::query("UPDATE test_boxes SET online=true")
        .execute(&db)
        .await?;
    let (one, two) = tokio::join!(promote(&db, q, a), promote(&db, q, b));
    assert_ne!(one?, two?);
    assert!(candidates(&db).await?.is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM box_leases")
            .fetch_one(&db)
            .await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn pause_closes_admission_while_the_current_borrower_finishes() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("pause test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    sqlx::raw_sql(
        "DELETE FROM box_leases;
         UPDATE machine_maintenance SET paused=true;
         INSERT INTO box_leases(machine_id,holder_kind,run_id,phase,until,heartbeat_until)
            SELECT d.id,'run',r.id,'held',now()+interval '1 hour',now()+interval '1 hour'
            FROM dev_machines d CROSS JOIN runs r WHERE d.name='A'",
    )
    .execute(&db)
    .await?;
    let open = || {
        sqlx::query_scalar::<_, String>("SELECT name FROM box_pool WHERE NOT paused").fetch_all(&db)
    };
    assert_eq!(open().await?, ["A"]);
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT FROM box_admission WHERE NOT paused)
            AND NOT EXISTS(SELECT FROM box_matches)"
        )
        .fetch_one(&db)
        .await?
    );
    sqlx::query("DELETE FROM box_leases").execute(&db).await?;
    assert!(open().await?.is_empty());
    assert!(candidates(&db).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn windows_checkout_uses_the_pool_queue() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("Windows loan test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    sqlx::raw_sql(
        "INSERT INTO dev_machines(name,kind,address,platform,runner) VALUES
            ('Studio','tailscale','studio.test','windows',''),
            ('Paired','tailscale','100.64.1.9','windows','windows-runner');
         INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines ON CONFLICT DO NOTHING;
         INSERT INTO test_boxes(machine_id,reset,platform,peer_id,live,online)
            SELECT id,'rolling',platform,'desktop',true,true FROM dev_machines WHERE name='Studio';
         INSERT INTO box_aliases SELECT id,(SELECT id FROM dev_machines WHERE name='Studio')
            FROM dev_machines WHERE name IN ('Studio','Paired');
         UPDATE box_queue SET platform='windows',capabilities='{}'",
    ).execute(&db).await?;
    let (queue, guest) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT queue_id,machine_id FROM box_turns WHERE position=1",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(candidates(&db).await?, [(queue, guest)]);
    assert!(promote(&db, queue, guest).await?);
    assert!(candidates(&db).await?.is_empty());
    assert!(!promote(&db, queue, guest).await?);
    Ok(())
}

#[tokio::test]
async fn sweep_leaves_a_renewed_loan_alone() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("renewal test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    let machine: Uuid = sqlx::query_scalar(
        "UPDATE box_leases SET heartbeat_until=now()-interval '1 second'
         WHERE machine_id=(SELECT id FROM dev_machines WHERE name='A') RETURNING machine_id",
    )
    .fetch_one(&db)
    .await?;
    let (id, heartbeat_until, until, now): (Uuid, f64, f64, f64) = sqlx::query_as(
        "SELECT id,extract(epoch FROM heartbeat_until)::float8,extract(epoch FROM until)::float8,
            extract(epoch FROM now())::float8 FROM box_leases WHERE machine_id=$1",
    )
    .bind(machine)
    .fetch_one(&db)
    .await?;
    let facts = rules::Facts {
        phase: Phase::Held,
        run_alive: true,
        heartbeat_until,
        until,
    };
    let ending = rules::verdict(&facts, now).unwrap();
    assert_eq!(ending, Ending::Heartbeat);
    sqlx::query(
        "UPDATE box_leases SET heartbeat_until=now()+interval '1 minute' WHERE machine_id=$1",
    )
    .bind(machine)
    .execute(&db)
    .await?;
    let seen = (id, heartbeat_until, until);
    assert!(!mark_end(&db, machine, ending, None, Some(seen)).await?);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT phase FROM box_leases WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?,
        "held"
    );
    Ok(())
}

#[tokio::test]
async fn a_request_refused_for_the_same_reason_waits_longer_each_time() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("refusal test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    sqlx::raw_sql(
        "DELETE FROM box_leases; UPDATE box_queue SET machine_id=(SELECT id FROM dev_machines WHERE name='A')",
    )
    .execute(&db)
    .await?;
    let app = crate::test_db::app(db.clone());
    let (q, a): (Uuid, Uuid) = sqlx::query_as("SELECT id,machine_id FROM box_queue")
        .fetch_one(&db)
        .await?;
    let round = async |lacks: Option<&str>, message: &'static str| -> sqlx::Result<i32> {
        sqlx::query("UPDATE box_capability_gaps SET recheck_at=now()")
            .execute(&db)
            .await?;
        assert_eq!(candidates(&db).await?, [(q, a)]);
        assert!(promote(&db, q, a).await?);
        let w = work(&app, a, "preparing").await?.unwrap();
        match lacks {
            Some(tool) => mismatch(&app, a, &w, tool).await?,
            None => refuse(&app, a, &w, message).await?,
        }
        let (idle, wait): (bool, f64) = sqlx::query_as(
            "SELECT b.state='idle' AND b.look IS NULL,extract(epoch FROM g.recheck_at-now())::float8
             FROM box_capability_gaps g JOIN test_boxes b USING(machine_id)",
        )
        .fetch_one(&db)
        .await?;
        assert!(idle);
        assert!(candidates(&db).await?.is_empty());
        Ok(wait.round() as i32)
    };
    let mut waits = Vec::new();
    for _ in 0..5 {
        waits.push(round(None, NEEDS_LOOK).await?);
    }
    // A changed reason starts over. A waiting request needs no recheck.
    waits.push(round(None, NOT_LET_IN).await?);
    assert_eq!(waits, [2, 4, 8, 16, 30, 2]);
    for tool in ["bwrap", "bwrap", "bwrap", "ffmpeg"] {
        waits.push(round(Some(tool), "").await?);
    }
    assert_eq!(waits[6..], [300, 600, 1200, 300]);
    // Someone fixing the connection also ends its backoff immediately.
    assert_eq!(round(None, NEEDS_LOOK).await?, 2);
    drop(crate::environments::boxes::manage::act(&app, a).await);
    assert_eq!(candidates(&db).await?, [(q, a)]);
    assert_eq!(round(None, NEEDS_LOOK).await?, 4);
    forgiven(&mut *db.acquire().await?, a).await?;
    assert_eq!(candidates(&db).await?, [(q, a)]);
    for _ in 0..9 {
        waits.push(round(Some("ffmpeg"), "").await?);
    }
    assert_eq!(waits.last(), Some(&14400));
    Ok(())
}
