//! A project's team: Solo, Small team or Large team, and the seats each mode
//! gives (migration 0065). A seat is a numbered lane of PLN, DEV or REV, such
//! as DEV 2. Changing the mode opens lanes or drains them. A draining lane
//! takes no new turns and closes once nothing runs on it. A mode change never
//! cancels work and never deletes a chat. A chat is labelled with a seat when
//! a turn is submitted; the scheduler (src/scheduler.rs) gives the turn a
//! free seat when it starts, preferring that one, and the turn holds it
//! until it ends. A draining lane with no turn running on it closes at once.
use crate::{Api, App, api::access, auth::Operator, bad, denied};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new().route("/api/projects/{id}/team", get(show).post(set))
}

/// A mode the project accepts. An empty mode is Solo.
pub(crate) fn mode(value: &str) -> Api<&'static str> {
    match value {
        "" | "solo" => Ok("solo"),
        "small" => Ok("small"),
        "large" => Ok("large"),
        _ => Err(bad("Choose Solo, Small team or Large team.")),
    }
}

/// The mode as a sentence names it.
pub(crate) fn name(mode: &str) -> &'static str {
    match mode {
        "small" => "small team",
        "large" => "large team",
        _ => "solo",
    }
}

/// Whether the mode is a team, with more seats and full sprints.
pub(crate) fn is_team(mode: &str) -> bool {
    mode != "solo"
}

/// Take a seat for the chat's next turn: a free open seat of its role,
/// preferring the one it had. ADM chats, and roles the mode has no seat
/// for, carry none.
pub(crate) async fn seat(tx: &mut Transaction<'_, Postgres>, conversation: Uuid) -> Api<()> {
    sqlx::query("UPDATE conversations SET lane=choose_seat(id) WHERE id=$1")
        .bind(conversation)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn roster<'e>(db: impl sqlx::PgExecutor<'e>, id: Uuid) -> Api<Value> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('mode',mode,'seats',team_seats(id)) FROM projects WHERE id=$1",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    access(&app, id, &login, false).await?;
    Ok(Json(roster(&app.db, id).await?))
}

#[derive(Deserialize)]
struct Change {
    mode: String,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(change): Json<Change>,
) -> Api {
    let mode = mode(&change.mode)?;
    access(&app, id, &login, true).await?;
    let mut tx = app.db.begin().await?;
    // The project lock waits for a turn being admitted, so a new turn never
    // takes a seat that this change drains.
    sqlx::query(
        "UPDATE projects p SET mode=$2 FROM members m
         WHERE p.id=$1 AND m.project_id=p.id AND m.login=$3 AND m.role='admin'",
    )
    .bind(id)
    .bind(mode)
    .bind(&login)
    .execute(&mut *tx)
    .await?
    .rows_affected()
    .eq(&1)
    .then_some(())
    .ok_or_else(denied)?;
    let value = roster(&mut *tx, id).await?;
    tx.commit().await?;
    app.changed();
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        assert!(matches!(mode(""), Ok("solo")));
        assert!(matches!(mode("large"), Ok("large")));
        assert!(mode("team").is_err() && mode("Small").is_err());
        assert!(is_team("small") && is_team("large") && !is_team("solo"));
    }
}
