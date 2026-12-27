//! Pressing New chat.
use crate::{Api, App, auth::Operator, bad, missing};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::post,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

pub(crate) fn routes() -> Router<App> {
    Router::new().route("/api/projects/{id}/new-chat", post(open))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct New {
    role: String,
    lane: Option<i32>,
}

/// The person opened a new chat with `role`. Their last one closes out in the
/// background; this answers at once.
async fn open(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(new): Json<New>,
) -> Api {
    if !matches!(new.role.as_str(), "PLN" | "DEV" | "REV" | "ADM") {
        return Err(bad("Unknown role."));
    }
    let member = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM members WHERE project_id=$1 AND login=$2)",
    )
    .bind(project)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    if !member {
        return Err(missing());
    }
    if let Some(lane) = new.lane
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM project_seats WHERE project_id=$1 AND role=$2
                AND lane=$3 AND state='open')",
        )
        .bind(project)
        .bind(&new.role)
        .bind(lane)
        .fetch_one(&app.db)
        .await?
    {
        return Err(bad("Choose an available agent."));
    }
    if let Some(chat) =
        super::closing::last(&app, project, &login, &new.role, None, new.lane).await?
    {
        super::closing::request(&app, chat).await?;
    }
    Ok(Json(json!({"ok":true})))
}
