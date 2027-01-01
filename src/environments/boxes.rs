//! Test boxes: tailnet machines agents install onto and test on. The live
//! Tailscale test tag designates the shared pool. The host holds every lease, runs every
//! command and checks the cleanup. Agents use `sc box` and never see an
//! address, account, key or the transport.
mod check;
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
mod snapshot;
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
use std::time::Duration;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/machines/{machine}/test-box", post(register))
        .route(
            "/api/machines/{machine}/test-box/release",
            post(force_release),
        )
        .route("/api/machines/{machine}/test-box/accept", post(accept))
        .route("/api/machines/{machine}/test-box/recheck", post(recheck))
        .route("/api/machines/{machine}/test-box/upkeep", post(maintain))
        .route("/api/machines/{machine}/test-box/reset", post(reset))
        .route("/api/machines/{machine}/test-box/previous", post(previous))
        .route("/api/machines/{machine}/test-box/vms", get(vms))
        .route("/api/machines/{machine}/test-box/vm", post(set_vm))
        .route("/api/machines/{machine}/test-box/snapshots", get(snapshots))
}

/// What a releasing agent reads when the host finds changes.
const CLEANUP: &str = "These changes appeared on the box during your run. Remove the ones you made with sc box run, then run sc box release again. For any you believe predate you or are OS churn, say why in one line with sc box release --note. The host checks again and flags unresolved changes for the owner.";

#[derive(sqlx::FromRow)]
struct Row {
    machine_id: Uuid,
    name: String,
    platform: String,
    capabilities: Vec<String>,
    missing: Vec<String>,
    live: bool,
    online: bool,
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
    minutes_left: i64,
    run_id: Option<Uuid>,
    waiting: i64,
    domain: Option<String>,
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
        "SELECT b.machine_id,m.name,m.platform,m.capabilities,m.live,m.online,b.reset,b.account,b.state,b.look,b.cleanup,m.paused,b.revision,
            coalesce(box_in_hand(b.look,m.paused),false) AS in_hand,b.upkeep,old.status AS cleanup_status,
            $1 AND NOT m.paused AND EXISTS(SELECT FROM box_first_login i WHERE i.machine_id=b.machine_id) AS first_login,
            ARRAY(SELECT tool FROM box_capability_blocks g WHERE $1 AND g.machine_id=b.machine_id ORDER BY tool) AS missing,
            l.phase,l.project_id AS holder_project,coalesce(p.name,'') AS project_name,
            coalesce(l.role,'') AS role,coalesce(c.title,'') AS title,coalesce(l.login,'') AS login,
            coalesce(l.why,'') AS why,
            coalesce(greatest(0,ceil(extract(epoch FROM l.until-now())/60)),0)::bigint AS minutes_left,
            l.run_id,(SELECT count(*) FROM box_matches q WHERE q.machine_id=b.machine_id) AS waiting,
            b.domain,b.power,f.gen AS fresh_gen,extract(epoch FROM f.os_checked_at)::bigint AS fresh_since,
            (SELECT i.snapshot FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='recovery') AS recovery,
            EXISTS(SELECT FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='fresh' AND i.state='previous') AS previous,
            (SELECT coalesce(jsonb_agg(jsonb_build_object('project',i.project_id,'name',o.name,'gen',i.gen,
                'since',extract(epoch FROM i.created_at)::bigint) ORDER BY lower(o.name),i.id),'[]')
             FROM box_current_ready i JOIN projects o ON o.id=i.project_id
             WHERE i.machine_id=b.machine_id) AS ready
         FROM test_boxes b
         LEFT JOIN box_images f ON f.machine_id=b.machine_id AND f.kind='fresh' AND f.state='current'
            AND f.project_id IS NULL JOIN box_pool m ON m.machine_id=b.machine_id
         JOIN machine_maintenance s ON s.machine_id=b.machine_id
         LEFT JOIN runs old ON old.id=(b.look->>'devops')::uuid
         LEFT JOIN box_leases l ON l.machine_id=b.machine_id LEFT JOIN projects p ON p.id=l.project_id
         LEFT JOIN runs r ON r.id=l.run_id LEFT JOIN conversations c ON c.id=r.conversation_id
         WHERE $1 OR m.live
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
                minutes_left: row.minutes_left,
            },
        )
    });
    let state = if holder.is_some() {
        "in_use"
    } else if row.state == "needs_look" {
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
    let look = row.look.as_ref().map(|look| {
        if owner {
            look.clone()
        } else {
            json!({"reason":look["reason"]})
        }
    });
    let mut out = json!({"mode":row.reset,"state":state,"holder":holder,"waiting":row.waiting,
        "platform":row.platform,"capabilities":row.capabilities,"live":row.live,"look":look,"revision":row.revision});
    if state == "needs_look" && row.in_hand {
        out["devops"] = json!(true);
        // A pre-upgrade cleanup may still be queued or waiting for a
        // timed retry. Share only its state, never its job or contents.
        if let Some(status) = &row.cleanup_status {
            out["cleanup_status"] = json!(status);
        }
    }
    if row.domain.is_some() {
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
         WHERE b.live AND ((b.state='needs_look' AND NOT box_in_hand(b.look,s.paused))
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
    if reg.remove {
        manage::retire(&app, id, reg.revision).await?;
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
        .await?;
    }
    Ok(Json(json!({"ok":true})))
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
    let remaining = manage::recheck(&app, id, edit.revision).await?;
    Ok(Json(json!({"ok":remaining.is_empty()})))
}

async fn accept(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Accept>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    manage::accept_review(&app, id, edit.revision, true).await?;
    Ok(Json(json!({"ok":true})))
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
    power::choose(&app, id, &choice.vm).await?;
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
        minutes: i64,
        why: String,
        request_key: Uuid,
    },
    #[serde(rename = "box_cancel")]
    Cancel { request_key: Uuid },
    #[serde(rename = "box_run")]
    Run {
        argv: Vec<String>,
        /// The agent's own limit. Without one the lease's end is the limit.
        #[serde(default)]
        timeout: Option<i64>,
    },
    #[serde(rename = "box_check")]
    Check {
        requires: String,
        argv: Vec<String>,
        #[serde(default)]
        timeout: Option<i64>,
    },
    #[serde(rename = "box_put")]
    Put,
    #[serde(rename = "box_release")]
    Release {
        #[serde(default)]
        note: Option<String>,
    },
    #[serde(rename = "box_extend")]
    Extend { minutes: i64 },
    /// Keep the box as it is now as an image: fresh or ready.
    #[serde(rename = "box_save")]
    Save { image: String },
    /// How that save stands.
    #[serde(rename = "box_saved")]
    Saved,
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
                    CASE WHEN r.worktree='' THEN p.path ELSE r.worktree END
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN projects p ON p.id=c.project_id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             WHERE r.id=$1 AND c.id=$2 AND c.project_id=$3 AND c.owner_login=$4",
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
        let (role, kind, worktree) = self.facts().await?;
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
                minutes,
                why,
                request_key,
            } => {
                self.take(
                    name,
                    image,
                    (platform, capabilities),
                    minutes,
                    why,
                    request_key,
                )
                .await
            }
            Request::Cancel { request_key } => self.cancel(request_key).await,
            Request::Run { argv, timeout } => self.run(argv, timeout).await,
            Request::Check {
                requires,
                argv,
                timeout,
            } => self.check(&worktree, requires, argv, timeout).await,
            Request::Put => self.put(&worktree).await,
            Request::Release { note } => self.release(note).await,
            Request::Extend { minutes } => self.extend(minutes).await,
            Request::Save { image } => images::save(self, &image).await,
            Request::Saved => images::saved(self).await,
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
        let (name, minutes_left, residue, mode, age, layer, image, behind, saved) = sqlx::query_as::<_, Held>(
            "SELECT m.name,greatest(0,ceil(extract(epoch FROM l.until-now())/60))::bigint,l.residue,b.reset,
                (SELECT extract(epoch FROM now()-i.os_checked_at)::bigint FROM box_images i
                 WHERE i.machine_id=l.machine_id AND i.kind='fresh' AND i.gen=l.base_gen),l.pack_layer,l.image,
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
            json!({"state":"held","box":name,"minutes_left":minutes_left,"mode":"snapshots",
                "image":if ready { "ready" } else { "fresh" },"image_age_hours":hours,
                "notes":images::notes(ready, hours, ready && behind),"saved":saved})
        } else {
            json!({"state":"held","box":name,"minutes_left":minutes_left,"mode":"rolling",
                "notes":["Keep shared tools and OS updates. Use the loan's scratch directory or $TMPDIR for screenshots, recordings and notes. Save results to the project. Remove only this run's files, processes and temporary changes. No snapshot or confirmation is needed."]})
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
            reply["guidance"] = json!(CLEANUP);
        }
        Ok(reply)
    }

    /// Don't let a release clean and reuse the account while a command or
    /// transfer can still write to it. Recheck the lease under this guard.
    async fn using(&self) -> Api<(tokio::sync::OwnedRwLockReadGuard<()>, Uuid, Target, i64)> {
        let (machine, id): (Uuid, Uuid) =
            sqlx::query_as("SELECT machine_id,id FROM box_leases WHERE run_id=$1")
                .bind(self.run)
                .fetch_optional(&self.app.db)
                .await?
                .ok_or_else(|| conflict("This run does not hold a test box."))?;
        let guard = lease::using(machine).await;
        let (held, target, left) = self.lease(Some(id)).await?;
        if held != machine {
            return Err(conflict("This run holds another test box."));
        }
        Ok((guard, machine, target, left))
    }

    /// The lease this run holds and can work in, with its target.
    async fn holding(&self) -> Api<(Uuid, Target, i64)> {
        self.lease(None).await
    }

    async fn lease(&self, id: Option<Uuid>) -> Api<(Uuid, Target, i64)> {
        let row = sqlx::query_as::<_, (Uuid, String, String, i64, Option<String>)>(&format!(
            "SELECT x.machine_id,b.account,m.address,extract(epoch FROM x.until-now())::bigint,b.peer_id
             FROM box_leases x JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=x.machine_id
             JOIN box_pool s ON s.machine_id=b.machine_id
             WHERE x.run_id=$1 AND ($2::uuid IS NULL OR x.id=$2) AND x.phase IN ('held','cleanup') AND x.until>now() AND x.heartbeat_until>now() AND NOT s.paused AND b.live AND b.state='idle'
               AND {}",lease::LIVE
        ))
        .bind(self.run)
        .bind(id)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run does not hold a test box."))?;
        let status = transport::status()
            .await
            .map_err(|_| conflict("Check Tailscale on the server."))?;
        let target = Target {
            account: row.1,
            address: row.2,
            peer_id: row.4,
        };
        if !transport::authorize(&status, &target).map_err(conflict)? {
            return Err(conflict("The test box is offline."));
        }
        Ok((row.0, target, row.3))
    }

    /// The held box as the machine tools reach it, with what `layer` adds.
    pub(super) async fn connection(&self, machine: Uuid) -> Api<(Target, String)> {
        self.facts().await?;
        let (held, target, _) = self.holding().await?;
        if held != machine {
            return Err(conflict("This run holds another test box."));
        }
        let prefix = self.layer(machine, &target).await?;
        self.facts().await?;
        self.holding().await?;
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
    async fn layer(&self, machine: Uuid, target: &Target) -> Api<String> {
        let tests = self.test_files(machine, target).await?;
        let (layer, rolling) = sqlx::query_as::<_, (Option<Value>, bool)>(
            "SELECT pack_layer,b.reset='rolling' FROM box_leases JOIN test_boxes b USING(machine_id)
             WHERE machine_id=$1 AND run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run no longer holds the test box."))?;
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

    async fn run(&self, argv: Vec<String>, timeout: Option<i64>) -> Api<Value> {
        self.run_once(&argv, timeout, None).await
    }

    async fn run_once(
        &self,
        argv: &[String],
        timeout: Option<i64>,
        candidate: Option<&check::Candidate<'_>>,
    ) -> Api<Value> {
        if argv.first().is_none_or(|p| p.trim().is_empty())
            || argv.len() > 256
            || argv.iter().any(|a| a.contains('\0'))
            || argv.iter().map(String::len).sum::<usize>() > 32768
        {
            return Err(bad("Supply a command and at most 32 KiB of arguments."));
        }
        if timeout.is_some_and(|t| t < 1) {
            return Err(bad("Timeout must be at least 1 second."));
        }
        let outlives = || conflict("The lease ends before this timeout. Extend it first.");
        let (_using, machine, target, seconds_left) = self.using().await?;
        if timeout.is_some_and(|t| seconds_left < t) {
            return Err(outlives());
        }
        if let Some(candidate) = candidate {
            candidate.send(self, machine, &target).await?;
        }
        let mut prefix = self.layer(machine, &target).await?;
        if let Some(candidate) = candidate {
            candidate.verify(self).await?;
            prefix += &format!("cd {} || exit 1; ", transport::work_dir(self.project));
        }
        // A first send of the test files can take long: the lease is read again.
        let (held, _, seconds_left) = self.holding().await?;
        if held != machine {
            return Err(conflict("This run holds another test box."));
        }
        let timeout = timeout.unwrap_or(seconds_left.max(1));
        if seconds_left < timeout {
            return Err(outlives());
        }
        let command = transport::agent_command(argv);
        let record = self
            .record(machine, &crate::vault::scrub::scrub(&argv.join(" ")))
            .await?;
        let ran = transport::run(
            &target,
            &format!("{prefix}{command}"),
            64 * 1024,
            Duration::from_secs(timeout as u64),
        )
        .await;
        self.receipt(record, ran.as_ref().ok().map(|r| &r.outcome))
            .await;
        let ran = ran.map_err(|_| conflict(lease::NO_ANSWER))?;
        // Output goes to the agent that asked only, scrubbed of vault values.
        let scrub = |text: String| crate::vault::scrub::scrub_owned(text);
        {
            use crate::vault::detect::{At, Direction, Scope, seen};
            let at = At::new("test box", Direction::Command)
                .scope(Scope::run(self.run))
                .detail(argv.join(" "));
            seen(at.clone(), &ran.stdout);
            seen(at, &ran.stderr);
        }
        let mut stderr = ran.stderr;
        if stderr.len() > 16 * 1024 {
            let mut at = 16 * 1024;
            while !stderr.is_char_boundary(at) {
                at -= 1;
            }
            stderr.truncate(at);
        }
        let output =
            json!({"stdout":scrub(ran.stdout),"stderr":scrub(stderr),"truncated":ran.truncated});
        let mut reply = match ran.outcome {
            Outcome::Exited(code) => json!({"state":"exited","exit_code":code}),
            Outcome::NotStarted(fault) => {
                return Err(conflict(lease::unreached(fault, lease::NO_ANSWER)));
            }
            Outcome::Uncertain => {
                self.uncertain(machine, "uncertain").await?;
                json!({"state":"uncertain","message":
                    "The connection ended before the command finished. Its effect is unknown."})
            }
            Outcome::TimedOut => {
                self.uncertain(machine, "timed_out").await?;
                json!({"state":"timed_out","message":"The command timed out. Its effect on the box is unknown."})
            }
        };
        reply["output"] = output;
        Ok(reply)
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

    async fn put(&self, worktree: &str) -> Api<Value> {
        let (_using, machine, target, _) = self.using().await?;
        sqlx::query("UPDATE box_leases SET checkout=true WHERE machine_id=$1 AND run_id=$2")
            .bind(machine)
            .bind(self.run)
            .execute(&self.app.db)
            .await?;
        let scratch = self.app.cfg.state.join("runner-scratch");
        // A release's live drive gets the release, not this chat's checkout.
        let built = crate::releases::drive::payload(&self.app, self.run).await?;
        let record = self.record(machine, "Send checkout").await?;
        let put = async {
            let Some(built) = &built else {
                let worktree = std::path::Path::new(worktree);
                return transport::put(&target, worktree, &scratch, self.project).await;
            };
            let bundle = transport::pack(&built.repo, &built.commit, &scratch).await?;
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
        let put = put.map_err(|_| conflict("The worktree could not be sent to the box."))?;
        match put.outcome {
            Outcome::Exited(0) => Ok(json!({"state":"put",
                "path":transport::work_dir(self.project).replace("\"$HOME", "~").replace('"', ""),
                "commit":&put.commit[..12],"uncommitted":put.uncommitted})),
            Outcome::Exited(_) => Err(conflict(
                "The checkout could not be unpacked on the box. Check that git is installed there.",
            )),
            Outcome::NotStarted(fault) => Err(conflict(lease::unreached(fault, lease::NO_ANSWER))),
            _ => {
                self.uncertain(machine, "uncertain").await?;
                Ok(json!({"state":"uncertain","message":
                    "The connection ended before the copy finished. Its effect is unknown."}))
            }
        }
    }

    async fn release(&self, note: Option<String>) -> Api<Value> {
        let note = note
            .map(|n| line(&n, 300, "Use a single-line note of up to 300 characters."))
            .transpose()?;
        let machine = sqlx::query_scalar::<_, Uuid>(
            "SELECT machine_id FROM box_leases WHERE run_id=$1 AND phase IN ('held','cleanup')",
        )
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run does not hold a test box."))?;
        let claim = lease::Claim::take(machine)
            .ok_or_else(|| conflict("The host is already checking this box."))?;
        let marked = sqlx::query(
            "UPDATE box_leases SET phase='releasing',ending=$4,note=coalesce($3,note)
             WHERE machine_id=$1 AND run_id=$2 AND phase IN ('held','cleanup')",
        )
        .bind(machine)
        .bind(self.run)
        .bind(note)
        .bind(rules::Ending::Released.as_str())
        .execute(&self.app.db)
        .await?;
        if marked.rows_affected() == 0 {
            return Err(conflict("This run does not hold a test box."));
        }
        self.app.changed_in(What::about(About::Machines));
        let app = self.app.clone();
        let released = lease::whole(async move {
            lease::release(&app, &claim, true)
                .await
                .map_err(|_| conflict(lease::NO_ANSWER))
        })
        .await?;
        Ok(match released {
            lease::Released::Clean => json!({"state":"released","result":"clean"}),
            lease::Released::Returned(changes) => json!({"state":"cleanup","changes":changes,
                "guidance":CLEANUP}),
            lease::Released::NeedsLook => json!({"state":"released","result":"needs_look",
                "message":"Changes remain on the box. The owner will review them."}),
            lease::Released::Reset => json!({"state":"released","result":"reset"}),
            lease::Released::Blocked => json!({"state":"released","result":"needs_look",
                "message":"The host could not verify the reset. The box is withheld for the owner to check."}),
        })
    }

    async fn extend(&self, minutes: i64) -> Api<Value> {
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–1440 minutes."));
        }
        self.holding().await?;
        let left = sqlx::query_scalar::<_, i64>(&format!(
            "UPDATE box_leases l SET until=least(greatest(until,now())+make_interval(mins=>$2),
                now()+make_interval(mins=>$3)) WHERE run_id=$1 AND phase IN ('held','cleanup') AND NOT {}
             RETURNING ceil(extract(epoch FROM until-now())/60)::bigint", Self::WAITING
        ))
        .bind(self.run)
        .bind(minutes as i32)
        .bind(rules::MAX_MINUTES as i32)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict(Self::YIELD))?;
        self.app.changed_in(What::about(About::Machines));
        Ok(json!({"state":"held","minutes_left":left}))
    }
}

fn denied_box() -> crate::ApiError {
    conflict("This step does not take test boxes.")
}
