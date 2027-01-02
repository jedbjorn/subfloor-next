//! Live designation is the authority. These records keep a stable machine
//! for leases, existing settings and images, even while the tag is absent.
use super::{exclusion, lease};
use crate::{
    App,
    changes::{About, What},
    environments::Tx,
    loops::REST,
    runner::boxes as transport,
    scheduler::LOOK,
};
use serde_json::{Value, json};
use std::time::Instant;
use tokio::sync::Mutex;
use uuid::Uuid;

static SCAN: Mutex<()> = Mutex::const_new(());

/// Ask Tailscale every few seconds and the database only when its answer is
/// another one, or now and then. Never ends.
pub(super) async fn watch(app: &App) {
    let mut known: Option<(Value, Instant)> = None;
    loop {
        let status = transport::status().await;
        let now = status.as_ref().ok().map(facts);
        let same = match (&now, &known) {
            (Some(now), Some((then, at))) => now == then && at.elapsed() < REST,
            (None, _) => true,
            _ => false,
        };
        if !same {
            match observed(app, status).await {
                Ok(()) => known = now.map(|now| (now, Instant::now())),
                Err(e) => eprintln!("Test box inventory unavailable: {e}"),
            }
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// What `reconcile` reads of an answer: the rest counts bytes and minutes.
fn facts(status: &Value) -> Value {
    const READ: [&str; 8] = [
        "ID",
        "HostName",
        "DNSName",
        "TailscaleIPs",
        "OS",
        "Tags",
        "Online",
        "LastSeen",
    ];
    let peers = status["Peer"].as_object().into_iter().flatten();
    let peers: Vec<Value> = peers
        .map(|(_, node)| READ.iter().map(|key| node[*key].clone()).collect())
        .collect();
    json!([status["BackendState"], status["Self"]["ID"], peers])
}

/// Serialize observations so an older result cannot reinstate a withdrawn
/// tag. No guest operation or first-contact probe is needed to join.
pub(crate) async fn refresh(app: &App) -> sqlx::Result<()> {
    observed(app, transport::status().await).await
}

async fn observed(app: &App, status: anyhow::Result<Value>) -> sqlx::Result<()> {
    let _scan = SCAN.lock().await;
    if observe_status(&app.db, status).await? {
        app.changed_in(What::about(About::Machines));
        lease::poke();
    }
    Ok(())
}

// A failed or incomplete read is not evidence that any tag was withdrawn.
async fn observe_status(db: &sqlx::PgPool, status: anyhow::Result<Value>) -> sqlx::Result<bool> {
    let Ok(status) = status else {
        return Ok(false);
    };
    if status["BackendState"] != "Running"
        || !status["Peer"].is_object()
        || status["Self"]["ID"].as_str().is_none_or(str::is_empty)
    {
        return Ok(false);
    }
    reconcile(db, &status).await
}

#[derive(sqlx::FromRow)]
struct Machine {
    id: Uuid,
    address: String,
    peer_id: Option<String>,
    box_id: Option<Uuid>,
    configured: bool,
}

struct Guest<'a> {
    id: &'a str,
    name: &'a str,
    address: &'a str,
    platform: &'static str,
    online: bool,
    last_seen: Option<&'a str>,
}

pub(super) fn platform(node: &Value) -> &'static str {
    match node["OS"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "darwin" | "macos" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        _ => "unknown",
    }
}

fn guest<'a>(status: &'a Value, node: &'a Value) -> Option<Guest<'a>> {
    let address = transport::route(node)?;
    let id = transport::identity(status, address).ok()?;
    let platform = platform(node);
    let name = node["HostName"]
        .as_str()
        .filter(|s| crate::environments::identifier(s) && s.len() <= 120)
        .unwrap_or_else(|| address.split('.').next().unwrap_or(address));
    Some(Guest {
        id,
        name,
        address,
        platform,
        online: node["Online"] == true,
        last_seen: node["LastSeen"].as_str().filter(|value| !value.starts_with("0001-")),
    })
}

async fn reconcile(db: &sqlx::PgPool, status: &Value) -> sqlx::Result<bool> {
    let _gate = exclusion::gate().await;
    let mut tx = db.begin().await?;
    let machines = sqlx::query_as::<_, Machine>(
        "SELECT m.id,m.address,b.peer_id,a.box_id,b.machine_id IS NOT NULL AS configured
         FROM dev_machines m LEFT JOIN test_boxes b ON b.machine_id=m.id
         LEFT JOIN box_aliases a ON a.machine_id=m.id WHERE m.kind='tailscale'
         ORDER BY configured DESC, EXISTS(SELECT FROM projects WHERE machine_id=m.id) DESC,
                  m.runner<>'' DESC,m.id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut by_peer = std::collections::HashMap::<_, Vec<_>>::new();
    for machine in &machines {
        // A reused address still counts as a conflict for the new node.
        // Only a genuinely absent name may follow its prior binding.
        let current = transport::identity(status, &machine.address)
            .ok()
            .or_else(|| {
                let found =
                    transport::binding(status, &machine.address, machine.peer_id.as_deref())
                        .ok()?;
                found["ID"].as_str()
            });
        if let Some(peer) = current {
            by_peer.entry(peer).or_default().push(machine);
        }
    }
    let peers = status["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values());
    let mut active = Vec::new();
    let mut changed = false;
    for node in peers.filter_map(|node| guest(status, node)) {
        let aliases = by_peer.remove(node.id).unwrap_or_default();
        let machine = match canonical(&machines, &aliases, node.id) {
            Choice::Existing(id) => id,
            Choice::New => create(&mut tx, &node).await?,
            Choice::Conflict => continue,
        };
        active.push(machine);
        changed |= observe(&mut tx, &node, machine, &aliases).await?;
    }
    changed |= sqlx::query(
        "UPDATE test_boxes SET live=false,online=false
         WHERE live AND NOT (machine_id=ANY($1))",
    )
    .bind(&active)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 0;
    changed |= lift_rolling(&mut *tx).await?;
    tx.commit().await?;
    Ok(changed)
}

/// Old rolling returns may have recorded findings that no longer hold a box.
pub(super) async fn lift_rolling(db: impl sqlx::PgExecutor<'_>) -> sqlx::Result<bool> {
    Ok(sqlx::query(
        "UPDATE test_boxes b SET state='idle',look=NULL,revision=revision+1
         WHERE b.live AND b.reset='rolling' AND b.state='needs_look' AND b.operation IS NULL
           AND (b.platform='windows' OR b.look->>'reason' IN ('changes','credentials','unreachable')
                OR b.look->>'ending' IS NOT NULL)
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
    )
    .execute(db)
    .await?
    .rows_affected()
        != 0)
}

#[derive(Debug, PartialEq)]
enum Choice {
    Existing(Uuid),
    New,
    Conflict,
}

// The existing binding wins over aliases, then an existing box over a dev
// target. An address reused by another peer must not inherit the binding.
// Withhold conflicting records rather than losing a managed configuration.
fn canonical(all: &[Machine], aliases: &[&Machine], peer: &str) -> Choice {
    let bound = all.iter().find(|m| m.peer_id.as_deref() == Some(peer));
    let chosen = bound.or_else(|| aliases.first().copied());
    let Some(machine) = chosen else {
        return Choice::New;
    };
    if !aliases.iter().any(|a| a.id == machine.id)
        || aliases.iter().any(|m| {
            m.box_id.is_some_and(|id| id != machine.id)
                || m.peer_id.as_deref().is_some_and(|id| id != peer)
                || m.configured && m.id != machine.id
                || m.box_id.is_none() && exclusion::checking(m.id)
        })
    {
        return Choice::Conflict;
    }
    Choice::Existing(machine.id)
}

async fn create(tx: &mut Tx<'_>, guest: &Guest<'_>) -> sqlx::Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "WITH added AS (
            INSERT INTO dev_machines(id,name,kind,address,platform)
            SELECT $1,CASE WHEN EXISTS(SELECT FROM dev_machines WHERE lower(name)=lower($2))
                THEN left($2,110)||' '||left($1::uuid::text,8) ELSE $2 END,
                'tailscale',$3,$4 RETURNING id
         ) INSERT INTO machine_maintenance(machine_id) SELECT id FROM added",
    )
    .bind(id)
    .bind(guest.name)
    .bind(guest.address)
    .bind(guest.platform)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

async fn observe(
    tx: &mut Tx<'_>,
    guest: &Guest<'_>,
    id: Uuid,
    aliases: &[&Machine],
) -> sqlx::Result<bool> {
    let updated = sqlx::query(
        "INSERT INTO test_boxes(machine_id,reset,peer_id,live,online,platform)
         VALUES($1,'rolling',$2,true,$3,$4)
         ON CONFLICT(machine_id) DO UPDATE SET peer_id=$2,live=true,online=$3,platform=$4,retired_at=NULL
         WHERE (test_boxes.peer_id,test_boxes.live,test_boxes.online,test_boxes.platform)
            IS DISTINCT FROM ($2,true,$3,$4) OR test_boxes.retired_at IS NOT NULL",
    )
    .bind(id)
    .bind(guest.id)
    .bind(guest.online)
    .bind(guest.platform)
    .execute(&mut **tx)
    .await?;
    let seen = sqlx::query(
        "WITH seen AS (SELECT CASE WHEN $2 THEN now() ELSE box_seen($3) END AS at)
         UPDATE test_boxes b SET last_seen=least(now(),seen.at) FROM seen
         WHERE b.machine_id=$1 AND seen.at IS NOT NULL AND (b.last_seen IS NULL OR
             b.last_seen < least(now(),seen.at) - CASE WHEN $2 THEN interval '20 seconds' ELSE interval '0' END)",
    )
    .bind(id)
    .bind(guest.online)
    .bind(guest.last_seen)
    .execute(&mut **tx)
    .await?;
    let mut ids: Vec<_> = aliases
        .iter()
        .filter(|m| m.box_id.is_none())
        .map(|m| m.id)
        .collect();
    if aliases.is_empty() {
        ids.push(id);
    }
    if !ids.is_empty() {
        sqlx::query("INSERT INTO box_aliases(machine_id,box_id) SELECT unnest($1::uuid[]),$2")
            .bind(&ids)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    let restored = sqlx::query(
        "UPDATE dev_machines SET forgotten_at=NULL,revision=revision+1
         WHERE forgotten_at IS NOT NULL
           AND (id=$1 OR id IN (SELECT machine_id FROM box_aliases WHERE box_id=$1))",
    ).bind(id).execute(&mut **tx).await?;
    Ok(updated.rows_affected() != 0 || !guest.online && seen.rows_affected() != 0
        || !ids.is_empty() || restored.rows_affected() != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db::Cluster;

    #[tokio::test]
    async fn upgrade_repairs_test_box_pool() -> sqlx::Result<()> {
        let Some(cluster) = Cluster::start() else {
            eprintln!("box pool repair upgrade skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        let migrations = sqlx::migrate!();
        let mut old = sqlx::migrate!();
        old.migrations.to_mut().retain(|m| m.version < 168);
        old.run(&db).await.unwrap();
        sqlx::raw_sql(
            r#"WITH fixtures(name,reset,look,reference,operation) AS (VALUES
                ('example-empty','rolling','{"reason":"changes","credentials":[]}','{}',NULL),
                ('example-absent','rolling','{"reason":"changes"}','{}',NULL),
                ('example-credentials','rolling','{"reason":"changes","credentials":["example-entry"]}','{}',NULL),
                ('example-snapshot','snapshots','{"reason":"changes"}','{}',NULL),
                ('example-snapshot-access','snapshots','{"reason":"access"}',NULL,NULL),
                ('example-unusable','rolling','{"reason":"access"}',NULL,NULL),
                ('example-repair-started','rolling','{"reason":"access"}',NULL,NULL),
                ('example-repair-timed_out','rolling','{"reason":"access"}',NULL,NULL),
                ('example-repair-uncertain','rolling','{"reason":"access"}',NULL,NULL),
                ('example-taken','rolling','{"reason":"access"}',NULL,NULL),
                ('example-reference','rolling','{"reason":"access"}','{}',NULL),
                ('example-leased','rolling','{"reason":"access"}',NULL,NULL),
                ('example-operation','rolling','{"reason":"changes"}','{}','{"op":"example"}')
            ), added AS (
                INSERT INTO dev_machines(name,kind,address,platform)
                    SELECT name,'tailscale',name||'.test','linux' FROM fixtures RETURNING id,name
            )
            INSERT INTO test_boxes(machine_id,reset,state,look,reference,operation,revision,hypervisor_id,domain)
                SELECT id,reset,'needs_look',look::jsonb,reference::jsonb,operation::jsonb,7,
                    CASE WHEN reset='snapshots' THEN (SELECT id FROM dev_machines WHERE kind='local') END,
                    CASE WHEN reset='snapshots' THEN name END
                FROM added JOIN fixtures USING(name);
            INSERT INTO box_aliases SELECT machine_id,machine_id FROM test_boxes;
            INSERT INTO box_events(machine_id,kind)
                SELECT id,CASE WHEN name='example-taken' THEN 'taken' ELSE 'refused' END
                FROM dev_machines WHERE name IN ('example-taken','example-unusable','example-snapshot-access');
            INSERT INTO box_images(machine_id,kind,gen,snapshot,state)
                SELECT id,images.kind,gen,snapshot,'current' FROM dev_machines
                CROSS JOIN (VALUES ('recovery',0,'adopted'),('fresh',1,'sf-fresh-1')) images(kind,gen,snapshot)
                WHERE name='example-snapshot-access';
            INSERT INTO box_repairs(machine_id,revision,reason,tools,action,outcome)
                SELECT id,7,'access',ARRAY['git'],ARRAY['git'],outcome FROM dev_machines
                JOIN (VALUES ('started'),('timed_out'),('uncertain')) repairs(outcome)
                    ON name='example-repair-'||outcome;
            INSERT INTO box_leases(machine_id,holder_kind,phase,until,heartbeat_until)
                SELECT id,'operator','preparing',now(),now() FROM dev_machines WHERE name='example-leased';
            INSERT INTO box_queue(machine_id,last_machine,lane,holder_kind,minutes,request_key,seen_until)
                SELECT CASE WHEN pinned THEN id END,id,0,'operator',5,gen_random_uuid(),now()
                FROM dev_machines CROSS JOIN (VALUES (true),(false)) goals(pinned)
                WHERE name='example-unusable';"#,
        )
        .execute(&db)
        .await?;
        migrations.run(&db).await.unwrap();

        let boxes = sqlx::query_as::<_, (String, Option<String>, Option<i64>)>(
            "SELECT m.name,b.state,b.revision FROM dev_machines m LEFT JOIN test_boxes b ON b.machine_id=m.id
             WHERE m.name LIKE 'example-%' ORDER BY m.name",
        )
        .fetch_all(&db)
        .await?;
        let states: Vec<_> = boxes
            .iter()
            .map(|(name, state, revision)| (name.as_str(), state.as_deref(), *revision))
            .collect();
        assert_eq!(
            states,
            [
                ("example-absent", Some("idle"), Some(8)),
                ("example-credentials", Some("needs_look"), Some(7)),
                ("example-empty", Some("idle"), Some(8)),
                ("example-leased", Some("needs_look"), Some(7)),
                ("example-operation", Some("needs_look"), Some(7)),
                ("example-reference", Some("idle"), Some(8)),
                ("example-repair-started", Some("idle"), Some(8)),
                ("example-repair-timed_out", Some("idle"), Some(8)),
                ("example-repair-uncertain", Some("idle"), Some(8)),
                ("example-snapshot", Some("needs_look"), Some(7)),
                ("example-snapshot-access", Some("idle"), Some(8)),
                ("example-taken", Some("idle"), Some(8)),
                ("example-unusable", None, None),
            ]
        );
        let images = sqlx::query_scalar::<_, String>(
            "SELECT i.snapshot FROM box_images i JOIN dev_machines m ON m.id=i.machine_id
             WHERE m.name='example-snapshot-access' ORDER BY i.snapshot",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(images, ["adopted", "sf-fresh-1"]);
        let outcomes = sqlx::query_scalar::<_, String>(
            "SELECT r.outcome FROM box_repairs r JOIN dev_machines m ON m.id=r.machine_id
             WHERE m.name LIKE 'example-repair-%' ORDER BY r.outcome",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(outcomes, ["started", "timed_out", "uncertain"]);
        let receipts: i64 = sqlx::query_scalar(
            r#"SELECT count(*) FROM test_boxes b JOIN box_events e USING(machine_id)
               WHERE b.state='idle' AND b.look IS NULL AND b.reference='{}'::jsonb
                 AND b.cleanup @> '{"result":"accepted","migration":168}'::jsonb
                 AND (b.cleanup->>'at')::bigint=extract(epoch FROM e.at)::bigint
                 AND e.kind='accepted' AND e.detail='{"migration":168}'::jsonb"#,
        )
        .fetch_one(&db)
        .await?;
        assert_eq!(receipts, 2);
        let removed = sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT FROM box_aliases WHERE box_id=m.id)
                AND NOT EXISTS(SELECT FROM box_events WHERE machine_id=m.id)
                AND NOT EXISTS(SELECT FROM box_queue WHERE machine_id=m.id)
                AND EXISTS(SELECT FROM box_queue WHERE last_machine=m.id AND machine_id IS NULL)
             FROM dev_machines m WHERE m.name='example-unusable'",
        )
        .fetch_one(&db)
        .await?;
        assert!(removed);
        Ok(())
    }

    #[tokio::test]
    async fn upgrade_preserves_targets_and_binds_the_actual_guest_once() {
        let Some(cluster) = Cluster::start() else {
            eprintln!("inventory upgrade skipped: PostgreSQL server tools are not installed");
            return;
        };
        let db = cluster.pool("postgres").await;
        let mut old = sqlx::migrate!();
        old.migrations.to_mut().retain(|m| m.version < 148);
        old.run(&db).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO dev_machines(name,kind,address,platform) VALUES
                ('Test','tailscale','guest.example.ts.net','linux'),
                ('Builder','tailscale','100.64.1.1','linux'),
                ('Private','tailscale','home','macos');
             INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines WHERE kind='tailscale';
             INSERT INTO test_boxes(machine_id,reset,account,domain,hypervisor_id)
                SELECT m.id,'snapshots','custom','vm',l.id FROM dev_machines m CROSS JOIN dev_machines l
                WHERE m.name='Test' AND l.kind='local';
             INSERT INTO projects(path,name,mode,dev,verify,machine_id)
                SELECT '/no-repo','First','small','Builder','check',id FROM dev_machines WHERE name='Builder';
             INSERT INTO project_environments(project_id,machine_id,verify)
                SELECT p.id,m.id,'check' FROM projects p CROSS JOIN dev_machines m"
        ).execute(&db).await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();

        let mut status = json!({"BackendState":"Running","Self":{"ID":"here"},"Peer":{
            "one":{"ID":"guest","HostName":"guest","DNSName":"guest.example.ts.net.","TailscaleIPs":["100.64.1.1"],
                   "OS":"Linux","Tags":["tag:sf-test"],"Online":false},
            "two":{"ID":"new","HostName":"new","DNSName":"new.example.ts.net.","OS":"Darwin",
                   "Tags":["tag:sf-test"],"Online":true},
            "three":{"ID":"other","HostName":"home","Tags":[]},
            "four":{"ID":"prod","HostName":"prod","Tags":["tag:sf-test","tag:prod"]},
            "five":{"ID":"here","HostName":"server","Tags":["tag:sf-test"]}
        }});
        assert!(reconcile(&db, &status).await.unwrap());
        assert!(!reconcile(&db, &status).await.unwrap());
        let intact:bool = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM test_boxes)=2
                AND (SELECT count(*) FROM project_environments)=4
                AND (SELECT count(*) FROM dev_environments)=3
                AND EXISTS(SELECT FROM test_boxes WHERE peer_id='new' AND reset='rolling'
                     AND platform='macos' AND live AND online AND checked_at IS NULL)
                AND EXISTS(SELECT FROM projects p JOIN dev_machines m ON m.id=p.machine_id
                     JOIN box_aliases a ON a.machine_id=m.id JOIN test_boxes b ON b.machine_id=a.box_id
                     WHERE m.name='Builder' AND p.verify='check' AND b.peer_id='guest' AND b.live
                     AND NOT b.online AND b.reset='snapshots' AND b.account='custom' AND b.domain='vm')"
        ).fetch_one(&db).await.unwrap();
        assert!(intact);
        let live = async || {
            sqlx::query_scalar::<_, bool>("SELECT live FROM test_boxes WHERE peer_id='guest'")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let failed = Err(anyhow::anyhow!("status timed out"));
        assert!(!observe_status(&db, failed).await.unwrap());
        assert!(!observe_status(&db, Ok(json!({}))).await.unwrap());
        assert!(live().await);
        assert!(!reconcile(&db, &status).await.unwrap());
        status["Peer"]["one"]["Tags"] = json!([]);
        assert!(reconcile(&db, &status).await.unwrap());
        assert!(!live().await);
        status["Peer"]["one"]["Tags"] = json!(["tag:sf-test"]);
        status["Peer"]["one"]["ID"] = json!("impostor");
        assert!(!reconcile(&db, &status).await.unwrap());
        assert!(!live().await);
        status["Peer"]["one"]["ID"] = json!("guest");
        status["Peer"]["one"]["DNSName"] = json!("renamed.example.ts.net.");
        assert!(reconcile(&db, &status).await.unwrap());
        assert!(live().await);
    }
}
