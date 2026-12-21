//! Test boxes: tailnet machines agents install onto and test on. The owner
//! marks a machine as a test box once. The host holds every lease, runs every
//! command and checks the cleanup. Agents use `sc box` and never see an
//! address, account, key or the transport.
pub(crate) mod exclusion;
pub(crate) mod lease;
mod rules;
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
        .route("/api/machines/{machine}/test-box/vms", get(vms))
        .route("/api/machines/{machine}/test-box/snapshots", get(snapshots))
}

/// Guidance for a DEV lead whose project has a test box attached.
pub const GUIDANCE: &str = "A test box is attached to this project: a disposable Linux machine for install and system tests. Take it with sc box take [fresh] --why \"one line\" [--for 45m]; it waits in a fair queue and prints when the box is yours. sc box put sends this checkout to ~/work on the box as a git repository: HEAD with its history, plus one commit with your uncommitted changes; it prints the path. sc box run [--timeout SECONDS] -- COMMAND ARGS runs one command there as the box account with sudo available and returns its output and exit code. If the connection drops mid-command the result is reported as uncertain: check the box before doing anything again, never assume it ran or failed. sc box extend 30m adds time; sc box list shows each box and its mode. A snapshot box starts from its Fresh image (the OS, no project dependencies, no credentials) and is reset to it when you release it. A rolling box is not reset: undo everything you create (packages, services, users, files, ports, containers, cron entries, tailscale serve routes); the host compares it with how you found it and gives any leftovers back to you once. Never store credentials, keys or tokens on any box. Release it with sc box release before you finish.\n";

/// The answer to `sc box take ready` until slice 3 builds Ready images.
const READY: &str = "The Ready image is not built yet. Use sc box take fresh.";

/// What a releasing agent reads when the host finds changes.
const CLEANUP: &str = "These changes appeared on the box during your run. Remove the ones you made with sc box run, then run sc box release again. For any you believe predate you or are OS churn, say why in one line with sc box release --note. Whatever is still there after that goes to the owner for review.";

#[derive(sqlx::FromRow)]
struct Row {
    machine_id: Uuid,
    name: String,
    reset: String,
    account: String,
    state: String,
    look: Option<Value>,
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
}

async fn rows(app: &App, project: Option<Uuid>) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as::<_, Row>(
        "SELECT b.machine_id,m.name,b.reset,b.account,b.state,b.look,b.cleanup,s.paused,b.revision,
            l.phase,l.project_id AS holder_project,coalesce(p.name,'') AS project_name,
            coalesce(l.role,'') AS role,coalesce(c.title,'') AS title,coalesce(l.login,'') AS login,
            coalesce(l.why,'') AS why,
            coalesce(greatest(0,ceil(extract(epoch FROM l.until-now())/60)),0)::bigint AS minutes_left,
            l.run_id,(SELECT count(*) FROM box_queue q WHERE q.machine_id=b.machine_id) AS waiting,
            b.domain,b.power,f.gen AS fresh_gen,extract(epoch FROM f.os_checked_at)::bigint AS fresh_since,
            (SELECT i.snapshot FROM box_images i WHERE i.machine_id=b.machine_id AND i.kind='recovery') AS recovery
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
    if row.reset == "snapshots" {
        out["power"] = json!(row.power.as_deref().unwrap_or("unknown"));
        out["images"] = json!([{"kind":"fresh","gen":row.fresh_gen,"since":row.fresh_since}]);
    }
    if owner {
        out["account"] = json!(row.account);
        if let Some(domain) = &row.domain {
            out["vm"] = json!(domain);
            out["recovery"] = json!(row.recovery);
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

pub fn owner() -> Viewer {
    Viewer::Owner
}
pub fn project(id: Uuid) -> Viewer {
    Viewer::Project(id)
}

/// One owner attention item per box that needs a look: why, nothing else.
pub async fn looks(app: &App) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT coalesce(look->>'reason','changes') FROM test_boxes WHERE state='needs_look' ORDER BY machine_id",
    )
    .fetch_all(&app.db)
    .await
}

/// Whether a project has a test box its DEV leads should hear about.
pub async fn offered(app: &App, project: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM test_boxes b JOIN project_environments e ON e.machine_id=b.machine_id
            WHERE e.project_id=$1)",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await
    .unwrap_or(false)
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
    let (kind, address) = sqlx::query_as::<_, (String, String)>(
        "SELECT kind,address FROM dev_machines WHERE id=$1 AND revision=$2",
    )
    .bind(id)
    .bind(reg.revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict("The machine changed. Refresh the server inventory."))?;
    if reg.remove {
        let _claim = lease::Claim::take(id)
            .ok_or_else(|| conflict("The host is already checking this box."))?;
        let removed = sqlx::query(
            "DELETE FROM test_boxes b WHERE machine_id=$1 AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
                AND NOT EXISTS(SELECT FROM box_queue q WHERE q.machine_id=b.machine_id)",
        )
        .bind(id)
        .execute(&app.db)
        .await?;
        if removed.rows_affected() == 0 {
            return Err(conflict("Release the box and clear its queue first."));
        }
        // Only the records go. The VM and every snapshot on it stay as they are.
        app.changed();
        return Ok(Json(json!({"ok":true})));
    }
    if kind != "tailscale" {
        return Err(bad("Only tagged Tailscale devices can be test boxes."));
    }
    if !transport::valid_account(&reg.account) {
        return Err(bad("Use a Linux account name such as sf-test."));
    }
    let registered =
        sqlx::query_scalar::<_, String>("SELECT reset FROM test_boxes WHERE machine_id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    // A snapshot box keeps its images until the owner stops using it.
    if registered.as_deref() == Some("snapshots") {
        return Err(conflict(snapshot::REREGISTER));
    }
    match reg.reset.as_str() {
        "rolling" if reg.vm.is_none() && reg.snapshot.is_none() => {}
        "snapshots" => {
            let (Some(vm), Some(picked)) = (reg.vm.as_deref(), reg.snapshot.as_deref()) else {
                return Err(bad(snapshot::PICK_SNAPSHOT));
            };
            snapshot::adopt(
                &app,
                snapshot::Adoption {
                    machine: id,
                    address,
                    account: reg.account,
                    domain: vm,
                    snapshot: picked,
                },
            )
            .await?;
            return Ok(Json(json!({"ok":true})));
        }
        _ => return Err(bad("Choose snapshots or rolling.")),
    }
    let status = transport::status()
        .await
        .map_err(|_| bad("Check Tailscale on the server."))?;
    transport::device(&status, &address).map_err(bad)?;
    let _claim =
        lease::Claim::take(id).ok_or_else(|| conflict("The host is already checking this box."))?;
    // The first census proves the SSH rule and account work, and that the
    // box holds no saved credentials, before any agent can take it.
    let target = Target {
        address,
        account: reg.account.clone(),
    };
    let fingerprint = transport::fingerprint(&target).await.map_err(|_| {
        bad("The test box did not answer. Check its Tailscale SSH rule and account.")
    })?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict("Remove the saved credentials first."));
    }
    let saved = sqlx::query(
        "INSERT INTO test_boxes(machine_id,reset,account,reference,os,checked_at) VALUES($1,$2,$3,$4,$5,now())
         ON CONFLICT (machine_id) DO UPDATE SET reset=$2,account=$3,reference=$4,os=$5,checked_at=now(),
            revision=test_boxes.revision+1
         WHERE NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=$1) AND test_boxes.state='idle'",
    )
    .bind(id)
    .bind(&reg.reset)
    .bind(&reg.account)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
    .execute(&app.db)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(conflict("Release the box and clear its queue first."));
    }
    lease::event(
        &app,
        id,
        "registered",
        None,
        None,
        json!({"reset":reg.reset}),
    )
    .await;
    app.changed();
    lease::poke();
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
    if !lease::end(&app, id, rules::Ending::Owner).await? {
        return Err(conflict("Nothing to release on this box right now."));
    }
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
    let (account, address, reset) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT b.account,m.address,b.reset FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'",
    )
    .bind(id)
    .bind(edit.revision)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict("The test box changed. Refresh the server inventory."))?;
    if reset == "snapshots" {
        return Err(conflict("Use Reset now for a snapshot box."));
    }
    let _claim =
        lease::Claim::take(id).ok_or_else(|| conflict("The host is already checking this box."))?;
    let fingerprint = transport::fingerprint(&Target { address, account })
        .await
        .map_err(|_| conflict(lease::NO_ANSWER))?;
    if !transport::credentials(&fingerprint).is_empty() {
        return Err(conflict("Remove the saved credentials first."));
    }
    sqlx::query(
        "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,checked_at=now(),revision=revision+1,
            cleanup=jsonb_build_object('result','accepted','at',extract(epoch FROM now())::bigint)
         WHERE machine_id=$1 AND revision=$2 AND state='needs_look'",
    )
    .bind(id)
    .bind(edit.revision)
    .bind(json!(fingerprint))
    .bind(json!(fingerprint.get("os")))
    .execute(&app.db)
    .await?;
    lease::event(&app, id, "accepted", None, None, json!({})).await;
    app.changed();
    lease::poke();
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
    let found = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM test_boxes b WHERE b.machine_id=$1 AND b.revision=$2 AND b.state='needs_look'
            AND b.reset='snapshots' AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id))",
    )
    .bind(id)
    .bind(edit.revision)
    .fetch_one(&app.db)
    .await?;
    if !found {
        return Err(conflict(
            "The test box changed. Refresh the server inventory.",
        ));
    }
    let _claim =
        lease::Claim::take(id).ok_or_else(|| conflict("The host is already checking this box."))?;
    {
        let _gate = exclusion::gate().await;
        if exclusion::checking(id) {
            return Err(conflict(snapshot::CHECKING));
        }
    }
    let (Some(vm), Some(image)) = (
        snapshot::Vm::load(&app, id).await?,
        snapshot::image(&app, id, "fresh").await?,
    ) else {
        return Err(conflict(snapshot::NO_IMAGE));
    };
    lease::event(&app, id, "owner_reset", None, None, json!({})).await;
    match snapshot::reset(&app, &vm, &image, None).await? {
        Ok(()) => {
            sqlx::query(
                "UPDATE test_boxes SET state='idle',look=NULL,revision=revision+1,
                    cleanup=jsonb_build_object('result','reset','at',extract(epoch FROM now())::bigint)
                 WHERE machine_id=$1",
            )
            .bind(id)
            .execute(&app.db)
            .await?;
            app.changed();
            lease::poke();
            Ok(Json(json!({"ok":true})))
        }
        Err(stop) => {
            snapshot::blocked(&app, id, &stop).await?;
            Err(conflict(match stop {
                snapshot::Stop::Unknown(_) => snapshot::RESET_UNKNOWN,
                _ => snapshot::RESET_REFUSED,
            }))
        }
    }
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
        /// fresh or ready; snapshot boxes default to fresh.
        #[serde(default)]
        image: Option<String>,
        minutes: i64,
        why: String,
        request_key: Uuid,
    },
    #[serde(rename = "box_run")]
    Run { argv: Vec<String>, timeout: i64 },
    #[serde(rename = "box_put")]
    Put,
    #[serde(rename = "box_release")]
    Release {
        #[serde(default)]
        note: Option<String>,
    },
    #[serde(rename = "box_extend")]
    Extend { minutes: i64 },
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
    /// The run's role, kind and worktree, if it is still running.
    async fn facts(&self) -> Api<(String, String, String)> {
        let row = sqlx::query_as::<_, (String, String, bool, String)>(
            "SELECT c.role,r.kind,r.status='running' AND NOT r.cancel_requested,r.worktree
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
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
            None | Some("fresh") => {}
            Some("ready") => return Err(conflict(READY)),
            Some(_) => return Err(bad("Ask for fresh or ready.")),
        }
        let why = line(&why, 80, "Use a single-line reason of up to 80 characters.")?;
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–240 minutes."));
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
        let machine = self.choose(name.as_deref(), image.is_some()).await?;
        sqlx::query(
            "INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,request_key,seen_until,image)
             SELECT $1,$2,'run',r.id,c.project_id,c.owner_login,c.role,$4,$5,$6,now()+make_interval(secs=>$7),
                CASE WHEN b.reset='snapshots' THEN 'fresh' END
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
    async fn choose(&self, name: Option<&str>, image: bool) -> Api<(Uuid, String)> {
        let candidates = sqlx::query_as::<_, (Uuid, String, String, String, bool, bool, i64)>(
            "SELECT b.machine_id,m.name,b.state,b.reset,s.paused,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id),
                (SELECT count(*) FROM box_queue q WHERE q.machine_id=b.machine_id)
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
            .filter(|c| !image || c.3 == "snapshots")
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
            None => candidates
                .iter()
                .filter(|c| c.2 == "idle" && !c.4)
                .min_by_key(|c| (c.5 as i64) + c.6)
                .unwrap_or(&candidates[0]),
        };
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
        );
        let (name, minutes_left, residue, mode, age, layer) = sqlx::query_as::<_, Held>(
            "SELECT m.name,greatest(0,ceil(extract(epoch FROM l.until-now())/60))::bigint,l.residue,b.reset,
                (SELECT extract(epoch FROM now()-i.os_checked_at)::bigint FROM box_images i
                 WHERE i.machine_id=l.machine_id AND i.kind='fresh' AND i.state='current'),l.pack_layer
             FROM box_leases l JOIN dev_machines m ON m.id=l.machine_id JOIN test_boxes b ON b.machine_id=l.machine_id
             WHERE l.machine_id=$1 AND l.run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_one(&self.app.db)
        .await?;
        let mut reply = if mode == "snapshots" {
            json!({"state":"held","box":name,"minutes_left":minutes_left,"mode":"snapshots",
                "image":"fresh","image_age_hours":age.map(|s| s / 3600),
                "notes":["Snapshot box on its Fresh image: the OS, no project dependencies, no credentials. It is reset when you release it."]})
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

    async fn uncertain(&self, machine: Uuid, kind: &str) -> Api<()> {
        sqlx::query("UPDATE box_leases SET uncertain=true WHERE machine_id=$1 AND run_id=$2")
            .bind(machine)
            .bind(self.run)
            .execute(&self.app.db)
            .await?;
        lease::event(&self.app, machine, kind, None, Some(self.run), json!({})).await;
        Ok(())
    }

    async fn run(&self, argv: Vec<String>, timeout: i64) -> Api<Value> {
        if argv.first().is_none_or(|p| p.trim().is_empty())
            || argv.len() > 256
            || argv.iter().any(|a| a.contains('\0'))
            || argv.iter().map(String::len).sum::<usize>() > 32768
        {
            return Err(bad("Supply a command and at most 32 KiB of arguments."));
        }
        if !(1..=3600).contains(&timeout) {
            return Err(bad("Timeout must be 1–3600 seconds."));
        }
        let (machine, target, seconds_left) = self.holding().await?;
        if seconds_left < timeout {
            return Err(conflict(
                "The lease ends before this timeout. Extend it first.",
            ));
        }
        // The pack layer's variables, written by the host, then the agent's words.
        let layer = sqlx::query_scalar::<_, Option<Value>>(
            "SELECT pack_layer FROM box_leases WHERE machine_id=$1 AND run_id=$2",
        )
        .bind(machine)
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?
        .flatten();
        let prefix = layer
            .as_ref()
            .and_then(|l| {
                let version = l["browser"]
                    .as_str()
                    .and_then(crate::components::catalog::Version::parse)?;
                let chrome = l["chrome"].as_str()?;
                Some(crate::components::browser::box_env(version, chrome))
            })
            .unwrap_or_default();
        let ran = transport::exec(
            &target,
            &format!("{prefix}{}", transport::agent_command(&argv)),
            vec![],
            64 * 1024,
            Duration::from_secs(timeout as u64),
        )
        .await
        .map_err(|_| conflict(lease::NO_ANSWER))?;
        // Output goes to the agent that asked only, scrubbed of vault values.
        let scrub = |text: String| crate::vault::scrub::scrub_owned(text);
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
        if worktree.is_empty() {
            return Err(conflict("This run has no checkout to send."));
        }
        let (machine, target, _) = self.holding().await?;
        let put = transport::put(&target, std::path::Path::new(worktree), self.project)
            .await
            .map_err(|_| conflict("The worktree could not be sent to the box."))?;
        match put.outcome {
            Outcome::Exited(0) => Ok(json!({"state":"put",
                "path":transport::work_dir(self.project).replace("\"$HOME", "~").replace('"', ""),
                "commit":&put.commit[..12],"uncommitted":put.uncommitted})),
            Outcome::Exited(_) => Err(conflict(
                "The checkout could not be unpacked on the box. Check that git is installed there.",
            )),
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
        let released = lease::release(&self.app, &claim, true)
            .await
            .map_err(|_| conflict(lease::NO_ANSWER))?;
        Ok(match released {
            lease::Released::Clean => json!({"state":"released","result":"clean"}),
            lease::Released::Returned(changes) => json!({"state":"cleanup","changes":changes,
                "guidance":CLEANUP}),
            lease::Released::NeedsLook => json!({"state":"released","result":"needs_look",
                "message":"Changes remain on the box. The owner will review them."}),
            lease::Released::Reset => json!({"state":"released","result":"reset"}),
            lease::Released::Blocked => json!({"state":"released","result":"needs_look",
                "message":"The box could not be reset. The owner will look at it."}),
        })
    }

    async fn extend(&self, minutes: i64) -> Api<Value> {
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–240 minutes."));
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
    conflict("Only DEV and ADM build runs may take test boxes.")
}

/// Refusal messages are stored as the fixed sentences the host wrote; map
/// them back so nothing but a known sentence can reach the agent.
fn fixed(message: &str) -> &'static str {
    const KNOWN: &[&str] = &[
        lease::NO_ANSWER,
        lease::NEEDS_LOOK,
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
