//! One operator's Dependabot defaults, applied only to the projects reviewed.
//! This path cannot read GitHub, authorize events, grant merges or start work.
use super::*;
use serde::de::IgnoredAny;

#[derive(Serialize, Deserialize)]
pub(super) struct Roster {
    revision: String,
    mode: Option<String>,
    lead: Option<Value>,
    projects: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: Uuid,
    name: String,
    repository: String,
    dev: String,
    checked: bool,
    drive: bool,
    paused: bool,
    mode: String,
    pinned: bool,
    managed: bool,
    fresh: bool,
    events: bool,
    alerts: bool,
}

pub(super) async fn read(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    let mut db = app.db.acquire().await?;
    Ok(Json(json!(snapshot(&mut db, &login).await?)))
}

async fn snapshot(db: &mut sqlx::PgConnection, login: &str) -> sqlx::Result<Roster> {
    Ok(
        sqlx::query_scalar::<_, DbJson<Roster>>("SELECT maintenance_roster($1)")
            .bind(login)
            .fetch_one(db)
            .await?
            .0,
    )
}

// Match Project::lock's order. A new consent either finishes before this
// read or sees the edit first.
pub(super) async fn lock(tx: &mut Tx<'_>, login: &str) -> Api<Roster> {
    let ids = sqlx::query_scalar::<_, Uuid>(
        "SELECT p.id FROM projects p JOIN members m ON m.project_id=p.id
         WHERE m.login=$1 AND m.role='admin' ORDER BY p.id FOR UPDATE OF p,m",
    )
    .bind(login)
    .fetch_all(&mut **tx)
    .await?;
    own_lead(tx, login).await?;
    sqlx::query("SELECT 1 FROM maintenance_lead WHERE login=$1 FOR UPDATE")
        .bind(login)
        .execute(&mut **tx)
        .await?;
    let before = snapshot(tx, login).await?;
    if before.projects.iter().any(|p| !ids.contains(&p.id)) {
        return Err(stale());
    }
    Ok(before)
}

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Edit {
    /// The last choice wins: a `revision` sent along is not compared.
    Global {
        #[serde(default, rename = "revision")]
        _revision: IgnoredAny,
        /// The projects shown with the choice. One that joined since keeps
        /// its mode until somebody looked at it.
        projects: Option<Vec<Uuid>>,
        mode: String,
    },
    Project {
        #[serde(default, rename = "revision")]
        _revision: IgnoredAny,
        project: Uuid,
        mode: String,
    },
}

pub(super) async fn change(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(edit): Json<Edit>,
) -> Api {
    let (project, shown, mode) = match edit {
        Edit::Global { projects, mode, .. } => (None, projects, mode),
        Edit::Project { project, mode, .. } => (Some(project), None, mode),
    };
    if !matches!(
        mode.as_str(),
        "off" | "track" | "prepare" | "drive" | "inherit"
    ) {
        return Err(bad("Choose a Dependabot mode."));
    }
    let mut tx = app.db.begin().await?;
    let before = lock(&mut tx, &login).await?;
    if before.projects.is_empty()
        || project.is_some_and(|id| !before.projects.iter().any(|p| p.id == id))
    {
        return Err(denied());
    }
    let follows = project.is_none() || mode == "inherit";
    let next = match (project, mode.as_str()) {
        (Some(_), "inherit") => before.mode.as_deref(),
        (None, "inherit") => None,
        (_, value) => Some(value),
    };
    let effective = next.unwrap_or("off");
    for row in &before.projects {
        if let Some(selected) = project {
            if row.id != selected {
                continue;
            }
            if row.managed {
                return Err(conflict(
                    "Another project admin runs maintenance here. Review the project in Maintenance before taking over.",
                ));
            }
            if row.repository.is_empty() {
                return Err(bad(
                    "Connect the repository in project GitHub settings first.",
                ));
            }
        } else if row.managed
            || row.pinned
            || row.repository.is_empty()
            || row.fresh && shown.as_ref().is_some_and(|ids| !ids.contains(&row.id))
        {
            continue;
        }
        if row.mode != effective {
            let p = Project::lock(&mut tx, row.id, &login).await?;
            if matches!(effective, "prepare" | "drive") && p.require_build(effective).is_err() {
                let setup = if p.lead.is_none() {
                    "Select your maintenance lead".to_owned()
                } else if p.verify.trim().is_empty() {
                    format!("Set up a saved check on {}", row.dev)
                } else {
                    format!("Save a Live drive scenario on {}", row.dev)
                };
                return Err(bad(&format!(
                    "{} · {setup}, then review the mode again.",
                    row.name
                )));
            }
            p.set(&mut tx, effective).await?;
        }
        // A source-only change must leave policy, receipts, events and
        // notifications intact, even when pinning a matching value.
        sqlx::query(
            "INSERT INTO maintenance_projects(project_id,login,mode,follow_default)
             VALUES ($1,$2,$3,$4)
             ON CONFLICT(project_id) DO UPDATE SET follow_default=$4,login=$2,
                 revision=maintenance_projects.revision+1
             WHERE maintenance_projects.follow_default<>$4 OR maintenance_projects.login<>$2",
        )
        .bind(row.id)
        .bind(&login)
        .bind(effective)
        .bind(follows)
        .execute(&mut *tx)
        .await?;
    }
    if project.is_none() {
        sqlx::query(
            "UPDATE maintenance_lead SET default_mode=$2,default_revision=default_revision+1
             WHERE login=$1 AND default_mode IS DISTINCT FROM $2",
        )
        .bind(&login)
        .bind(next)
        .execute(&mut *tx)
        .await?;
    }
    let after = snapshot(&mut tx, &login).await?;
    tx.commit().await?;
    app.changed();
    Ok(Json(json!(after)))
}
