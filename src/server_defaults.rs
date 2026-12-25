//! Global defaults. Each value is a project's own, else the global one, else
//! the one this release suggests, and the screens say which (`Source`).
//! Model presets (models/presets.rs) and delivery defaults (api/defaults.rs)
//! are each person's own. What is here applies to the whole server and only
//! its owner sets it: draft pull requests, the team a new project starts
//! with, and command access (commands.rs).
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    denied,
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Project,
    Global,
    Suggested,
}

/// The team a new project starts with while nothing is set.
const TEAM: &str = "solo";

pub(crate) async fn team<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<String> {
    Ok(
        sqlx::query_scalar::<_, Option<String>>("SELECT team FROM server_defaults")
            .fetch_one(db)
            .await?
            .unwrap_or_else(|| TEAM.into()),
    )
}

/// What a project inherits, for the screens. `commands_default` in the state
/// has the mode itself.
pub(crate) async fn shown(db: &sqlx::PgPool) -> sqlx::Result<Value> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('draft_prs',draft_prs_on(NULL),'team',coalesce(d.team,$1),
            'sources',jsonb_build_object(
                'draft_prs',CASE WHEN d.draft_prs IS NULL THEN 'suggested' ELSE 'global' END,
                'team',CASE WHEN d.team IS NULL THEN 'suggested' ELSE 'global' END,
                'commands',CASE WHEN c.mode IS NULL THEN 'suggested' ELSE 'global' END))
         FROM server_defaults d,command_settings c",
    )
    .bind(TEAM)
    .fetch_one(db)
    .await
}

pub fn routes() -> Router<App> {
    Router::new().route("/api/server/defaults", post(set))
}

/// A field left out stays as it is. Null goes back to the suggested value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    #[serde(default, deserialize_with = "given")]
    draft_prs: Option<Option<bool>>,
    #[serde(default, deserialize_with = "given")]
    team: Option<Option<String>>,
}

/// Null is an answer. Only a field that is not there is none.
pub(crate) fn given<'de, D, T>(value: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(value).map(Some)
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(change): Json<Change>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let team = match &change.team {
        Some(Some(value)) => Some(crate::team::mode(value)?),
        _ => None,
    };
    sqlx::query(
        "UPDATE server_defaults SET draft_prs=CASE WHEN $1 THEN $2 ELSE draft_prs END,
            team=CASE WHEN $3 THEN $4 ELSE team END",
    )
    .bind(change.draft_prs.is_some())
    .bind(change.draft_prs.flatten())
    .bind(change.team.is_some())
    .bind(team)
    .execute(&app.db)
    .await?;
    app.changed();
    Ok(Json(shown(&app.db).await?))
}
