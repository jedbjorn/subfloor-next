//! The server picture DevOps reads each step: what the owner already sees in
//! the app across projects, connections and updates. Counts and states only:
//! no chat text, prompts, member logins, secret values or connection details.
use super::*;
use sqlx::FromRow;

/// A project DevOps may name by its handle this step.
#[derive(Clone)]
pub(super) struct Known {
    pub id: Uuid,
    pub name: String,
    pub path: String,
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    name: String,
    path: String,
    mode: String,
    machine: String,
    paused: bool,
    work: Value,
    jobs: i64,
    open_flags: i64,
    proposed_decisions: i64,
    import: Option<String>,
}

pub(super) async fn projects(tx: &mut Tx<'_>) -> Api<(Value, Vec<(String, Known)>)> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT p.id,left(p.name,120) AS name,p.path,p.mode,
            CASE WHEN d.kind='local' THEN 'Local' ELSE left(d.name,64) END AS machine,s.paused,
            (SELECT jsonb_build_object('queued',count(*) FILTER (WHERE i.status='queued'),
                'running',count(*) FILTER (WHERE i.status='running'),
                'stopped',count(*) FILTER (WHERE i.status IN ('blocked','failed') AND i.question IS NULL),
                'questions',count(*) FILTER (WHERE i.question IS NOT NULL))
             FROM check_in i WHERE i.project_id=p.id AND i.owner_login=$1) AS work,
            (SELECT count(*) FROM background_jobs j WHERE j.project_id=p.id
               AND j.state IN ('queued','running')) AS jobs,
            (SELECT count(*) FROM flags f WHERE f.project_id=p.id AND NOT f.resolved) AS open_flags,
            (SELECT count(*) FROM decisions x WHERE x.project_id=p.id AND x.status='proposed') AS proposed_decisions,
            (SELECT CASE WHEN l.undone_at IS NULL THEN 'imported' ELSE 'undone' END FROM legacy_imports l
             WHERE l.project_id=p.id ORDER BY l.undone_at IS NULL DESC,l.imported_at DESC LIMIT 1) AS import
         FROM projects p JOIN members m ON m.project_id=p.id AND m.login=$1
         JOIN dev_machines d ON d.id=p.machine_id JOIN machine_maintenance s ON s.machine_id=p.machine_id
         ORDER BY p.created_at,p.id LIMIT 64",
    )
    .bind(LOCAL)
    .fetch_all(&mut **tx)
    .await?;
    let mut known = Vec::new();
    let mut list = Vec::new();
    for (i, row) in rows.into_iter().enumerate() {
        let handle = format!("p{}", i + 1);
        let mut data = json!({"project":handle,"name":row.name,"path":v1::shown(std::path::Path::new(&row.path)),
            "mode":row.mode,"machine":row.machine,"work":row.work});
        if row.paused {
            data["machine_paused"] = json!(true);
        }
        if row.jobs > 0 {
            data["work"]["background_jobs"] = json!(row.jobs);
        }
        if row.open_flags > 0 {
            data["open_flags"] = json!(row.open_flags);
        }
        if row.proposed_decisions > 0 {
            data["proposed_decisions"] = json!(row.proposed_decisions);
        }
        if let Some(state) = row.import {
            data["v1_import"] = json!(state);
        }
        list.push(data);
        known.push((
            handle,
            Known {
                id: row.id,
                name: row.name,
                path: row.path,
            },
        ));
    }
    Ok((json!({"projects":list}), known))
}

/// Facts from outside the database: sign-ins, remote access, this server's
/// version and update, and the same attention items the owner's bell shows.
pub(super) async fn outside(app: &App, picture: &mut Value, projects: &[(String, Known)]) {
    let accounts = crate::connections::accounts(app, LOCAL, true).await;
    let access = app.access();
    picture["connections"] = json!({
        "codex": accounts.map(|a| a.codex),
        "claude": accounts.map(|a| a.claude),
        "github": accounts.and_then(|a| a.github),
        "remote_access": if access.host.is_some() { "paired" } else { "off" },
    });
    picture["version"] = crate::server_update::picture(app).await;
    let items = crate::attention::items(app, LOCAL, true).await;
    let mut attention = Vec::new();
    for item in items.iter().take(24) {
        let mut value = serde_json::to_value(item).unwrap_or_default();
        if let Some(id) = value["project"].as_str() {
            value["project"] = json!(
                projects
                    .iter()
                    .find(|(_, p)| p.id.to_string() == id)
                    .map(|(handle, _)| handle.as_str())
            );
        }
        // Seconds left, not a timestamp to compare against a clock.
        if let Some(until) = value.as_object_mut().and_then(|o| o.remove("until")) {
            let left = until.as_i64().unwrap_or_default() - crate::attention::now();
            value["seconds_left"] = json!(left.max(0));
        }
        attention.push(value);
    }
    picture["attention"] = json!(attention);
}
