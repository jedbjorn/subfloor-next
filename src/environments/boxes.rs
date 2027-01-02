//! Test boxes: tailnet machines agents install onto and test on. The live
//! Tailscale test tag designates the shared pool. The host checks out each box,
//! runs commands through its approved connection and resets snapshot boxes.
//! Agents work with box names. Connection credentials stay with the host.
pub(crate) mod exclusion;
#[cfg(test)]
mod handoff_tests;
mod images;
pub(crate) mod inventory;
pub(crate) mod lease;
pub(crate) mod manage;
#[cfg(test)]
mod managed_tests;
#[cfg(test)]
mod paired_tests;
pub(crate) mod power;
mod queue;
pub(crate) mod release;
pub(crate) mod repair;
pub(super) mod rules;
pub(super) mod snapshot;
pub(crate) mod vm_snapshots;
pub(crate) mod upkeep;

pub(crate) use lease::{clear, driver, heartbeat};
use rules::{Viewer, may_take};

use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    conflict, denied,
    runner::boxes::{self as transport, Outcome, Target},
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(test)]
use std::time::Duration;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/machines/{machine}/test-box", post(register))
        .route(
            "/api/machines/{machine}/test-box/release",
            post(force_release),
        )
        .route("/api/machines/{machine}/test-box/recheck", post(recheck))
        .route("/api/machines/{machine}/test-box/upkeep", post(maintain))
        .route("/api/machines/{machine}/test-box/reset", post(reset))
        .route("/api/machines/{machine}/test-box/previous", post(previous))
        .route("/api/machines/{machine}/test-box/vms", get(vms))
        .route("/api/machines/{machine}/test-box/vm", post(set_vm))
        .route("/api/machines/{machine}/test-box/snapshots", get(snapshots))
}

#[derive(sqlx::FromRow)]
struct Row {
    machine_id: Uuid,
    name: String,
    platform: String,
    capabilities: Vec<String>,
    hardware: Option<Value>,
    desktop_ready: Option<bool>,
    missing: Vec<String>,
    live: bool,
    online: bool,
    sleep_note: Option<String>,
    last_seen: Option<i64>,
    reset: String,
    account: String,
    state: String,
    look: Option<Value>,
    upkeep: Option<String>,
    /// A host repair or an existing cleanup turn owns the finding.
    in_hand: bool,
    cleanup_status: Option<String>,
    first_login: bool,
    cleanup: Option<Value>,
    paused: bool,
    revision: i64,
    phase: Option<String>,
    holder_project: Option<Uuid>,
    project_name: String,
    role: String,
    title: String,
    login: String,
    why: String,
    since: i64,
    run_id: Option<Uuid>,
    waiting: i64,
    domain: Option<String>,
    disk_allocated: Option<i64>,
    power: Option<String>,
    fresh_gen: Option<i32>,
    fresh_since: Option<i64>,
    recovery: Option<String>,
    previous: bool,
    /// The current Ready images: {project, name, gen, since}.
    ready: Value,
}

async fn rows<'a>(db: impl sqlx::PgExecutor<'a>, owner: bool) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as::<_, Row>(
        "SELECT b.machine_id,m.name,m.platform,facts.features AS capabilities,facts.hardware,d.ready AS desktop_ready,m.live,m.online,b.reset,b.account,b.state,b.look,b.cleanup,m.paused,b.revision,
            CASE WHEN m.live AND NOT m.online AND m.platform IN ('windows','macos')
                THEN box_sleep_note(b.last_seen,b.domain IS NOT NULL) END AS sleep_note,
            extract(epoch FROM b.last_seen)::bigint AS last_seen,
            coalesce(box_in_hand(b.look,m.paused),false) AS in_hand,b.upkeep,old.status AS cleanup_status,
            $1 AND NOT m.paused AND EXISTS(SELECT FROM box_first_login i WHERE i.machine_id=b.machine_id) AS first_login,
            ARRAY(SELECT tool FROM box_capability_blocks g WHERE $1 AND g.machine_id=b.machine_id ORDER BY tool) AS missing,
            l.phase,l.project_id AS holder_project,coalesce(p.name,'') AS project_name,
            coalesce(l.role,'') AS role,coalesce(c.title,'') AS title,coalesce(l.login,'') AS login,
            coalesce(l.why,'') AS why,
            coalesce(extract(epoch FROM l.taken_at),0)::bigint AS since,
            l.run_id,(SELECT count(*) FROM box_matches q WHERE q.machine_id=b.machine_id) AS waiting,
            b.domain,b.disk_allocated,b.power,f.gen AS fresh_gen,extract(epoch FROM f.os_checked_at)::bigint AS fresh_since,
            (SELECT i.snapshot FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='recovery') AS recovery,
            EXISTS(SELECT FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='fresh' AND i.state='previous') AS previous,
            (SELECT coalesce(jsonb_agg(jsonb_build_object('project',i.project_id,'name',o.name,'gen',i.gen,
                'since',extract(epoch FROM i.created_at)::bigint) ORDER BY lower(o.name),i.id),'[]')
             FROM box_current_ready i JOIN projects o ON o.id=i.project_id
             WHERE i.machine_id=b.machine_id) AS ready
         FROM test_boxes b
         LEFT JOIN LATERAL (
            SELECT gen,os_checked_at FROM box_images i WHERE i.machine_id=b.machine_id
                AND i.kind IN ('fresh','recovery') AND i.state='current' AND i.project_id IS NULL
            ORDER BY (i.kind='fresh') DESC LIMIT 1
         ) f ON true JOIN box_pool m ON m.machine_id=b.machine_id
         JOIN box_features facts ON facts.machine_id=b.machine_id
         LEFT JOIN box_desktop_proofs d ON d.machine_id=b.machine_id
         JOIN machine_maintenance s ON s.machine_id=b.machine_id
         LEFT JOIN runs old ON old.id=(b.look->>'devops')::uuid
         LEFT JOIN box_leases l ON l.machine_id=b.machine_id LEFT JOIN projects p ON p.id=l.project_id
         LEFT JOIN runs r ON r.id=l.run_id LEFT JOIN conversations c ON c.id=r.conversation_id
         WHERE b.retired_at IS NULL AND ($1 OR m.live)
         ORDER BY lower(m.name),b.machine_id",
    )
    .bind(owner)
    .fetch_all(db)
    .await
}

fn view(row: &Row, viewer: Viewer) -> Value {
    let holder = row.phase.as_ref().map(|_| {
        rules::holder(
            viewer,
            &rules::Holder {
                project: row.holder_project,
                project_name: &row.project_name,
                role: &row.role,
                title: &row.title,
                login: &row.login,
                why: &row.why,
                since: row.since,
            },
        )
    });
    let state = if holder.is_some() {
        "in_use"
    } else if row.state == "needs_look" && row.reset == "snapshots" {
        "needs_look"
    } else if row.paused {
        "paused"
    } else if !row.live
        || (!row.online && row.reset == "rolling" && row.power.as_deref() != Some("off"))
    {
        // A VM the server shut down is ready for its next loan.
        "offline"
    } else {
        "idle"
    };
    let owner = matches!(viewer, Viewer::Owner);
    // Members learn that the box needs a look, not what was found on it.
    let look = row.look.as_ref().filter(|_| row.reset == "snapshots").map(|look| {
        if owner {
            look.clone()
        } else {
            json!({"reason":look["reason"]})
        }
    });
    let mut out = json!({"mode":row.reset,"state":state,"holder":holder,"waiting":row.waiting,
        "platform":row.platform,"hardware":row.hardware,"capabilities":row.capabilities,"live":row.live,"look":look,"revision":row.revision});
    if let Some(note) = &row.sleep_note {
        out["sleep_note"] = json!(note);
        out["last_seen"] = json!(row.last_seen);
        out["sleep_linked"] = json!(row.domain.is_some());
    }
    if row.platform == "windows" {
        out["desktop_ready"] = json!(row.desktop_ready);
    }
    if state == "needs_look" && row.in_hand {
        out["devops"] = json!(true);
        // A pre-upgrade cleanup may still be queued or waiting for a
        // timed retry. Share only its state, never its job or contents.
        if let Some(status) = &row.cleanup_status {
            out["cleanup_status"] = json!(status);
        }
    }
    if row.domain.is_some() {
        out["disk_allocated"] = json!(row.disk_allocated);
        out["power"] = json!(row.power.as_deref().unwrap_or("unknown"));
    }
    if row.reset == "snapshots" {
        let mut images = vec![json!({"kind":"fresh","gen":row.fresh_gen,"since":row.fresh_since})];
        for ready in row.ready.as_array().into_iter().flatten() {
            let theirs = matches!(viewer, Viewer::Project(p) if ready["project"] == p.to_string());
            if owner || theirs {
                let mut image = json!({"kind":"ready","gen":ready["gen"],"since":ready["since"]});
                if owner {
                    image["project"] = ready["name"].clone();
                }
                images.push(image);
            }
        }
        out["images"] = json!(images);
    }
    if owner {
        if row.first_login {
            out["first_login"] = json!(true);
        }
        if let Some(task) = &row.upkeep {
            out["upkeep"] = json!(task);
        }
        if !row.missing.is_empty() {
            out["missing"] = json!(row.missing);
        }
        out["cleanup"] = json!(row.cleanup);
        out["account"] = json!(row.account);
        if let Some(domain) = &row.domain {
            out["vm"] = json!(domain);
            out["recovery"] = json!(row.recovery);
            out["previous"] = json!(row.previous);
        }
    }
    out
}

/// Project the same redacted inventory onto both the dev targets and pool.
/// A loan can change hands between two calls to rows().
pub(super) fn annotate(machines: &mut Value, inventory: &[Value]) {
    let by_id: std::collections::HashMap<_, _> = inventory
        .iter()
        .filter_map(|m| Some((m["id"].as_str()?, &m["box"])))
        .collect();
    for machine in machines.as_array_mut().into_iter().flatten() {
        if let Some(id) = machine["id"].as_str()
            && let Some(&block) = by_id.get(id)
        {
            machine["box"] = block.clone();
        }
    }
}

async fn visible(app: &App, viewer: Viewer) -> sqlx::Result<Vec<Value>> {
    Ok(rows(&app.db, matches!(viewer, Viewer::Owner))
        .await?
        .iter()
        .map(|row| {
            json!({
                "id":row.machine_id, "name":row.name, "platform":row.platform,
                "box":view(row, viewer)
            })
        })
        .collect())
}

pub(super) async fn annotate_owner(app: &App, machines: &mut Value) -> sqlx::Result<()> {
    annotate(machines, &visible(app, Viewer::Owner).await?);
    Ok(())
}

pub(super) async fn pool(app: &App, project: Uuid) -> sqlx::Result<Vec<Value>> {
    visible(app, Viewer::Project(project)).await
}

/// One owner attention item per box that needs a look: why, nothing else.
/// A pending host repair or an active legacy cleanup turn owns its finding.
pub async fn looks(app: &App) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT CASE WHEN b.state='idle' THEN 'capability' ELSE coalesce(b.look->>'reason','changes') END
         FROM test_boxes b
         JOIN machine_maintenance s ON s.machine_id=b.machine_id
         WHERE b.live AND b.reset='snapshots' AND ((b.state='needs_look' AND NOT box_in_hand(b.look,s.paused))
            OR EXISTS(SELECT FROM box_capability_blocks g WHERE g.machine_id=b.machine_id))
         ORDER BY b.machine_id",
    )
    .fetch_all(&app.db)
    .await
}

// ---------- Owner actions ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    revision: i64,
    #[serde(default = "rolling")]
    reset: String,
    #[serde(default = "account")]
    account: String,
    #[serde(default)]
    remove: bool,
    /// Snapshot mode: a VM and a snapshot picked from the live lists.
    #[serde(default)]
    vm: Option<String>,
    #[serde(default)]
    snapshot: Option<String>,
}
fn rolling() -> String {
    "rolling".into()
}
fn account() -> String {
    "sf-test".into()
}

async fn register(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(reg): Json<Registration>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let notes = if reg.remove {
        manage::retire(&app, id, reg.revision).await?;
        Vec::new()
    } else {
        manage::register(
            &app,
            id,
            reg.revision,
            manage::Registration {
                reset: reg.reset,
                account: reg.account,
                vm: reg.vm,
                snapshot: reg.snapshot,
            },
        )
        .await?
    };
    let mut reply = json!({"ok":true});
    if !notes.is_empty() {
        reply["notes"] = json!(notes);
    }
    Ok(Json(reply))
}

async fn force_release(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    manage::release(&app, id).await?;
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upkeep {
    revision: i64,
    task: upkeep::Task,
}

async fn maintain(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Upkeep>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    upkeep::schedule(&app, id, edit.revision, edit.task).await?;
    Ok(Json(json!({"ok":true})))
}

/// Check the actual guest again after a repair, without starting a chat
/// or accepting a different baseline. Detailed findings stay on its card.
async fn recheck(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Accept>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let remaining = manage::recheck(&app, id, edit.revision, None).await?;
    Ok(Json(json!({"ok":remaining.is_empty()})))
}

/// The owner's choice for a snapshot box that needs a look: reset it to its
/// Fresh image now. This is the owner asking, not the host retrying.
async fn reset(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Accept>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    manage::reset(&app, id, edit.revision, &["needs_look"]).await?;
    Ok(Json(json!({"ok":true})))
}

/// Go back to the Fresh image before the current one.
async fn previous(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Accept>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    manage::previous(&app, id, edit.revision).await?;
    Ok(Json(json!({"ok":true})))
}

/// The VMs on this server, for the owner's registration form.
async fn vms(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    known_machine(&app, id).await?;
    let provider = transport::hypervisor::Provider::for_box(crate::environments::HERE)
        .ok_or_else(|| conflict(snapshot::NO_VMS))?;
    Ok(Json(json!({"vms": snapshot::domains(&provider).await?})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VmChoice {
    /// The VM this machine is. Empty takes the choice back.
    vm: String,
}

async fn set_vm(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(choice): Json<VmChoice>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    power::choose(&app, id, &choice.vm, false).await?;
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
struct VmQuery {
    vm: String,
}

/// The snapshots of one listed VM that a box can adopt.
async fn snapshots(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Query(query): Query<VmQuery>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    known_machine(&app, id).await?;
    let provider = transport::hypervisor::Provider::for_box(crate::environments::HERE)
        .ok_or_else(|| conflict(snapshot::NO_VMS))?;
    let domain = snapshot::picked_domain(&provider, &query.vm).await?;
    Ok(Json(
        json!({"snapshots": snapshot::adoptable(&provider, &domain).await?}),
    ))
}

async fn known_machine(app: &App, id: Uuid) -> Api<()> {
    let kind = sqlx::query_scalar::<_, String>("SELECT kind FROM dev_machines WHERE id=$1")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(crate::missing)?;
    if kind != "tailscale" {
        return Err(bad("Only tagged Tailscale devices can be test boxes."));
    }
    Ok(())
}

// ---------- The agent's `sc box` requests ----------

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
pub enum Request {
    #[serde(rename = "box_list")]
    List,
    #[serde(rename = "box_take")]
    Take {
        #[serde(default)]
        name: Option<String>,
        /// fresh or ready; a snapshot box starts from the project's Ready
        /// image when there is one.
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        platform: Option<String>,
        #[serde(default)]
        capabilities: Vec<String>,
        why: String,
        request_key: Uuid,
    },
    #[serde(rename = "box_cancel")]
    Cancel { request_key: Uuid },
    #[serde(rename = "box_put")]
    Put,
    #[serde(rename = "box_release")]
    Release,
}

/// The run behind one mailbox. Resolved by the host, never sent by the agent.
#[derive(Clone)]
pub struct Caller {
    pub app: App,
    pub run: Uuid,
    pub conversation: Uuid,
    pub project: Uuid,
    pub login: String,
}

fn line(text: &str, limit: usize, message: &'static str) -> Api<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > limit || text.chars().any(char::is_control) {
        return Err(bad(message));
    }
    Ok(text.to_owned())
}

impl Caller {
    /// The run's role, kind and checkout, if it is still running. An Ask
    /// looks at the project's own.
    async fn facts(&self) -> Api<(String, String, String)> {
        let row = sqlx::query_as::<_, (String, String, bool, String)>(
            "SELECT c.role,r.kind,r.status='running' AND NOT r.cancel_requested,
                    coalesce(CASE WHEN r.worktree='' THEN p.path ELSE r.worktree END,'')
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             LEFT JOIN projects p ON p.id=c.project_id
             WHERE r.id=$1 AND c.id=$2 AND c.project_id IS NOT DISTINCT FROM nullif($3,'00000000-0000-0000-0000-000000000000'::uuid)
               AND c.owner_login=$4 AND box_authorized(c.project_id,c.owner_login,c.role,r.id,NULL,NULL,NULL,false)",
        )
        .bind(self.run)
        .bind(self.conversation)
        .bind(self.project)
        .bind(&self.login)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(denied)?;
        if !row.2 {
            return Err(conflict("This run has ended."));
        }
        Ok((row.0, row.1, row.3))
    }

    pub async fn handle(&self, request: Request) -> Api<Value> {
        self.handle_on(request, None).await
    }

    pub(crate) async fn handle_on(&self, request: Request, name: Option<&str>) -> Api<Value> {
        let (role, kind, worktree) = self.facts().await?;
        let machine = if let Some(name) = name {
            match self.selected_recent(Some(name)).await {
                Ok(machine) => Some(machine),
                Err(_) if matches!(request, Request::Release) => return self.withdraw_waiting(Some(name)).await,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        if !matches!(request, Request::List) && !may_take(&role, &kind) {
            return Err(denied_box());
        }
        match request {
            Request::List => self.list().await,
            Request::Take {
                name,
                image,
                platform,
                capabilities,
                why,
                request_key,
            } => {
                self.take(
                    name,
                    image,
                    (platform, capabilities),
                    why,
                    request_key,
                )
                .await
            }
            Request::Cancel { request_key } => self.cancel(request_key).await,
            Request::Put => self.put(&worktree, machine).await,
            Request::Release => match self.selected_recent(name).await {
                Ok(machine) => self.release_on(Some(machine)).await,
                Err(_) => self.withdraw_waiting(name).await,
            },
        }
    }

    async fn list(&self) -> Api<Value> {
        let rows = rows(&self.app.db, false).await?;
        let boxes: Vec<_> = rows
            .iter()
            .map(|row| {
                let mut v = view(row, Viewer::Project(self.project));
                v["name"] = json!(row.name);
                v["mine"] = json!(row.run_id == Some(self.run));
                v.as_object_mut().map(|o| o.remove("look"));
                v
            })
            .collect();
        Ok(json!({"boxes":boxes}))
    }

    async fn held(&self, machine: Uuid) -> Api<Value> {
        type Held = (
            String,
            i64,
            Option<Value>,
            String,
            Option<i64>,
            Option<Value>,
            Option<String>,
            bool,
            Option<Value>,
        );
        let (name, since, residue, mode, age, layer, image, behind, saved) = sqlx::query_as::<_, Held>(
            "SELECT m.name,extract(epoch FROM l.taken_at)::bigint,
                CASE WHEN b.reset='snapshots' THEN l.residue END,b.reset,
                (SELECT extract(epoch FROM now()-i.os_checked_at)::bigint FROM box_images i
                 WHERE i.machine_id=l.machine_id AND i.kind IN ('fresh','recovery') AND i.gen=l.base_gen
                 ORDER BY (i.kind='fresh') DESC LIMIT 1),l.pack_layer,l.image,
                coalesce(l.base_gen<(SELECT i.gen FROM box_images i
                    WHERE i.machine_id=l.machine_id AND i.kind='fresh' AND i.state='current'),false),l.saved
             FROM box_leases l JOIN dev_machines m ON m.id=l.machine_id JOIN test_boxes b ON b.machine_id=l.machine_id
             WHERE l.machine_id=$1 AND l.run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_one(&self.app.db)
        .await?;
        let mut reply = if mode == "snapshots" {
            let ready = image.as_deref() == Some("ready");
            let hours = age.map(|s| s / 3600);
            json!({"state":"held","box":name,"since":since,"mode":"snapshots",
                "image":if ready { "ready" } else { "fresh" },"image_age_hours":hours,
                "notes":images::notes(ready, hours, ready && behind),"saved":saved})
        } else {
            json!({"state":"held","box":name,"since":since,"mode":"rolling",
                "notes":["Install or update what your work needs. Bring results back to the project before releasing the box."]})
        };
        if let Some(layer) = layer {
            use crate::components::browser;
            if let Some(version) = layer["browser"].as_str() {
                reply["browser"] = json!(version);
                reply["notes"]
                    .as_array_mut()
                    .expect("notes")
                    .push(json!(browser::BOX_READY));
            }
            // Only the host's own sentences reach the agent.
            let note = layer["note"].as_str().and_then(|n| {
                [
                    browser::NOT_IN_BUILD,
                    browser::BOX_FAILED,
                    browser::LIBRARIES,
                ]
                .into_iter()
                .find(|known| *known == n)
            });
            if let Some(note) = note {
                reply["notes"]
                    .as_array_mut()
                    .expect("notes")
                    .push(json!(note));
            }
        }
        if let Some(changes) = residue {
            reply["changes"] = changes;
        }
        Ok(reply)
    }

    pub(super) async fn selected_recent(&self, name: Option<&str>) -> Api<Uuid> {
        sqlx::query_scalar(
            "SELECT l.machine_id FROM box_leases l JOIN dev_machines d ON d.id=l.machine_id
             WHERE l.run_id=$1 AND ($2::text IS NULL OR lower(d.name)=lower($2))
               AND l.phase = 'held' ORDER BY l.taken_at DESC,l.id LIMIT 1",
        )
        .bind(self.run)
        .bind(name)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This turn does not hold that box."))
    }

    /// Don't let a release clean and reuse the account while a command or
    /// transfer can still write to it. Recheck the lease under this guard.
    async fn using(&self, selected: Option<Uuid>) -> Api<(tokio::sync::OwnedRwLockReadGuard<()>, Uuid, Target)> {
        let (machine, id): (Uuid, Uuid) =
            sqlx::query_as("SELECT machine_id,id FROM box_leases WHERE run_id=$1 AND ($2::uuid IS NULL OR machine_id=$2) AND phase = 'held' ORDER BY taken_at DESC,id LIMIT 1")
                .bind(self.run)
                .bind(selected)
                .fetch_optional(&self.app.db)
                .await?
                .ok_or_else(|| conflict("This run has no test box checked out."))?;
        let guard = lease::using(machine).await;
        let (held, target) = self.lease(Some(id), Some(machine)).await?;
        if held != machine {
            return Err(conflict("This run has another test box checked out."));
        }
        Ok((guard, machine, target))
    }

    /// The lease this run holds and can work in, with its target.
    #[cfg(test)]
    async fn holding(&self) -> Api<(Uuid, Target)> {
        self.lease(None, None).await
    }

    async fn holding_on(&self, machine: Uuid) -> Api<(Uuid, Target)> {
        self.lease(None, Some(machine)).await
    }

    async fn lease(&self, id: Option<Uuid>, machine: Option<Uuid>) -> Api<(Uuid, Target)> {
        let row = sqlx::query_as::<_, (Uuid, String, String, Option<String>)>(&format!(
            "SELECT x.machine_id,b.account,m.address,b.peer_id
             FROM box_leases x JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=x.machine_id
             JOIN box_pool s ON s.machine_id=b.machine_id
             WHERE x.run_id=$1 AND ($2::uuid IS NULL OR x.id=$2) AND x.phase = 'held' AND x.heartbeat_until>now() AND NOT s.paused AND b.live AND (b.state='idle' OR b.reset='rolling')
               AND ($3::uuid IS NULL OR x.machine_id=$3) AND {} ORDER BY x.taken_at DESC,x.id LIMIT 1",lease::LIVE
        ))
        .bind(self.run)
        .bind(id)
        .bind(machine)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run has no test box checked out."))?;
        let status = transport::status()
            .await
            .map_err(|_| conflict(transport::STATUS_FAILED))?;
        let target = Target {
            account: row.1,
            address: row.2,
            peer_id: row.3,
        };
        if !transport::authorize(&status, &target).map_err(conflict)? {
            return Err(conflict("The test box is offline."));
        }
        Ok((row.0, target))
    }

    /// The held box as the machine tools reach it, with what `layer` adds.
    pub(super) async fn connection(&self, machine: Uuid) -> Api<(Target, String)> {
        self.facts().await?;
        let (held, target) = self.holding_on(machine).await?;
        if held != machine {
            return Err(conflict("This run has another test box checked out."));
        }
        let prefix = self.layer(machine, &target, false).await?;
        self.facts().await?;
        self.holding_on(machine).await?;
        Ok((target, prefix))
    }

    /// A command went on after the host last heard of it.
    pub(super) async fn unseen(&self, machine: Uuid) {
        if let Err(e) = self.uncertain(machine, "uncertain").await {
            eprintln!("Could not record a test box event: {}", e.1);
        }
    }

    /// The variables the host writes before the agent's words: the pack
    /// layer's, and where the project's test files are.
    async fn layer(&self, machine: Uuid, target: &Target, require_files: bool) -> Api<String> {
        let tests = if self.project.is_nil() {
            String::new()
        } else {
            match self.test_files(machine, target).await {
                Ok(prefix) => prefix,
                Err(error) if require_files => return Err(error),
                Err(_) => "echo 'SF_TEST_FILES is not set. The host could not stage project test files.' >&2\n".into(),
            }
        };
        let (layer, rolling) = sqlx::query_as::<_, (Option<Value>, bool)>(
            "SELECT pack_layer,b.reset='rolling' FROM box_leases JOIN test_boxes b USING(machine_id)
             WHERE machine_id=$1 AND run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run no longer has the test box checked out."))?;
        let browser = layer
            .as_ref()
            .and_then(|l| {
                let version = l["browser"]
                    .as_str()
                    .and_then(crate::components::catalog::Version::parse)?;
                let chrome = l["chrome"].as_str()?;
                Some(crate::components::browser::box_env(version, chrome))
            })
            .unwrap_or_default();
        let cwd = if rolling { transport::ROLLING_CWD } else { "" };
        Ok(format!("{}{cwd}{browser}{tests}", transport::SCRATCH))
    }

    /// The box gets the test files before the command runs, or the command
    /// does not run and says why. Nothing for a project without them.
    async fn test_files(&self, machine: Uuid, target: &Target) -> Api<String> {
        let (_, _, worktree) = self.facts().await?;
        let given = crate::test_files::to_box(
            machine,
            target,
            &crate::test_files::Project::of(&self.app, self.project),
            std::path::Path::new(&worktree),
            "HEAD",
            Some(self.run),
        )
        .await
        .map_err(|e| {
            eprintln!("Test files for a test box: {e:#}");
            conflict(&e.to_string())
        })?;
        Ok(given.map_or_else(String::new, |path| {
            format!("export {}=\"{path}\"; ", crate::test_files::VARIABLE)
        }))
    }

    async fn uncertain(&self, machine: Uuid, kind: &str) -> Api<()> {
        sqlx::query("UPDATE box_leases SET uncertain=true WHERE machine_id=$1 AND run_id=$2")
            .bind(machine)
            .bind(self.run)
            .execute(&self.app.db)
            .await?;
        lease::event(&self.app, machine, kind, None, Some(self.run), json!({})).await;
        Ok(())
    }

    async fn record(&self, machine: Uuid, command: &str) -> sqlx::Result<i64> {
        let name = sqlx::query_scalar::<_, String>("SELECT name FROM dev_machines WHERE id=$1")
            .bind(machine)
            .fetch_one(&self.app.db)
            .await?;
        super::broker::record(&self.app, self.run, machine, &name, command).await
    }

    async fn receipt(&self, record: i64, outcome: Option<&Outcome>) {
        let (state, code) = match outcome {
            Some(Outcome::Exited(code)) => ("exited", Some(*code)),
            Some(Outcome::NotStarted(_)) => ("refused", None),
            Some(Outcome::TimedOut) => ("stopped", None),
            Some(Outcome::Uncertain) | None => ("lost", None),
        };
        super::broker::finish(&self.app, record, state, code).await;
    }

    async fn put(&self, worktree: &str, selected: Option<Uuid>) -> Api<Value> {
        let (machine, _) = self.lease(None, selected).await?;
        let _sending = lease::sending(machine).await;
        let (_using, _, target) = self.using(Some(machine)).await?;
        let scratch = self.app.cfg.state.join("runner-scratch");
        // A release's live drive gets the release, not this chat's checkout.
        let built = crate::releases::drive::payload(&self.app, self.run).await?;
        let record = self.record(machine, "Send checkout").await?;
        let put = async {
            let device = sqlx::query_as::<_, crate::runner::dev::Machine>(
                "SELECT * FROM dev_machines WHERE id=$1",
            ).bind(machine).fetch_one(&self.app.db).await?;
            let bundle = match &built {
                Some(built) => transport::pack(&built.repo, &built.commit, &scratch).await?,
                None => transport::bundle(std::path::Path::new(worktree), &scratch).await?,
            };
            if let Some(connection) = device.pool_connection(&self.app.db, &self.app.cfg.state).await? {
                let _reservation = exclusion::reserve_command(&self.app, connection.id, self.run, false, || async {
                    self.facts().await.map_err(|e| anyhow::Error::msg(e.1))?;
                    self.lease(None, Some(machine)).await.map_err(|e| anyhow::Error::msg(e.1))?;
                    Ok(())
                }).await?;
                let client = device.approved_box_client(&self.app, &target).await?
                    .ok_or_else(|| anyhow::anyhow!("The approved connection is no longer available."))?;
                let assets = built.as_ref().map_or(&[][..], |built| built.files.as_slice());
                return transport::send_over(client, &connection.platform, &bundle, self.project, assets).await;
            }
            let Some(built) = &built else {
                anyhow::ensure!(device.platform != "windows", "No approved SSH connection. DevOps proposes it for the server owner to approve.");
                return transport::send(&target, &bundle, self.project).await;
            };
            let mut put = transport::send(&target, &bundle, self.project).await?;
            for file in &built.files {
                if put.outcome != Outcome::Exited(0) {
                    break;
                }
                put.outcome = release::beside(&target, self.project, release::FILES, file).await?;
            }
            Ok(put)
        }
        .await;
        self.receipt(record, put.as_ref().ok().map(|r| &r.outcome))
            .await;
        let put = put.map_err(|error| conflict(&crate::vault::detect::box_output(&error.to_string())))?;
        match put.outcome {
            Outcome::Exited(0) => {
                sqlx::query("UPDATE box_leases SET checkout=true,checkout_commit=$3 WHERE machine_id=$1 AND run_id=$2")
                    .bind(machine).bind(self.run).bind(&put.commit).execute(&self.app.db).await?;
                Ok(json!({"state":"put",
                    "path":transport::work_dir(self.project).replace("\"$HOME", "~").replace('"', ""),
                    "commit":&put.commit[..12],"uncommitted":put.uncommitted}))
            }
            Outcome::Exited(_) | Outcome::NotStarted(_) => Err(conflict(
                put.problem.as_deref().unwrap_or("Could not unpack the working copy on the box."),
            )),
            _ => {
                self.uncertain(machine, "uncertain").await?;
                Ok(json!({"state":"uncertain","message":
                    "The connection ended before the copy finished. Its effect is unknown."}))
            }
        }
    }

    #[cfg(test)]
    async fn release(&self) -> Api<Value> {
        self.release_on(None).await
    }

    pub(super) async fn release_on(&self, selected: Option<Uuid>) -> Api<Value> {
        let machine = sqlx::query_scalar::<_, Uuid>(
            "SELECT machine_id FROM box_leases WHERE run_id=$1 AND phase = 'held'
               AND ($2::uuid IS NULL OR machine_id=$2) ORDER BY taken_at DESC,id LIMIT 1",
        )
        .bind(self.run)
        .bind(selected)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run has no test box checked out."))?;
        let claim = exclusion::brief(|| async {
            self.facts().await.map_err(|e| anyhow::Error::msg(e.1))?;
            anyhow::ensure!(sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM box_leases WHERE machine_id=$1 AND run_id=$2 AND phase='held')"
            ).bind(machine).bind(self.run).fetch_one(&self.app.db).await?, "This run has no test box checked out.");
            lease::Claim::take(machine).ok_or_else(|| crate::runner::dev::MachineBusy(
                "The host is checking this box.").into())
        }).await.map_err(|e| conflict(&e.to_string()))?;
        let marked = sqlx::query(
            "UPDATE box_leases SET phase='releasing',ending=$3
             WHERE machine_id=$1 AND run_id=$2 AND phase = 'held'",
        )
        .bind(machine)
        .bind(self.run)
        .bind(rules::Ending::Released.as_str())
        .execute(&self.app.db)
        .await?;
        if marked.rows_affected() == 0 {
            return Err(conflict("This run has no test box checked out."));
        }
        self.app.changed_in(What::about(About::Machines));
        let app = self.app.clone();
        let (released, report) = lease::whole(async move {
            lease::release_report(&app, &claim)
                .await
                .map_err(|error| conflict(&format!("The server could not finish returning the box: {error}")))
        })
        .await?;
        let mut reply = match released {
            lease::Released::Clean => json!({"state":"released","result":"clean"}),
            lease::Released::Reset => json!({"state":"released","result":"reset"}),
            lease::Released::Blocked => json!({"state":"released","result":"needs_look",
                "message":"The host could not verify the reset. The box is withheld for the server owner to check."}),
        };
        if let Some(report) = report { reply["archive"] = json!(report); }
        Ok(reply)
    }

}

fn denied_box() -> crate::ApiError {
    conflict("This step does not take test boxes.")
}
