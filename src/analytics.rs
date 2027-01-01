//! Global settings → Token analytics, after the v1 Manager's page: the tokens
//! every turn, compaction, research run and helper recorded, across every
//! project. For the server owner only. Chat titles and harness sessions are only
//! their own: another person's chats stay private and show their counts alone.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Query, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::Value;

pub fn routes() -> Router<App> {
    Router::new().route("/api/server/analytics", get(show))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    #[serde(default)]
    project: String,
    #[serde(default)]
    harness: String,
    #[serde(default)]
    model: String,
    days: Option<i32>,
    /// The browser's time zone, which says where a day starts.
    tz: Option<String>,
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(view): Query<View>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let tz = match view.tz.as_deref().unwrap_or("UTC") {
        // Chromium can send the legacy name even when PostgreSQL only has Kolkata.
        "Asia/Calcutta" => "Asia/Kolkata",
        tz => tz,
    };
    let sqlx::types::Json(value) =
        sqlx::query_scalar::<_, sqlx::types::Json<Value>>(include_str!("analytics.sql"))
            .bind(tz)
            .bind(view.days.unwrap_or(7).clamp(1, 3660))
            .bind(&view.project)
            .bind(&view.harness)
            .bind(&view.model)
            .bind(LOCAL)
            .fetch_one(&app.db)
            .await
            .map_err(|e| {
                // An unknown time zone.
                if e.as_database_error()
                    .is_some_and(|db| db.code().as_deref() == Some("22023"))
                {
                    bad("Unknown time zone.")
                } else {
                    e.into()
                }
            })?;
    Ok(Json(value))
}
