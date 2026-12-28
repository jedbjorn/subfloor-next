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
    // A re-invitation or settings change does not revive the old request.
    assert!(!promote(&db, q, b).await?);
    sqlx::raw_sql(
        "UPDATE box_queue SET grant_id=(SELECT grant_id FROM members WHERE login='tester');
         UPDATE projects SET environment_revision=environment_revision+1",
    )
    .execute(&db)
    .await?;
    assert!(!promote(&db, q, b).await?);
    sqlx::query("UPDATE box_queue SET machine_id=$1,environment_revision=(SELECT environment_revision FROM projects)")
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
async fn explicit_windows_runner_excludes_box_loans_through_every_alias() -> sqlx::Result<()> {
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
         UPDATE box_queue SET platform='windows'",
    ).execute(&db).await?;
    let (queue, guest) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT queue_id,machine_id FROM box_turns WHERE position=1",
    )
    .fetch_one(&db)
    .await?;
    assert!(candidates(&db).await?.is_empty());
    assert!(!promote(&db, queue, guest).await?);
    Ok(())
}

#[test]
fn only_new_user_accessibility_and_session_bus_units_can_settle() {
    let a11y = "unit added: user at-spi-dbus-bus.service running";
    let dbus = "unit added: user dbus.service running";
    let broker = "unit added: user dbus-broker.service running";
    let eligible = |changes: &[&str]| {
        session_start_only(
            &changes
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>(),
        )
    };
    assert!(eligible(&[a11y, dbus]));
    assert!(eligible(&[a11y, broker]));
    assert!(!eligible(&[]));
    for other in [
        "unit removed: user dbus.service running",
        "unit added: dbus.service running",
        "unit added: user dbus.service enabled",
        "unit added: user other.service running",
        "path changed: /home/sf-test/work",
        UNKNOWN,
    ] {
        assert!(!eligible(&[dbus, other]));
    }
}

#[tokio::test]
async fn session_grace_requires_a_successful_receipt_and_is_per_lease() -> sqlx::Result<()> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("queue test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(POOL).execute(&db).await?;
    let lease = sqlx::query_scalar::<_, Uuid>(
        "UPDATE box_leases SET phase='releasing',run_id=(SELECT id FROM runs)
         WHERE machine_id=(SELECT id FROM dev_machines WHERE name='A') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    assert!(!start_session_settle(&db, lease).await?);
    sqlx::query(
        "INSERT INTO machine_commands(machine_id,machine,run_id,login,role,command,state,exit_code,finished_at)
         SELECT machine_id,'A',run_id,'tester','DEV','Send checkout','exited',0,now()
         FROM box_leases WHERE id=$1",
    )
    .bind(lease)
    .execute(&db)
    .await?;
    assert!(!start_session_settle(&db, lease).await?);
    sqlx::query("UPDATE machine_commands SET command='fixture',exit_code=1")
        .execute(&db)
        .await?;
    assert!(!start_session_settle(&db, lease).await?);
    sqlx::query("UPDATE machine_commands SET exit_code=0")
        .execute(&db)
        .await?;
    assert!(start_session_settle(&db, lease).await?);
    assert!(!start_session_settle(&db, lease).await?);
    Ok(())
}
