//! Owner-only activation. GitHub identity is confirmed outside the
//! transaction and both file and database revisions must still match.
use super::{
    Actor, Api, App, Connection, Json, LOCAL, Project, State, Tx, Uuid, bad, denied, event_input,
    intake, owner, stale,
};
use crate::{conflict, github::broker::Repository, maintenance::dashboard};
use axum::{
    extract::{Path, rejection::JsonRejection},
    http::Uri,
};
use serde::Deserialize;

pub(crate) fn current(app: &App, pin: &[u8]) -> bool {
    event_input::profile(app).is_ok_and(|p| p.pin == pin)
}

// A formerly valid installation must not resume when its old service
// settings return. Pairing changes invalidate even an unpaired profile.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    let pin = event_input::profile(app).ok().map(|p| p.pin);
    sqlx::query(
        "UPDATE maintenance_projects SET event_action='off'
        WHERE event_pin IS NOT NULL AND event_pin IS DISTINCT FROM $1",
    )
    .bind(pin)
    .execute(&app.db)
    .await?;
    Ok(())
}

pub(crate) async fn pairing_changed(app: &App) -> sqlx::Result<()> {
    // Rotate pending enable forms too, including a return to the same
    // unpaired identity, which has no on-disk pairing metadata.
    sqlx::query("UPDATE maintenance_projects SET event_action='off'")
        .execute(&app.db)
        .await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setting {
    revision: String,
    action: String,
    repository_id: Option<String>,
    installation_id: Option<String>,
}

fn invalid() -> crate::ApiError {
    bad("Check the event action, private host profile and numeric GitHub IDs.")
}

impl Setting {
    async fn check(&self, tx: &mut Tx<'_>, p: &Project, pin: Option<&[u8]>) -> Api<()> {
        sqlx::query(
            "SELECT 1 FROM maintenance_projects s WHERE s.project_id=$1
            AND event_revision(s,$2)=$3 AND (s.event_action='off')=$4",
        )
        .bind(p.id)
        .bind(pin)
        .bind(&self.revision)
        .bind(self.action != "off")
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(stale)?;
        if p.mode == "off" || p.repository.is_empty() {
            return Err(stale());
        }
        if matches!(
            self.action.as_str(),
            "prepare" | "verify_pr" | "prepare_and_verify"
        ) {
            p.require_build(&p.mode)?;
        }
        if matches!(self.action.as_str(), "verify_pr" | "prepare_and_verify") {
            p.require_local()?;
        }
        Ok(())
    }
}

pub(crate) async fn change(
    State(app): State<App>,
    actor: Actor,
    connection: Connection,
    Path(id): Path<Uuid>,
    uri: Uri,
    request: Result<Json<Setting>, JsonRejection>,
) -> Api {
    owner(actor, connection)?;
    if uri.query().is_some() {
        return Err(denied());
    }
    let Json(setting) = request.map_err(|_| invalid())?;
    let mut tx = app.db.begin().await?;
    let p = Project::lock(&mut tx, id).await?;
    if setting.action == "off" {
        if setting.repository_id.is_some() || setting.installation_id.is_some() {
            return Err(invalid());
        }
        setting.check(&mut tx, &p, None).await?;
        sqlx::query("UPDATE maintenance_projects SET event_action='off' WHERE project_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    } else {
        let profile = event_input::profile(&app).map_err(|_| invalid())?;
        let repo = setting
            .repository_id
            .as_ref()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|&n| n > 0)
            .ok_or_else(invalid)?;
        if !matches!(
            setting.action.as_str(),
            "sync" | "prepare" | "verify_pr" | "prepare_and_verify"
        ) || setting.installation_id != Some(profile.installation_id.to_string())
            || setting.repository_id != Some(repo.to_string())
        {
            return Err(invalid());
        }
        setting.check(&mut tx, &p, Some(&profile.pin)).await?;
        tx.commit().await?;
        {
            let _slot = intake::READS
                .try_acquire()
                .map_err(|_| conflict("Two projects are syncing. Try again shortly."))?;
            Repository {
                db: &app.db,
                project: id,
                revision: p.github_revision,
                name: &p.repository,
            }
            .confirm(repo, None)
            .await
            .map_err(|_| conflict("Check the numeric repository ID and GitHub read access."))?;
        }
        tx = app.db.begin().await?;
        let now = Project::lock(&mut tx, id).await?;
        setting.check(&mut tx, &now, Some(&profile.pin)).await?;
        if !current(&app, &profile.pin) {
            return Err(stale());
        }
        sqlx::query(
            "UPDATE maintenance_projects SET event_action=$2,event_repository=$3,
            event_installation=$4,event_pin=$5 WHERE project_id=$1",
        )
        .bind(id)
        .bind(&setting.action)
        .bind(repo)
        .bind(profile.installation_id)
        .bind(profile.pin)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    app.private_changed(LOCAL);
    dashboard(&app).await
}
