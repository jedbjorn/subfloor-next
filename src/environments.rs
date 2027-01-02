//! One machine inventory for this server. Only the server operator can assign
//! a machine or change its connection. Project admins control their own checks.
pub(crate) mod advice;
pub(crate) mod boxes;
pub(crate) mod broker;
pub(crate) mod operations;
mod requests;
mod settings;
pub(crate) mod setup;
pub(crate) mod trust;

use crate::{
    Api, App,
    api::{access, text},
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    conflict, denied, runner,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub const HERE: Uuid = Uuid::from_u128(1);
const SHARED_BOX: &str = "Test boxes are shared. Use sc ops setup TARGET to set up saved checks, or run_on_machine for a temporary checkout.";
type Tx<'a> = Transaction<'a, Postgres>;
type Actor = Extension<Operator>;

pub fn routes() -> Router<App> {
    Router::new()
        .merge(boxes::routes())
        .merge(trust::routes())
        .route("/api/machines", get(fleet))
        .route("/api/machines/{machine}", post(edit_machine))
        .route("/api/machines/{machine}/pause", post(set_pause))
        .route("/api/machines/{machine}/check", post(check_machine))
        .route("/api/projects/{id}/environments", get(list).post(change))
        .route(
            "/api/projects/{id}/environments/{machine}/test",
            post(setup::test),
        )
        .route(
            "/api/projects/{id}/environments/request",
            post(requests::edit),
        )
        .route(
            "/api/projects/{id}/environments/{machine}/check",
            post(check),
        )
}

/// Every registered machine is a tailnet device. `kind` stays in the API for
/// old clients and only accepts `tailscale`.
#[derive(Deserialize)]
pub struct Registration {
    name: String,
    #[serde(default = "tailscale")]
    kind: String,
    address: String,
    platform: String,
    #[serde(default)]
    runner: String,
}

fn tailscale() -> String {
    "tailscale".into()
}

fn identifier(input: &str) -> bool {
    input.len() <= 200
        && input
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && input
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

/// A machine request's kind only describes what is asked for: a VM or any
/// other machine. Either way it joins the tailnet.
fn validate_request(kind: &str, platform: &str) -> Api<()> {
    if !matches!(kind, "vm" | "tailscale") || !matches!(platform, "linux" | "windows" | "macos") {
        return Err(bad("Choose VM or machine and the operating system."));
    }
    Ok(())
}

impl Registration {
    pub fn validate(&self) -> Api<()> {
        let name = text(&self.name, 120)?;
        if name.eq_ignore_ascii_case("local") || name.chars().any(char::is_control) {
            return Err(bad("Use a distinct machine name. Local is reserved."));
        }
        if self.kind != "tailscale"
            || !matches!(self.platform.as_str(), "linux" | "windows" | "macos")
        {
            return Err(bad("Choose a Tailscale device and its operating system."));
        }
        if !runner::dev::tailnet_address(&self.address) {
            return Err(bad(runner::dev::NOT_TAILNET));
        }
        if !self.runner.is_empty() && !identifier(&self.runner) {
            return Err(bad(
                "Use the SSH alias configured on this server for a dedicated dev runner.",
            ));
        }
        Ok(())
    }

    async fn register(&self, tx: &mut Tx<'_>) -> Api<Uuid> {
        self.validate()?;
        Ok(sqlx::query_scalar(
            "WITH machine AS (
                INSERT INTO dev_machines(name,kind,address,platform,runner) VALUES($1,$2,$3,$4,$5) RETURNING id
             ) INSERT INTO machine_maintenance(machine_id) SELECT id FROM machine RETURNING machine_id"
        ).bind(self.name.trim()).bind(&self.kind).bind(&self.address).bind(&self.platform)
            .bind(&self.runner).fetch_one(&mut **tx).await?)
    }
}

// One-time compatibility for callers which still send just a target label.
// A label alone can never grant access to an existing machine or enable SSH.
async fn legacy_target(tx: &mut Tx<'_>, pid: Uuid, label: &str, owner: bool) -> Api<Uuid> {
    if label.eq_ignore_ascii_case("local") {
        return Ok(HERE);
    }
    if let Some(id) = sqlx::query_scalar(
        "SELECT m.id FROM dev_machines m JOIN dev_environments e ON e.machine_id=m.id
         WHERE e.project_id=$1 AND lower(m.name)=lower($2)",
    )
    .bind(pid)
    .bind(label)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(id);
    }
    if !owner {
        return Err(denied());
    }
    let id = sqlx::query_scalar(
        "INSERT INTO dev_machines(name,kind,platform) VALUES($1,'tailscale','unknown') RETURNING id",
    )
    .bind(label)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

// A newly entered DNS alias may not be in the inventory yet.
async fn shared_address(address: &str) -> bool {
    !address.is_empty()
        && runner::boxes::status()
            .await
            .is_ok_and(|status| runner::boxes::identity(&status, address).is_ok())
}

async fn attach(tx: &mut Tx<'_>, pid: Uuid, machine: Uuid, packs: &[String]) -> Api<bool> {
    let (address, pooled) = sqlx::query_as::<_, (String, bool)>(
        "SELECT address,EXISTS(SELECT FROM pooled_machines WHERE id=$1)
         FROM dev_machines WHERE id=$1 FOR SHARE",
    )
    .bind(machine)
    .fetch_one(&mut **tx)
    .await?;
    if pooled || shared_address(&address).await {
        return Err(conflict(SHARED_BOX));
    }
    // Legacy labels may still need a maintenance row.
    let result = sqlx::query("WITH maintenance AS (
            INSERT INTO machine_maintenance(machine_id) VALUES($2) ON CONFLICT DO NOTHING
        ) INSERT INTO project_environments(project_id,machine_id,packs,pack_versions) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(pid).bind(machine).bind(packs).bind(runner::dev::versions(packs)).execute(&mut **tx).await?;
    Ok(result.rows_affected() == 1)
}

// Only an explicit dev setup creates project settings. Ordinary test loans
// never visit this path. Recover any dormant scripts and add-ons in place.
async fn prepare_dev(
    tx: &mut Tx<'_>,
    pid: Uuid,
    machine: Uuid,
    state: &std::path::Path,
) -> Api<()> {
    #[derive(sqlx::FromRow)]
    struct Candidate {
        #[sqlx(flatten)]
        dev: runner::dev::Machine,
        peer_id: String,
    }
    let candidate = sqlx::query_as::<_, Candidate>(
        "SELECT d.*,b.peer_id FROM dev_machines d
         JOIN box_aliases a ON a.machine_id=d.id JOIN test_boxes b ON b.machine_id=a.box_id
         WHERE d.id=$1 AND d.platform=b.platform AND b.live AND b.peer_id IS NOT NULL
         FOR SHARE OF d,b",
    )
    .bind(machine)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("Choose a current shared test box for saved checks."))?;
    if !runner::boxes::status().await.is_ok_and(|status| {
        candidate
            .dev
            .matches_peer(state, &status, &candidate.peer_id)
    }) {
        return Err(conflict(
            "The machine's Tailscale identity or test tag changed. Refresh and retry.",
        ));
    }
    sqlx::query(
        "INSERT INTO project_environments(project_id,machine_id,dev_checks) VALUES($1,$2,true)
         ON CONFLICT(project_id,machine_id) DO UPDATE SET dev_checks=true",
    )
    .bind(pid)
    .bind(machine)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// The project snapshot keeps compatibility with the CLI and old run evidence.
// Increment on a real change, even if a later edit restores the old values.
async fn activate(tx: &mut Tx<'_>, pid: Uuid, machine: Uuid, settings_changed: bool) -> Api<()> {
    sqlx::query(
        "UPDATE projects p SET dev=m.name, verify=e.verify, live_drive=e.live_drive, machine_id=m.id,
           environment_revision=environment_revision+CASE WHEN $3 OR p.machine_id<>m.id
             OR p.verify<>e.verify OR p.live_drive<>e.live_drive THEN 1 ELSE 0 END
         FROM dev_machines m JOIN dev_environments e ON e.machine_id=m.id
         WHERE e.project_id=p.id AND p.id=$1 AND e.machine_id=$2"
    ).bind(pid).bind(machine).bind(settings_changed).execute(&mut **tx).await?;
    Ok(())
}

pub async fn project_target(
    tx: &mut Tx<'_>,
    id: Uuid,
    owner: bool,
    label: &str,
    verify: &str,
    selected: Option<Uuid>,
    registration: Option<&Registration>,
) -> Api<()> {
    let machine = match (selected, registration) {
        (Some(_), Some(_)) => return Err(bad("Register a new machine or select an existing one.")),
        (_, Some(reg)) if owner => reg.register(tx).await?,
        (_, Some(_)) => return Err(denied()),
        (Some(machine), _) => machine,
        _ => legacy_target(tx, id, label, owner).await?,
    };
    if owner
        && !sqlx::query_scalar::<_, bool>("SELECT machine_id=$2 FROM projects WHERE id=$1")
            .bind(id)
            .bind(machine)
            .fetch_one(&mut **tx)
            .await?
    {
        attach(tx, id, machine, &[]).await?;
    }
    // The basic project form only shows the active check labels. Switching
    // to another configured list requires the explicit environment editor.
    let allowed = sqlx::query_scalar::<_, bool>(
        "WITH target AS (
            SELECT e.project_id,e.machine_id,named_checks='[]' OR ($3<>'' AND e.machine_id=p.machine_id) AS allowed
            FROM dev_environments e JOIN projects p ON p.id=e.project_id
            WHERE project_id=$1 AND e.machine_id=$2 FOR UPDATE OF e
        ), changed AS (
            UPDATE project_environments e SET revision=revision+(verify<>$3)::int, verify=$3
            FROM target t WHERE (e.project_id,e.machine_id)=(t.project_id,t.machine_id) AND t.allowed
        ) SELECT allowed FROM target",
    )
    .bind(id)
    .bind(machine)
    .bind(verify)
    .fetch_one(&mut **tx)
    .await?;
    if !allowed {
        return Err(bad(
            "Use Configure in Environments to switch targets or remove named checks before clearing Verification.",
        ));
    }
    activate(tx, id, machine, false).await
}

pub async fn initialize(tx: &mut Tx<'_>, id: Uuid) -> Api<()> {
    attach(tx, id, HERE, &[]).await?;
    Ok(())
}

async fn fleet(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mut inventory: Value = sqlx::query_scalar(include_str!("fleet.sql"))
        .bind(json!(runner::dev::catalog()))
        .fetch_one(&app.db)
        .await?;
    setup::describe(&mut inventory["machines"]);
    boxes::annotate_owner(&app, &mut inventory["machines"]).await?;
    crate::components::annotate(&app, &mut inventory["machines"], true).await?;
    inventory["packs"] = json!(runner::dev::catalog());
    Ok(Json(inventory))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pause {
    revision: i64,
    pause_revision: i64,
    paused: bool,
    #[serde(default)]
    pause_note: String,
}

async fn set_pause(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(edit): Json<Pause>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mut tx = app.db.begin().await?;
    let revision = pause(&mut tx, id, &edit).await?;
    tx.commit().await?;
    if revision != edit.pause_revision {
        app.changed_in(What::about(About::Machines));
    }
    Ok(Json(json!({"ok":true})))
}

async fn pause(tx: &mut Tx<'_>, id: Uuid, edit: &Pause) -> Api<i64> {
    let note = edit.pause_note.trim();
    if note.chars().count() > 200 || edit.pause_note.chars().any(char::is_control) {
        return Err(bad("Use a single line of up to 200 characters."));
    }
    if !edit.paused && !note.is_empty() {
        return Err(bad("Clear the maintenance note when resuming work."));
    }
    let stale = || conflict("The machine changed. Refresh the server inventory.");
    sqlx::query("SELECT id FROM dev_machines WHERE id=$1 AND revision=$2 FOR SHARE")
        .bind(id)
        .bind(edit.revision)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(stale)?;
    let revision = sqlx::query_scalar::<_, i64>(
        "UPDATE machine_maintenance SET paused=$3,pause_note=$4,
            pause_revision=pause_revision+((paused,pause_note) IS DISTINCT FROM ($3,$4))::int
         WHERE machine_id=$1 AND pause_revision=$2 AND setup_until<=statement_timestamp() RETURNING pause_revision",
    )
    .bind(id)
    .bind(edit.pause_revision)
    .bind(edit.paused)
    .bind(note)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(stale)?;
    Ok(revision)
}

#[derive(Deserialize)]
struct EditMachine {
    revision: i64,
    registration: Option<Registration>,
    #[serde(default)]
    remove: bool,
}

// A label is not a new dev connection. Keep the machine's observation,
// add-on checks and active projects' settings revisions.
async fn rename_machine(tx: &mut Tx<'_>, id: Uuid, name: &str) -> sqlx::Result<()> {
    sqlx::query(
        "WITH renamed AS (
            UPDATE dev_machines SET name=$2 WHERE id=$1 AND name<>$2 RETURNING id
        ) UPDATE projects SET dev=$2 WHERE machine_id IN (SELECT id FROM renamed)",
    )
    .bind(id)
    .bind(name)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn edit_machine(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(edit): Json<EditMachine>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    if id == HERE {
        return Err(bad("Local belongs to this server."));
    }
    let mut tx = app.db.begin().await?;
    let (address, platform, pooled) = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT address,platform,EXISTS(SELECT FROM pooled_machines WHERE id=$1)
         FROM dev_machines WHERE id=$1 AND revision=$2 AND forgotten_at IS NULL FOR UPDATE",
    )
    .bind(id)
    .bind(edit.revision)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict("The machine changed. Refresh the server inventory."))?;
    if pooled
        && (edit.remove
            || edit
                .registration
                .as_ref()
                .is_some_and(|r| r.address != address))
    {
        return Err(conflict(
            "A shared test box cannot be forgotten or pointed at another device.",
        ));
    }
    if edit.remove {
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM project_environments WHERE machine_id=$1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
        {
            return Err(conflict(
                "Detach every project before forgetting this machine.",
            ));
        }
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM machine_work WHERE machine_id=$1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
        {
            return Err(conflict(
                "Wait for accepted work to finish before forgetting this machine.",
            ));
        }
        boxes::manage::forget_machine(&mut tx, id).await?;
    } else {
        let reg = edit
            .registration
            .ok_or_else(|| bad("Enter connection details."))?;
        reg.validate()?;
        if reg.address != address && shared_address(&reg.address).await {
            return Err(conflict(SHARED_BOX));
        }
        if platform != "unknown" && reg.platform != platform {
            return Err(bad(
                "Register a different machine to change operating systems.",
            ));
        }
        let changed = sqlx::query(
            "UPDATE dev_machines SET kind=$2,address=$3,platform=$4,runner=$5,
             revision=revision+1,observation=NULL,checked_at=NULL WHERE id=$1 AND
             (kind,address,platform,runner) IS DISTINCT FROM ($2,$3,$4,$5)",
        )
        .bind(id)
        .bind(reg.kind)
        .bind(reg.address)
        .bind(reg.platform)
        .bind(reg.runner)
        .execute(&mut *tx)
        .await?;
        rename_machine(&mut tx, id, reg.name.trim()).await?;
        if changed.rows_affected() > 0 {
            sqlx::query("UPDATE projects SET environment_revision=environment_revision+1 WHERE machine_id=$1")
                .bind(id).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    app.changed_in(What::about(About::Machines));
    Ok(Json(json!({"ok":true})))
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let (admin, mut environments, request, revision) = sqlx::query_as::<_, (bool, Value, Option<Value>, i64)>(
        "SELECT a.role='admin',(
             SELECT jsonb_agg((to_jsonb(m)-'runner')||jsonb_build_object('active',p.machine_id=m.id,
                'has_runner',m.kind='local' OR m.runner<>'' OR coalesce(m.observation->'runner'='true'::jsonb,false), 'verify',e.verify, 'named_checks',e.named_checks, 'live_drive',e.live_drive, 'packs',e.packs,
                'settings_revision',e.revision,'setup_result',(SELECT result.setup_result FROM project_environments result
                    WHERE result.project_id=e.project_id AND result.machine_id=e.machine_id
                    AND result.setup_result->>'revision'=e.revision::text),'checked_at',m.checked_at,'pack_versions',e.pack_versions,
                'revit_year',e.revit_year,'inventory',to_jsonb(i),
                'paused',s.paused,'pause_note',s.pause_note)
                ORDER BY p.machine_id=m.id DESC,m.kind<>'local',lower(m.name))
             FROM dev_environments e JOIN dev_machines m ON m.id=e.machine_id
             JOIN machine_maintenance s ON s.machine_id=m.id JOIN setup_inventory i ON i.id=m.id WHERE e.project_id=p.id
         ),r.request,coalesce(r.revision,0)
         FROM projects p JOIN members a ON a.project_id=p.id
         LEFT JOIN machine_request_details r ON r.project_id=p.id
         WHERE p.id=$1 AND a.login=$2",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    if !admin {
        return Err(denied());
    }
    setup::describe(&mut environments);
    let pool = boxes::pool(&app, id).await?;
    boxes::annotate(&mut environments, &pool);
    crate::components::annotate(&app, &mut environments, login == LOCAL).await?;
    Ok(Json(
        json!({"environments":environments,"boxes":pool,"packs":runner::dev::catalog(),
        "request":request,"request_revision":revision}),
    ))
}

// An explicit null is invalid. Only an old client can omit the whole field.
fn checks_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Change {
    Register {
        machine: Registration,
    },
    Attach {
        id: Uuid,
    },
    PrepareDev {
        id: Uuid,
    },
    Detach {
        id: Uuid,
        revision: i64,
    },
    /// The last edit wins: a `revision` sent along is not compared.
    Configure {
        id: Uuid,
        verify: String,
        #[serde(default, deserialize_with = "checks_field")]
        named_checks: Option<Value>,
        live_drive: Option<String>,
        packs: Vec<String>,
        update_pack: Option<String>,
        revit_year: Option<String>,
        activate: bool,
    },
}

async fn lock_admin(tx: &mut Tx<'_>, pid: Uuid, login: &str) -> Api<Uuid> {
    let (active, admin) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT p.machine_id,m.role='admin' FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p,m",
    )
    .bind(pid)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?;
    if !admin {
        return Err(denied());
    }
    Ok(active)
}

async fn change(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(action): Json<Change>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let active = lock_admin(&mut tx, pid, &login).await?;
    let machine = match action {
        Change::Register { machine } => {
            if login != LOCAL {
                return Err(denied());
            }
            let id = machine.register(&mut tx).await?;
            attach(&mut tx, pid, id, &[]).await?;
            id
        }
        Change::Attach { id } => {
            if login != LOCAL {
                return Err(denied());
            }
            attach(&mut tx, pid, id, &[]).await?;
            id
        }
        Change::PrepareDev { id } => {
            if login != LOCAL {
                return Err(denied());
            }
            prepare_dev(&mut tx, pid, id, &app.cfg.state).await?;
            id
        }
        Change::Detach { id, revision } => {
            if id == HERE || id == active {
                return Err(conflict("Keep Local and the active environment attached."));
            }
            sqlx::query("DELETE FROM dev_environments WHERE project_id=$1 AND machine_id=$2 AND revision=$3 RETURNING machine_id")
                .bind(pid).bind(id).bind(revision).fetch_optional(&mut *tx).await?
                .ok_or_else(||conflict("Environment changed. Refresh before detaching."))?;
            id
        }
        Change::Configure {
            id,
            verify,
            named_checks,
            live_drive,
            packs,
            update_pack,
            revit_year,
            activate: make_active,
        } => {
            let (prior, platform) = settings::load(&mut tx, pid, id)
                .await?
                .ok_or_else(crate::missing)?;
            let proposed = prior.configure(
                &platform,
                settings::Edit {
                    verify,
                    named_checks,
                    live_drive,
                    packs,
                    update_pack,
                    revit_year,
                },
            )?;
            prior
                .save(&mut tx, pid, id, &proposed, make_active || active == id)
                .await?;
            id
        }
    };
    tx.commit().await?;
    app.changed_in(What::project(pid).on(About::Machines));
    app.changed_in(What::project(pid).on(About::Settings));
    Ok(Json(json!({"id":machine})))
}

pub(crate) static PROBES: Semaphore = Semaphore::const_new(2);

async fn check(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id)): Path<(Uuid, Uuid)>,
) -> Api {
    access(&app, pid, &login, true).await?;
    probe(&app, id, Some((pid, &login))).await
}

async fn check_machine(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    probe(&app, id, None).await
}

async fn probe(app: &App, id: Uuid, project: Option<(Uuid, &str)>) -> Api {
    let machine = sqlx::query_as::<_, runner::dev::Machine>(
        "SELECT m.* FROM dev_machines m WHERE m.id=$2 AND ($1::uuid IS NULL OR EXISTS(
            SELECT 1 FROM dev_environments e WHERE e.project_id=$1 AND e.machine_id=m.id))",
    )
    .bind(project.map(|(pid, _)| pid))
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    let current = || async {
        if let Some((pid, login)) = project {
            access(app, pid, login, true).await.map_err(|e| anyhow::Error::msg(e.1))?;
        }
        anyhow::ensure!(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM dev_machines WHERE id=$1 AND revision=$2
               AND ($3::uuid IS NULL OR EXISTS(SELECT FROM dev_environments WHERE project_id=$3 AND machine_id=$1)))"
        ).bind(id).bind(machine.revision).bind(project.map(|(pid, _)| pid)).fetch_one(&app.db).await?,
            "The dev target changed.");
        Ok(())
    };
    let observation = machine.ready(app, boxes::exclusion::Work::Request, None,
        project.map(|(pid, _)| pid), false, true, current)
        .await.map_err(|e| conflict(&e.to_string()))?
        .finish(app).await.map_err(|e| conflict(&e.to_string()))?;
    if let Some((pid, login)) = project {
        access(app, pid, login, true).await?;
    }
    let mut tx = app.db.begin().await?;
    let (result, refresh) = setup::save(&mut tx, &machine, &observation, None).await?;
    tx.commit().await?;
    if refresh {
        app.changed_in(What::about(About::Machines));
    }
    // Add-on components follow the pin in the background after each Check.
    crate::components::ensure(app, machine, &observation);
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_third_probe_waits_for_a_slot() {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            return;
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await.unwrap();
        let app = crate::test_db::app(db);
        let first = PROBES.acquire().await.unwrap();
        let _second = PROBES.acquire().await.unwrap();
        let mut check = std::pin::pin!(probe(&app, HERE, None));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), &mut check)
                .await
                .is_err()
        );
        drop(first);
        assert!(check.await.unwrap().0.get("observation").is_some());
    }
}
