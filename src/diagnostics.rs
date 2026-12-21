//! Project-private, offline imports. This module has no target connection,
//! provider, job, notification or chat access.
mod schema;

use crate::{
    Api, ApiError, App,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Extension, Path, Request, State, rejection::PathRejection},
    http::{StatusCode, header},
    routing::{get, post},
};
use schema::{Clear, Import, Snapshot, Summary};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction, types::Json as DbJson};
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/projects/{id}/diagnostics",
            get(handle).layer(Extension("show")),
        )
        .route(
            "/api/projects/{id}/diagnostics/import",
            post(handle).layer(Extension("import")),
        )
        .route(
            "/api/projects/{id}/diagnostics/clear",
            post(handle).layer(Extension("clear")),
        )
}

enum Action {
    Show,
    Import(Import),
    Clear(Clear),
}

// Do not use Json's default rejection. It echoes parts of invalid payloads.
async fn decode(operation: &str, request: Request) -> Option<Action> {
    if request.uri().query().is_some()
        || request.headers().contains_key(header::CONTENT_ENCODING)
        || (operation == "import"
            && (request.headers().contains_key(header::ORIGIN)
                || request.headers().contains_key("sec-fetch-mode")))
    {
        return None;
    }
    let bytes = to_bytes(request.into_body(), schema::MAX_BYTES)
        .await
        .ok()?;
    match operation {
        "show" if bytes.is_empty() => Some(Action::Show),
        "import" => schema::parse(&bytes).map(Action::Import),
        "clear" => schema::parse(&bytes).map(Action::Clear),
        _ => None,
    }
}

fn unavailable() -> ApiError {
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Diagnostics unavailable.".into(),
    )
}

async fn handle(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Extension(operation): Extension<&'static str>,
    path: Result<Path<Uuid>, PathRejection>,
    request: Request,
) -> Api {
    let Path(project) = path.map_err(|_| bad(schema::INVALID))?;
    let owner = local && login == LOCAL;
    // Finish reading before taking database locks. Never process proxy data.
    let action = if owner {
        decode(operation, request).await
    } else {
        None
    };
    let mut tx = app.db.begin().await?;
    let result = if owner {
        apply(&mut tx, project, action).await
    } else {
        Err(denied())
    };
    let outcome = match &result {
        Ok(_) => 200,
        Err(e) => e.0.as_u16() as i16,
    };
    sqlx::query(
        "INSERT INTO diagnostics_audit(project_id,login,loopback,operation,outcome)
         VALUES($1,$2,$3,$4,$5) ON CONFLICT(slot) DO UPDATE SET
          project_id=excluded.project_id,login=excluded.login,loopback=excluded.loopback,
          operation=excluded.operation,outcome=excluded.outcome,requested_at=excluded.requested_at",
    )
    .bind(project)
    .bind(login)
    .bind(local)
    .bind(operation)
    .bind(outcome)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    result
}

// Expiry must also be enforced synchronously. A late restart or an idle
// cleanup loop must never extend the window or authorize a stale write.
async fn prune(tx: &mut Tx<'_>, project: Option<Uuid>, now: i64) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE diagnostics SET revision=gen_random_uuid(), previous_window=NULL,
            current_window=CASE WHEN current_window->'observed_at'>to_jsonb($2::bigint)
                                THEN current_window END
         WHERE ($1::uuid IS NULL OR project_id=$1)
           AND (current_window->'observed_at'<=to_jsonb($2::bigint)
                OR previous_window->'observed_at'<=to_jsonb($2::bigint))",
    )
    .bind(project)
    .bind(now - schema::RETENTION)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn expire(app: &App) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    prune(&mut tx, None, schema::now()).await?;
    sqlx::query("DELETE FROM diagnostics_audit WHERE requested_at<=now()-interval '7 days'")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

fn read(value: Value) -> Api<Snapshot> {
    schema::parse(value.to_string().as_bytes()).ok_or_else(unavailable)
}

async fn apply(tx: &mut Tx<'_>, project: Uuid, action: Option<Action>) -> Api {
    // Serialize concurrent edits and lock the grant through the audit commit.
    if sqlx::query(
        "SELECT FROM members WHERE project_id=$1 AND login='local' AND role='admin' FOR UPDATE",
    )
    .bind(project)
    .fetch_optional(&mut **tx)
    .await?
    .is_none()
    {
        return Err(denied());
    }
    let action = action.ok_or_else(|| bad(schema::INVALID))?;
    let now = schema::now();
    if let Action::Import(i) = &action
        && !i.snapshot.valid(project, now)
    {
        return Err(bad(schema::INVALID));
    }
    sqlx::query("INSERT INTO diagnostics(project_id) VALUES($1) ON CONFLICT DO NOTHING")
        .bind(project)
        .execute(&mut **tx)
        .await?;
    prune(tx, Some(project), now).await?;
    let (revision, current, previous) = sqlx::query_as::<_, (Uuid, Option<Value>, Option<Value>)>(
        "SELECT revision,current_window,previous_window FROM diagnostics WHERE project_id=$1 FOR UPDATE",
    ).bind(project).fetch_one(&mut **tx).await?;
    let write = !matches!(action, Action::Show);
    let (current, previous) = match action {
        Action::Show => (
            current.map(read).transpose()?,
            previous.map(read).transpose()?,
        ),
        Action::Clear(c) if c.revision == revision => (None, None),
        Action::Import(i) if i.revision == revision => {
            let previous = current.map(read).transpose()?;
            if previous
                .as_ref()
                .is_some_and(|s| s.observed_at >= i.snapshot.observed_at)
            {
                return Err(conflict("Import a later observation."));
            }
            (Some(i.snapshot), previous)
        }
        _ => return Err(conflict("Diagnostics changed. Refresh before continuing.")),
    };
    let revision = if write { Uuid::new_v4() } else { revision };
    let summary =
        Summary::new(project, revision, now, current, previous).ok_or_else(unavailable)?;
    if write {
        sqlx::query(
            "UPDATE diagnostics SET revision=$2, current_window=$3, previous_window=$4 WHERE project_id=$1",
        )
        .bind(project)
        .bind(revision)
        .bind(summary.current.as_ref().map(DbJson))
        .bind(summary.previous.as_ref().map(DbJson))
        .execute(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    }
    Ok(Json(json!(summary)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_window_and_retention_limits() {
        let project = Uuid::new_v4();
        let now = 1_800_000_000;
        let mut sample = json!({
            "project_id":project, "version":"0.0.9999", "observed_at":now,
            "availability":"unknown", "coverage":"unknown", "window_minutes":60,
            "errors":{"timeout":0,"upstream":0,"database":0,"application":0,"other":1_000_000}
        });
        let valid = |v: &Value| {
            schema::parse::<Snapshot>(v.to_string().as_bytes())
                .is_some_and(|s| s.valid(project, now))
        };
        assert!(valid(&sample));
        sample["observed_at"] = json!(now + 1);
        assert!(!valid(&sample));
        sample["observed_at"] = json!(now - schema::RETENTION);
        assert!(!valid(&sample));
        sample["observed_at"] = json!(now - schema::RETENTION + 1);
        assert!(valid(&sample));
        sample["window_minutes"] = json!(1);
        assert!(valid(&sample));
        sample["window_minutes"] = json!(0);
        assert!(!valid(&sample));
    }
}
