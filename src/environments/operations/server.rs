//! The server picture DevOps reads each step: what the owner already sees in
//! the app across projects, work, machines, test boxes, add-ons, connections
//! and updates. States, counts and the host's own words: no other member's
//! chat text or prompts, no secret values and no connection details.
use super::*;
use crate::{ApiError, bad};
use sha2::{Digest, Sha256};
use sqlx::FromRow;

/// A project DevOps may name by its handle this step.
#[derive(Clone)]
pub(super) struct Known {
    pub id: Uuid,
    pub name: String,
    pub path: String,
}

/// A tailnet device the host listed this step.
#[derive(Clone)]
pub(super) struct Device {
    pub name: String,
    pub address: String,
    pub platform: String,
    pub production: bool,
    pub registered: bool,
}

/// A piece of work the host listed this step.
#[derive(Clone)]
pub(super) struct Work {
    pub run: Uuid,
    pub own: bool,
    pub project: String,
}

/// An add-on component and the newer release the host listed, if any.
#[derive(Clone)]
pub(super) struct Addon {
    pub id: String,
    pub platform: String,
    pub name: String,
    pub newer: Option<String>,
    pub revision: i64,
}

/// Everything else a model may name this step, beside dev targets and
/// machine requests. Each handle means something only in this picture.
#[derive(Default)]
pub(super) struct Handles {
    pub projects: Vec<(String, Known)>,
    pub devices: Vec<(String, Device)>,
    pub work: Vec<(String, Work)>,
    pub addons: Vec<(String, Addon)>,
    /// Test box revisions by machine, as shown.
    pub boxes: Vec<(Uuid, i64)>,
    /// CLI update revisions by provider, as shown.
    pub cli: Vec<(String, String)>,
}

/// A handle for each item, from its record's id and not from its place, so it
/// names the same item while the list around it changes during a turn.
pub(super) fn handles(letter: char, ids: &[String]) -> Vec<String> {
    let keys: Vec<_> = (ids.iter())
        .map(|id| format!("{:x}", Sha256::digest(id)))
        .collect();
    (keys.iter().enumerate())
        .map(|(i, key)| {
            let others = || keys.iter().enumerate().filter(|(j, _)| *j != i);
            let taken = |n: &usize| others().any(|(_, other)| other.starts_with(&key[..*n]));
            let long = (SHORT..key.len()).find(|n| !taken(n));
            format!("{letter}{}", &key[..long.unwrap_or(key.len())])
        })
        .collect()
}

const SHORT: usize = 6;

/// The item a handle names, or that it is no longer there.
pub(super) fn named<'a, T>(list: &'a [(String, T)], handle: &str) -> Api<&'a T> {
    let found = list.iter().find(|(h, _)| h == handle);
    found.map(|(_, item)| item).ok_or_else(|| gone(handle))
}

pub(super) fn gone(handle: &str) -> ApiError {
    bad(&format!(
        "Nothing was done: {} is not in the inventory, it is gone. sc ops inventory shows what is there now.",
        json!(handle)
    ))
}

impl Handles {
    pub fn project(&self, handle: &str) -> Api<Known> {
        named(&self.projects, handle).cloned()
    }
    pub fn project_handle(&self, id: Uuid) -> Option<&str> {
        self.projects
            .iter()
            .find(|(_, p)| p.id == id)
            .map(|(h, _)| h.as_str())
    }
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
    flags: Vec<String>,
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
            ARRAY(SELECT left(f.title,100) FROM flags f WHERE f.project_id=p.id AND NOT f.resolved
                  ORDER BY array_position(ARRAY['high','medium','low'],f.priority),f.updated_at DESC,f.id LIMIT 5) AS flags,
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
    let ids: Vec<_> = rows.iter().map(|r| r.id.to_string()).collect();
    for (row, handle) in rows.into_iter().zip(handles('p', &ids)) {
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
            data["flag_titles"] = json!(row.flags);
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

#[derive(FromRow)]
struct WorkRow {
    id: Uuid,
    project: Uuid,
    project_name: String,
    owner: String,
    role: String,
    kind: String,
    status: String,
    progress: String,
    title: String,
    question: Option<String>,
    minutes: i64,
    held: Option<String>,
}

/// The latest turn of each project conversation that is queued, running,
/// waiting on a person or stopped this week, across the owner's projects.
/// Titles and questions only for the owner's own conversations; other
/// members appear as "a member", never by login.
pub(super) async fn work(
    tx: &mut Tx<'_>,
    run: Uuid,
    projects: &[(String, Known)],
) -> Api<(Value, Vec<(String, Work)>)> {
    let rows = sqlx::query_as::<_, WorkRow>(
        "WITH latest AS (
            SELECT DISTINCT ON (r.conversation_id) r.*,c.project_id AS project,c.owner_login AS owner,
                c.role,c.title
            FROM runs r JOIN conversations c ON c.id=r.conversation_id
            JOIN members me ON me.project_id=c.project_id AND me.login=$1
            WHERE c.project_id IS NOT NULL
            ORDER BY r.conversation_id,r.created_at DESC,r.id DESC
         )
         SELECT l.id,l.project,left(p.name,64) AS project_name,l.owner,
            -- Reviewed work shows the seat of the step it is running.
            coalesce((SELECT s.seat FROM runs s WHERE s.parent_run=l.id AND s.status='running'
                AND s.seat IS NOT NULL LIMIT 1),l.role) AS role,l.kind,l.status,
            left(coalesce(l.progress,''),200) AS progress,
            CASE WHEN l.owner=$1 THEN left(l.title,80) ELSE '' END AS title,
            CASE WHEN l.owner=$1 THEN left(l.question,300) END AS question,
            (extract(epoch FROM now()-coalesce(l.finished_at,l.started_at,l.created_at))/60)::bigint AS minutes,
            CASE WHEN l.status='queued' THEN l.held END AS held
         FROM latest l JOIN projects p ON p.id=l.project
         WHERE l.id<>$2 AND (l.status IN ('queued','running')
            OR (l.question IS NOT NULL AND NOT l.question_set_aside)
            OR (l.status IN ('blocked','failed') AND NOT l.cancel_requested
                AND l.finished_at>now()-interval '7 days'))
         ORDER BY (l.question IS NOT NULL AND NOT l.question_set_aside) DESC,
            l.status IN ('blocked','failed') DESC,l.status='running' DESC,l.created_at,l.id
         LIMIT 40",
    )
    .bind(LOCAL)
    .bind(run)
    .fetch_all(&mut **tx)
    .await?;
    let mut list = Vec::new();
    let ids: Vec<_> = rows.iter().map(|r| r.id.to_string()).collect();
    let mut known = Vec::new();
    for (row, handle) in rows.into_iter().zip(handles('w', &ids)) {
        let own = row.owner == LOCAL;
        let project = projects
            .iter()
            .find(|(_, p)| p.id == row.project)
            .map(|(h, _)| h.clone());
        let stopped = row.status == "blocked" || row.status == "failed";
        let mut data = json!({"work":handle,"project":project,"role":row.role,"kind":row.kind,
            "status":row.status,"by":if own {"you"} else {"a member"},"minutes":row.minutes});
        if !row.progress.is_empty() {
            crate::vault::detect::seen(
                crate::vault::detect::At::new("devops", crate::vault::detect::Direction::Host),
                &row.progress,
            );
            data["reason"] = json!(crate::vault::scrub::scrub_owned(row.progress));
        }
        if own && !row.title.is_empty() {
            data["title"] = json!(row.title);
        }
        if let Some(question) = row.question {
            crate::vault::detect::seen(
                crate::vault::detect::At::new("devops", crate::vault::detect::Direction::Host),
                &question,
            );
            data["question"] = json!(crate::vault::scrub::scrub_owned(question));
            data["waiting_on"] = json!("you");
        } else if stopped {
            data["waiting_on"] = json!(if own { "you" } else { "its member" });
        }
        // Several turns run at once: a queued turn says what it waits for.
        if let Some(held) = row.held {
            data["waiting_for"] = json!(held);
        }
        list.push(data);
        known.push((
            handle,
            Work {
                run: row.id,
                own,
                project: row.project_name,
            },
        ));
    }
    Ok((json!(list), known))
}

/// Each test box, named by its machine's target handle.
pub(super) async fn boxes(
    tx: &mut Tx<'_>,
    targets: &[(Uuid, String)],
    projects: &[(String, Known)],
) -> Api<(Value, Vec<(Uuid, i64)>)> {
    type BoxRow = (
        Uuid,
        String,
        String,
        Option<String>,
        i64,
        bool,
        Option<String>,
        Option<Uuid>,
        Option<String>,
        i64,
        i64,
        Option<String>,
        Option<i64>,
    );
    let rows = sqlx::query_as::<_, BoxRow>(
        "SELECT b.machine_id,b.reset,
            CASE WHEN NOT b.live THEN 'unverified'
                 WHEN NOT b.online AND b.reset='rolling' AND b.state='idle' THEN 'offline'
                 ELSE b.state END,b.power,b.revision,s.paused,l.phase,l.project_id,l.role,
            coalesce(greatest(0,ceil(extract(epoch FROM l.until-now())/60)),0)::bigint,
            (SELECT count(*) FROM box_matches q WHERE q.machine_id=b.machine_id),b.look->>'reason',
            (SELECT (extract(epoch FROM now()-f.os_checked_at)/3600)::bigint FROM box_images f
             WHERE f.machine_id=b.machine_id AND f.kind='fresh' AND f.state='current' AND f.project_id IS NULL)
         FROM test_boxes b JOIN machine_maintenance s ON s.machine_id=b.machine_id
         LEFT JOIN box_leases l ON l.machine_id=b.machine_id ORDER BY b.machine_id LIMIT 24",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut list = Vec::new();
    let mut revisions = Vec::new();
    for r in rows {
        let Some((_, handle)) = targets.iter().find(|(id, _)| *id == r.0) else {
            continue;
        };
        let state = if r.6.is_some() {
            "in_use"
        } else if r.2 != "idle" {
            &r.2
        } else if r.5 {
            "paused"
        } else {
            "idle"
        };
        let mut data = json!({"target":handle,"mode":r.1,"state":state});
        if r.1 == "snapshots" {
            data["power"] = json!(r.3.as_deref().unwrap_or("unknown"));
            data["image_age_hours"] = json!(r.12);
        }
        if r.6.is_some() {
            let project = r.7.and_then(|id| {
                projects
                    .iter()
                    .find(|(_, p)| p.id == id)
                    .map(|(h, _)| h.clone())
            });
            data["holder"] = json!({"project":project,"role":r.8,"minutes_left":r.9});
        }
        if r.10 > 0 {
            data["waiting"] = json!(r.10);
        }
        if let Some(reason) = r.11 {
            data["look"] = json!(reason);
        }
        list.push(data);
        revisions.push((r.0, r.4));
    }
    Ok((json!(list), revisions))
}

/// Facts from outside the database: sign-ins, remote access, this server's
/// version and update, what needs attention, tailnet devices, add-ons and,
/// on a request sent on the server itself, CLI updates.
pub(super) async fn outside(
    app: &App,
    picture: &mut Value,
    handles: &mut Handles,
    addresses: &[String],
) {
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
                handles
                    .projects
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
    // Open escalations and requests project admins sent DevOps, by project
    // handle: DevOps answers on the thread, or bridges two projects.
    let open = sqlx::query_as::<_, (Uuid, Uuid, String, String, i32, i64)>(
        "SELECT m.thread_id,m.from_project,m.kind,m.body,m.hops,
                extract(epoch FROM now()-m.created_at)::bigint
         FROM role_messages m
         WHERE m.to_role='OPS' AND m.to_project IS NULL AND m.wake AND m.created_at>now()-interval '7 days'
           AND NOT EXISTS (SELECT 1 FROM role_messages r
                           WHERE r.thread_id=m.thread_id AND r.from_role='OPS' AND r.created_at>m.created_at)
         ORDER BY m.created_at DESC LIMIT 12",
    )
    .fetch_all(&app.db)
    .await
    .unwrap_or_default();
    let open: Vec<Value> = open
        .into_iter()
        .map(|(thread, project, kind, body, hops, age)| {
            let handle = handles
                .projects
                .iter()
                .find(|(_, p)| p.id == project)
                .map(|(handle, _)| handle.as_str());
            json!({"thread":thread,"from":"ADM","project":handle,"kind":kind,"hops":hops,
            "minutes_ago":age / 60,"body":crate::vault::detect::scrub_owned(
                crate::vault::detect::At::new("devops", crate::vault::detect::Direction::Host),
                body
            )})
        })
        .collect();
    if !open.is_empty() {
        picture["open_messages"] = json!(open);
    }
    picture["devices"] = match crate::runner::boxes::status().await {
        Ok(status) if status["BackendState"] == "Running" => {
            let mut list = Vec::new();
            let mut devices = crate::runner::dev::tagged_devices(&status);
            devices.truncate(32);
            let ids: Vec<_> = devices.iter().map(|d| d["address"].to_string()).collect();
            for (d, handle) in devices.into_iter().zip(self::handles('d', &ids)) {
                let address = d["address"].as_str().unwrap_or_default().to_owned();
                let device = Device {
                    name: d["name"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(64)
                        .collect(),
                    registered: addresses.iter().any(|a| a.eq_ignore_ascii_case(&address)),
                    address,
                    platform: d["platform"].as_str().unwrap_or_default().to_owned(),
                    production: d["role"] == "prod",
                };
                list.push(
                    json!({"device":handle,"name":device.name,"platform":device.platform,
                    "online":d["online"],"role":if device.production {"production"} else {"test"},
                    "registered":device.registered}),
                );
                handles.devices.push((handle, device));
            }
            json!(list)
        }
        _ => json!("Tailscale is not running on the server."),
    };
    if let Ok(pins) = crate::components::pins(app).await {
        let mut list = Vec::new();
        let ids: Vec<_> = pins
            .iter()
            .map(|p| format!("{} {}", p["id"], p["platform"]))
            .collect();
        for (pin, handle) in pins.into_iter().zip(self::handles('a', &ids)) {
            let mut data = json!({"addon":handle,"name":pin["name"],"platform":pin["platform"],
                "pinned":pin["pinned"]});
            if !pin["newer"].is_null() {
                data["newer"] = pin["newer"].clone();
            }
            if !pin["problem"].is_null() {
                data["problem"] = pin["problem"].clone();
            }
            list.push(data);
            handles.addons.push((
                handle,
                Addon {
                    id: pin["id"].as_str().unwrap_or_default().to_owned(),
                    platform: pin["platform"].as_str().unwrap_or_default().to_owned(),
                    name: pin["name"].as_str().unwrap_or_default().to_owned(),
                    newer: pin["newer"].as_str().map(str::to_owned),
                    revision: pin["revision"].as_i64().unwrap_or_default(),
                },
            ));
        }
        picture["addons"] = json!(list);
    }
    picture["cli_updates"] = {
        match crate::harness_updates::summary(app).await {
            Ok(summary) => {
                let mut list = Vec::new();
                for p in summary.0["providers"].as_array().into_iter().flatten() {
                    let cli = p["provider"].as_str().unwrap_or_default().to_owned();
                    let mut data = json!({"cli":cli,"state":p["state"],"version":p["version"],
                        "can_update":p["eligible"],"blocked":p["blocked"]});
                    if !p["reason"].is_null() {
                        data["reason"] = p["reason"].clone();
                    }
                    if !p["detail"].is_null() {
                        data["detail"] = p["detail"].clone();
                    }
                    list.push(data);
                    handles
                        .cli
                        .push((cli, p["revision"].as_str().unwrap_or_default().to_owned()));
                }
                json!({"busy":summary.0["busy"],"clis":list})
            }
            Err(_) => json!("CLI updates could not be read."),
        }
    };
}
