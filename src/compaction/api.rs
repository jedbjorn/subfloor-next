//! The chat's status line and its Compact button.
use crate::{Api, App, auth::Operator, changes::What, conflict, missing};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde_json::json;
use uuid::Uuid;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/conversations/{cid}/context", get(show))
        .route("/api/conversations/{cid}/compact", post(compact))
}

/// Only the chat's owner, and only while they can still open its project.
async fn owned(app: &App, cid: Uuid, login: &str) -> Api<()> {
    let found = sqlx::query_scalar::<_, bool>(
        "SELECT true FROM conversations c WHERE c.id=$1 AND c.owner_login=$2
           AND (c.project_id IS NULL OR EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=$2))",
    )
    .bind(cid)
    .bind(login)
    .fetch_optional(&app.db)
    .await?;
    found.map(|_| ()).ok_or_else(missing)
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(cid): Path<Uuid>,
) -> Api {
    owned(&app, cid, &login).await?;
    Ok(Json(super::status::read(&app, cid).await?))
}

async fn compact(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(cid): Path<Uuid>,
) -> Api {
    owned(&app, cid, &login).await?;
    match super::run::request(&app, cid, &login).await? {
        Ok(id) => {
            crate::scheduler::wake();
            app.private_changed_in(&login, What::of(cid));
            Ok(Json(json!({"ok":true,"id":id})))
        }
        Err(refused) => Err(conflict(refused.text())),
    }
}
