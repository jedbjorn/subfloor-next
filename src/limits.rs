//! Limits the server owner sets in Global settings → Server: how much room
//! published files get, and the share of a plan's usage that holds new work.
//! Past that share a person can let one launch or chat turn go over. Agents
//! have no way to: only the signed-in owner of the turn reaches `over`.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(sqlx::FromRow, Clone, Copy)]
pub(crate) struct Limits {
    files_gb: i32,
    kept_gb: i32,
    /// Percent of a reported usage window.
    pub reserve: i32,
}

impl Limits {
    pub(crate) async fn read<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<Self> {
        sqlx::query_as("SELECT files_gb,kept_gb,reserve FROM server_limits")
            .fetch_one(db)
            .await
    }

    /// Bytes for all published files.
    pub(crate) fn files(&self) -> i64 {
        i64::from(self.files_gb) << 30
    }

    /// Bytes for the kept ones among them.
    pub(crate) fn kept(&self) -> i64 {
        i64::from(self.kept_gb) << 30
    }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/server/limits", get(show).post(set))
        .route("/api/runs/{id}/over-reserve", post(over))
}

async fn show(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let l = Limits::read(&app.db).await?;
    Ok(Json(
        json!({"files_gb":l.files_gb,"kept_gb":l.kept_gb,"reserve":l.reserve}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    files_gb: Option<i32>,
    kept_gb: Option<i32>,
    reserve: Option<i32>,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(change): Json<Change>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mut tx = app.db.begin().await?;
    let old = sqlx::query_as::<_, Limits>(
        "SELECT files_gb,kept_gb,reserve FROM server_limits FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await?;
    let files = change.files_gb.unwrap_or(old.files_gb);
    let kept = change.kept_gb.unwrap_or(old.kept_gb);
    let reserve = change.reserve.unwrap_or(old.reserve);
    if !(50..=100).contains(&reserve) || reserve % 5 != 0 {
        return Err(bad("Choose 50 to 100 percent in steps of 5."));
    }
    if !(1..=1000).contains(&files) || !(1..=files).contains(&kept) {
        return Err(bad(
            "Choose 1 to 1000 GB, with no more for kept files than for all files.",
        ));
    }
    sqlx::query("UPDATE server_limits SET files_gb=$1,kept_gb=$2,reserve=$3")
        .bind(files)
        .bind(kept)
        .bind(reserve)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.changed_in(crate::changes::What::about(crate::changes::About::Settings));
    show(State(app), Extension(Operator(login))).await
}

/// Whether a person let this work go over the reserve.
pub(crate) async fn approved(app: &App, run: Uuid) -> sqlx::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT r.over_reserve OR coalesce(e.over_reserve,false) FROM runs r
         LEFT JOIN runs e ON e.id=r.parent_run WHERE r.id=$1",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?
    .unwrap_or(false))
}

/// Work stopped at the reserve: a person can let it continue from there.
pub(crate) async fn held(app: &App, run: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE runs SET reserve_held=true WHERE id=$1")
        .bind(run)
        .execute(&app.db)
        .await?;
    Ok(())
}

/// The person approves going over the reserve for this work. It goes back in
/// the queue and takes the step it was held at.
async fn over(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let queued = sqlx::query_scalar::<_, Uuid>(
        "UPDATE runs r SET over_reserve=true,reserve_held=false,status='queued',finished_at=NULL,
            question=NULL,progress='Queued to go over the usage reserve'
         FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.id=r.conversation_id AND c.owner_login=$2
           AND r.reserve_held AND r.status='blocked' AND NOT r.cancel_requested
           AND coalesce(r.delivery->>'stage','')<>'limited'
           AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
               AND (newer.created_at,newer.id)>(r.created_at,r.id))
           AND (r.feature_id IS NULL OR r.kind<>'sprint' OR NOT EXISTS (SELECT FROM runs o
               WHERE o.feature_id=r.feature_id AND o.kind='sprint' AND o.status IN ('queued','running')))
         RETURNING r.id",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&app.db)
    .await?;
    if queued.is_none() {
        return Err(conflict(
            "This work is no longer held at the usage reserve. Check the latest turn.",
        ));
    }
    app.changed_in(crate::changes::What::of(id).on(crate::changes::About::Queue));
    crate::scheduler::wake();
    Ok(Json(json!({"ok":true})))
}
