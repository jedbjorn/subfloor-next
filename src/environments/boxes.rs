//! Test boxes: tailnet machines agents install onto and test on. The owner
//! marks a machine as a test box once. The host holds every lease, runs every
//! command and checks the cleanup. Agents use `sc box` and never see an
//! address, account, key or the transport.
pub(crate) mod exclusion;
mod images;
pub(crate) mod lease;
pub(crate) mod manage;
pub(crate) mod release;
pub(super) mod rules;
mod snapshot;

pub(crate) use lease::{driver, heartbeat};
use rules::{Viewer, may_take};

use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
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
        .route("/api/machines/{machine}/test-box/reset", post(reset))
        .route("/api/machines/{machine}/test-box/previous", post(previous))
        .route("/api/machines/{machine}/test-box/vms", get(vms))
        .route("/api/machines/{machine}/test-box/snapshots", get(snapshots))
}

/// What a releasing agent reads when the host finds changes.
const CLEANUP: &str = "These changes appeared on the box during your run. Remove the ones you made with sc box run, then run sc box release again. For any you believe predate you or are OS churn, say why in one line with sc box release --note. DevOps cleans up whatever is still there after that.";

#[derive(sqlx::FromRow)]
struct Row {
    machine_id: Uuid,
    name: String,
    reset: String,
    account: String,
    state: String,
    look: Option<Value>,
    /// DevOps cleans it, or is about to.
    in_hand: bool,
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

async fn rows(app: &App, project: Option<Uuid>) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as::<_, Row>(
        "SELECT b.machine_id,m.name,b.reset,b.account,b.state,b.look,b.cleanup,s.paused,b.revision,
            coalesce(box_in_hand(b.look,s.paused),false) AS in_hand,
            l.phase,l.project_id AS holder_project,coalesce(p.name,'') AS project_name,
            coalesce(l.role,'') AS role,coalesce(c.title,'') AS title,coalesce(l.login,'') AS login,
            coalesce(l.why,'') AS why,
            coalesce(greatest(0,ceil(extract(epoch FROM l.until-now())/60)),0)::bigint AS minutes_left,
            l.run_id,(SELECT count(*) FROM box_queue q WHERE q.machine_id=b.machine_id) AS waiting,
            b.domain,b.power,f.gen AS fresh_gen,extract(epoch FROM f.os_checked_at)::bigint AS fresh_since,
            (SELECT i.snapshot FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='recovery') AS recovery,
            EXISTS(SELECT FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='fresh' AND i.state='previous') AS previous,
            (SELECT coalesce(jsonb_agg(jsonb_build_object('project',i.project_id,'name',o.name,'gen',i.gen,
                'since',extract(epoch FROM i.created_at)::bigint) ORDER BY lower(o.name),i.id),'[]')
             FROM box_images i JOIN projects o ON o.id=i.project_id
             WHERE i.machine_id=b.machine_id AND i.kind='ready' AND i.state='current') AS ready
         FROM test_boxes b
         LEFT JOIN box_images f ON f.machine_id=b.machine_id AND f.kind='fresh' AND f.state='current'
            AND f.project_id IS NULL JOIN dev_machines m ON m.id=b.machine_id
         JOIN machine_maintenance s ON s.machine_id=b.machine_id
         LEFT JOIN box_leases l ON l.machine_id=b.machine_id LEFT JOIN projects p ON p.id=l.project_id
         LEFT JOIN runs r ON r.id=l.run_id LEFT JOIN conversations c ON c.id=r.conversation_id
         WHERE $1::uuid IS NULL OR EXISTS(SELECT FROM project_environments e
            WHERE e.project_id=$1 AND e.machine_id=b.machine_id)
         ORDER BY lower(m.name),b.machine_id",
    )
    .bind(project)
    .fetch_all(&app.db)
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
        "cleanup":row.cleanup,"look":look,"revision":row.revision});
    if state == "needs_look" && row.in_hand {
        out["devops"] = json!(true);
    }
    if row.reset == "snapshots" {
        out["power"] = json!(row.power.as_deref().unwrap_or("unknown"));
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
        out["account"] = json!(row.account);
        if let Some(domain) = &row.domain {
            out["vm"] = json!(domain);
            out["recovery"] = json!(row.recovery);
            out["previous"] = json!(row.previous);
        }
    }
    out
}

/// Add each test box's block to machines the caller already may see.
pub async fn annotate(app: &App, machines: &mut Value, viewer: Viewer) -> sqlx::Result<()> {
    let project = match viewer {
        Viewer::Owner => None,
        Viewer::Project(p) => Some(p),
    };
    let rows = rows(app, project).await?;
    for machine in machines.as_array_mut().into_iter().flatten() {
        let id = machine["id"].as_str().and_then(|s| Uuid::parse_str(s).ok());
        if let Some(row) = rows.iter().find(|r| Some(r.machine_id) == id) {
            machine["box"] = view(row, viewer);
        }
    }
    Ok(())
}

/// The test boxes a project uses, as its members see them.
pub(super) async fn seen(app: &App, project: Uuid) -> sqlx::Result<Vec<(Uuid, i64, Value)>> {
    Ok(rows(app, Some(project))
        .await?
        .iter()
        .map(|row| {
            let mut state = view(row, Viewer::Project(project));
            // Its history and saved images say nothing DevOps can act on.
            for field in ["cleanup", "revision", "images"] {
                state.as_object_mut().map(|o| o.remove(field));
            }
            (row.machine_id, row.revision, state)
        })
        .collect())
}

pub fn owner() -> Viewer {
    Viewer::Owner
}
pub fn project(id: Uuid) -> Viewer {
    Viewer::Project(id)
}

/// One owner attention item per box that needs a look: why, nothing else.
/// While DevOps cleans it, or is about to, nothing waits for the owner.
pub async fn looks(app: &App) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT coalesce(b.look->>'reason','changes') FROM test_boxes b
         JOIN machine_maintenance s ON s.machine_id=b.machine_id
         WHERE b.state='needs_look' AND NOT box_in_hand(b.look,s.paused)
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

async fn accept(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(edit): Json<Accept>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    manage::accept(&app, id, edit.revision).await?;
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
        minutes: i64,
        why: String,
        request_key: Uuid,
    },
    #[serde(rename = "box_run")]
    Run {
        argv: Vec<String>,
        /// The agent's own limit. Without one the lease's end is the limit.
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
                minutes,
                why,
                request_key,
            } => self.take(name, image, minutes, why, request_key).await,
            Request::Run { argv, timeout } => self.run(argv, timeout).await,
            Request::Put => self.put(&worktree).await,
            Request::Release { note } => self.release(note).await,
            Request::Extend { minutes } => self.extend(minutes).await,
            Request::Save { image } => images::save(self, &image).await,
            Request::Saved => images::saved(self).await,
        }
    }

    async fn list(&self) -> Api<Value> {
        let rows = rows(&self.app, Some(self.project)).await?;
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

    async fn take(
        &self,
        name: Option<String>,
        image: Option<String>,
        minutes: i64,
        why: String,
        key: Uuid,
    ) -> Api<Value> {
        match image.as_deref() {
            None | Some("fresh" | "ready") => {}
            Some(_) => return Err(bad("Ask for fresh or ready.")),
        }
        let why = line(&why, 80, "Use a single-line reason of up to 80 characters.")?;
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–1440 minutes."));
        }
        let app = &self.app;
        // A lease this run already has, in any phase.
        if let Some((machine, phase, box_name)) = sqlx::query_as::<_, (Uuid, String, String)>(
            "SELECT l.machine_id,l.phase,m.name FROM box_leases l JOIN dev_machines m ON m.id=l.machine_id
             WHERE l.run_id=$1",
        )
        .bind(self.run)
        .fetch_optional(&app.db)
        .await?
        {
            if name
                .as_deref()
                .is_some_and(|n| !n.eq_ignore_ascii_case(&box_name))
            {
                return Err(conflict("This run already holds a test box."));
            }
            return Ok(match phase.as_str() {
                "held" | "cleanup" => self.held(machine).await?,
                "releasing" => json!({"state":"waiting","box":box_name,"position":0,
                    "message":"The host is checking the box after your last release."}),
                _ => json!({"state":"preparing","box":box_name}),
            });
        }
        // A take the host already refused, read back by its request key.
        if let Some(message) = sqlx::query_scalar::<_, String>(
            "SELECT detail->>'message' FROM box_events WHERE request_key=$1 AND run_id=$2 AND kind='refused'
             ORDER BY id DESC LIMIT 1",
        )
        .bind(key)
        .bind(self.run)
        .fetch_optional(&app.db)
        .await?
        {
            return Err(conflict(fixed(&message)));
        }
        // An existing place in a queue: refresh it and report the position.
        if let Some((machine, state, box_name)) = sqlx::query_as::<_, (Uuid, String, String)>(
            "UPDATE box_queue q SET seen_until=now()+make_interval(secs=>$2) FROM test_boxes b, dev_machines m
             WHERE q.run_id=$1 AND b.machine_id=q.machine_id AND m.id=q.machine_id
             RETURNING q.machine_id,b.state,m.name",
        )
        .bind(self.run)
        .bind(rules::HEARTBEAT_SECONDS as f64)
        .fetch_optional(&app.db)
        .await?
        {
            if state == "needs_look" {
                sqlx::query("DELETE FROM box_queue WHERE run_id=$1")
                    .bind(self.run)
                    .execute(&app.db)
                    .await?;
                app.changed();
                return Err(conflict(lease::NEEDS_LOOK));
            }
            return self.waiting(machine, &box_name).await;
        }
        let machine = self.choose(name.as_deref(), image.as_deref()).await?;
        sqlx::query(
            "INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,request_key,seen_until,image)
             SELECT $1,$2,'run',r.id,c.project_id,c.owner_login,c.role,$4,$5,$6,now()+make_interval(secs=>$7),
                CASE WHEN b.reset<>'snapshots' THEN NULL
                    WHEN $8::text IS DISTINCT FROM 'fresh' AND EXISTS(SELECT FROM box_images i WHERE i.machine_id=$1
                        AND i.kind='ready' AND i.state='current' AND i.project_id=c.project_id) THEN 'ready'
                    ELSE 'fresh' END
             FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN test_boxes b ON b.machine_id=$1
             WHERE r.id=$3",
        )
        .bind(machine.0)
        .bind(rules::lane(&self.login))
        .bind(self.run)
        .bind(&why)
        .bind(minutes as i32)
        .bind(key)
        .bind(rules::HEARTBEAT_SECONDS as f64)
        .bind(image.as_deref())
        .execute(&app.db)
        .await?;
        lease::event(
            app,
            machine.0,
            "queued",
            None,
            Some(self.run),
            json!({"request_key":key}),
        )
        .await;
        app.changed();
        lease::poke();
        self.waiting(machine.0, &machine.1).await
    }

    /// Pick a box attached to this project: the named one, else an idle one,
    /// else the one with the shortest queue. An image asks for a snapshot box.
    async fn choose(&self, name: Option<&str>, image: Option<&str>) -> Api<(Uuid, String)> {
        type Candidate = (Uuid, String, String, String, bool, bool, i64, bool);
        let candidates = sqlx::query_as::<_, Candidate>(
            "SELECT b.machine_id,m.name,b.state,b.reset,s.paused,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id),
                (SELECT count(*) FROM box_queue q WHERE q.machine_id=b.machine_id),
                EXISTS(SELECT FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='ready'
                    AND i.state='current' AND i.project_id=$1)
             FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
             JOIN machine_maintenance s ON s.machine_id=b.machine_id
             JOIN project_environments e ON e.machine_id=b.machine_id AND e.project_id=$1
             ORDER BY lower(m.name),b.machine_id",
        )
        .bind(self.project)
        .fetch_all(&self.app.db)
        .await?;
        if candidates.is_empty() {
            return Err(conflict("No test box is attached to this project."));
        }
        let candidates: Vec<_> = candidates
            .into_iter()
            .filter(|c| image.is_none() || c.3 == "snapshots")
            .collect();
        if candidates.is_empty() {
            return Err(conflict(
                "No snapshot test box is attached to this project.",
            ));
        }
        let pick = match name {
            Some(name) => candidates
                .iter()
                .find(|c| c.1.eq_ignore_ascii_case(name.trim()))
                .ok_or_else(|| conflict("That test box is not attached to this project."))?,
            None => {
                let fits = |c: &&Candidate| image != Some("ready") || c.7;
                candidates
                    .iter()
                    .filter(|c| c.2 == "idle" && !c.4)
                    .filter(fits)
                    .min_by_key(|c| (c.5 as i64) + c.6)
                    .or_else(|| candidates.iter().find(fits))
                    .unwrap_or(&candidates[0])
            }
        };
        if image == Some("ready") && !pick.7 {
            return Err(conflict(images::NO_READY));
        }
        if pick.2 == "needs_look" {
            return Err(conflict(lease::NEEDS_LOOK));
        }
        if pick.4 {
            return Err(conflict("This test box is paused."));
        }
        Ok((pick.0, pick.1.clone()))
    }

    async fn waiting(&self, machine: Uuid, name: &str) -> Api<Value> {
        let waiters = sqlx::query_as::<_, (Uuid, Uuid, i16, f64, Option<Uuid>)>(
            "SELECT id,machine_id,lane,extract(epoch FROM created_at)::float8,run_id FROM box_queue WHERE machine_id=$1",
        )
        .bind(machine)
        .fetch_all(&self.app.db)
        .await?;
        let mine = waiters.iter().find(|w| w.4 == Some(self.run)).map(|w| w.0);
        let list: Vec<_> = waiters
            .iter()
            .map(|w| rules::Waiter {
                id: w.0,
                machine: w.1,
                lane: w.2,
                created: w.3,
            })
            .collect();
        let position = mine.and_then(|id| rules::position(&list, id)).unwrap_or(0);
        Ok(json!({"state":"waiting","box":name,"position":position}))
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
                "notes":["Rolling box: undo everything you create before you release it."]})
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

    /// The lease this run holds and can work in, with its target.
    async fn holding(&self) -> Api<(Uuid, Target, i64)> {
        let row = sqlx::query_as::<_, (Uuid, String, String, i64)>(
            "SELECT l.machine_id,b.account,m.address,extract(epoch FROM l.until-now())::bigint
             FROM box_leases l JOIN test_boxes b USING (machine_id) JOIN dev_machines m ON m.id=l.machine_id
             WHERE l.run_id=$1 AND l.phase IN ('held','cleanup')",
        )
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run does not hold a test box."))?;
        let status = transport::status()
            .await
            .map_err(|_| conflict("Check Tailscale on the server."))?;
        transport::device(&status, &row.2).map_err(conflict)?;
        Ok((
            row.0,
            Target {
                account: row.1,
                address: row.2,
            },
            row.3,
        ))
    }

    /// The held box as the machine tools reach it, with what `layer` adds.
    pub(super) async fn connection(&self, machine: Uuid) -> Api<(Target, String)> {
        self.facts().await?;
        let (held, target, _) = self.holding().await?;
        if held != machine {
            return Err(conflict("This run holds another test box."));
        }
        let prefix = self.layer(machine, &target).await?;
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
        let layer = sqlx::query_scalar::<_, Option<Value>>(
            "SELECT pack_layer FROM box_leases WHERE machine_id=$1 AND run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .flatten();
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
        Ok(browser + &tests)
    }

    /// The box gets the test files before the command runs, or the command
    /// does not run and says why. Nothing for a project without them.
    async fn test_files(&self, machine: Uuid, target: &Target) -> Api<String> {
        let held = sqlx::query_scalar::<_, Option<String>>(
            "SELECT test_files FROM box_leases WHERE machine_id=$1 AND run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .flatten();
        let (_, _, worktree) = self.facts().await?;
        let given = crate::test_files::to_box(
            machine,
            target,
            &crate::test_files::Project::of(&self.app, self.project),
            std::path::Path::new(&worktree),
            "HEAD",
            held.as_deref(),
        )
        .await
        .map_err(|e| {
            eprintln!("Test files for a test box: {e:#}");
            conflict(&e.to_string())
        })?;
        sqlx::query("UPDATE box_leases SET test_files=$3 WHERE machine_id=$1 AND run_id=$2")
            .bind(machine)
            .bind(self.run)
            .bind(given.as_ref().map(|g| g.holds.as_str()))
            .execute(&self.app.db)
            .await?;
        Ok(given.map_or_else(String::new, |g| {
            format!("export {}=\"{}\"; ", crate::test_files::VARIABLE, g.path)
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
        let (machine, target, seconds_left) = self.holding().await?;
        let timeout = timeout.unwrap_or(seconds_left.max(1));
        if seconds_left < timeout {
            return Err(conflict(
                "The lease ends before this timeout. Extend it first.",
            ));
        }
        let prefix = self.layer(machine, &target).await?;
        let command = transport::agent_command(&argv);
        let name = sqlx::query_scalar::<_, String>("SELECT name FROM dev_machines WHERE id=$1")
            .bind(machine)
            .fetch_one(&self.app.db)
            .await?;
        let record = super::broker::record(
            &self.app,
            self.run,
            machine,
            &name,
            &crate::vault::scrub::scrub(&argv.join(" ")),
        )
        .await?;
        let ran = transport::run(
            &target,
            &format!("{prefix}{command}"),
            64 * 1024,
            Duration::from_secs(timeout as u64),
        )
        .await;
        let (state, code) = match ran.as_ref().map(|r| &r.outcome) {
            Ok(Outcome::Exited(code)) => ("exited", Some(*code)),
            Ok(Outcome::NotStarted(_)) => ("refused", None),
            Ok(Outcome::Uncertain) => ("lost", None),
            Ok(Outcome::TimedOut) => ("stopped", None),
            Err(_) => ("unanswered", None),
        };
        super::broker::finish(&self.app, record, state, code).await;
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

    async fn put(&self, worktree: &str) -> Api<Value> {
        let (machine, target, _) = self.holding().await?;
        let scratch = self.app.cfg.state.join("runner-scratch");
        let put = transport::put(
            &target,
            std::path::Path::new(worktree),
            &scratch,
            self.project,
        )
        .await
        .map_err(|_| conflict("The worktree could not be sent to the box."))?;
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
        self.app.changed();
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
                "message":"The box could not be reset. DevOps will look at it."}),
        })
    }

    async fn extend(&self, minutes: i64) -> Api<Value> {
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–1440 minutes."));
        }
        let left = sqlx::query_scalar::<_, i64>(
            "UPDATE box_leases SET until=least(greatest(until,now())+make_interval(mins=>$2),
                now()+make_interval(mins=>$3)) WHERE run_id=$1 AND phase IN ('held','cleanup')
             RETURNING ceil(extract(epoch FROM until-now())/60)::bigint",
        )
        .bind(self.run)
        .bind(minutes as i32)
        .bind(rules::MAX_MINUTES as i32)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This run does not hold a test box."))?;
        self.app.changed();
        Ok(json!({"state":"held","minutes_left":left}))
    }
}

fn denied_box() -> crate::ApiError {
    conflict("This step does not take test boxes.")
}

/// Refusal messages are stored as the fixed sentences the host wrote; map
/// them back so nothing but a known sentence can reach the agent.
fn fixed(message: &str) -> &'static str {
    const KNOWN: &[&str] = &[
        lease::NO_ANSWER,
        lease::NEEDS_LOOK,
        lease::NO_CLIENT,
        lease::NOT_LET_IN,
        "Check Tailscale on the server.",
        "Connect the server to Tailscale first.",
        "The test box is not on the tailnet.",
        "Several devices match this test box.",
        "Production devices cannot be test boxes.",
        "The device must carry tag:sf-test.",
        "The test box is offline.",
        snapshot::NO_IMAGE,
    ];
    KNOWN
        .iter()
        .find(|known| **known == message)
        .copied()
        .unwrap_or(lease::NO_ANSWER)
}
