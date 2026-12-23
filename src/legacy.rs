//! Optional, explicit handoff of a curated v1 knowledge file. A preview
//! persists nothing. The operator re-sends the same bytes on confirmation.
//! A newer file from the same v1 project tops an import up (`topup`).
mod clear;
mod format;
pub(crate) mod secrets;
mod storage;
mod topup;

use crate::{
    Api, ApiError, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Extension, Path, RawQuery, Request, State, rejection::BytesRejection,
    },
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use std::{collections::HashMap, sync::LazyLock};
use uuid::Uuid;

pub(crate) type Tx<'a> = Transaction<'a, Postgres>;
type Upload = Result<Bytes, BytesRejection>;
const MAX_FILE: usize = 16 * 1024 * 1024;

/// The checklist of one v1 document: its docs, and each task's own text.
struct List {
    document: i64,
    docs: Vec<Uuid>,
    entries: Vec<(i64, String)>,
}

#[derive(Default)]
struct Rows {
    summary: Value,
    items: Vec<Value>,
    streams: Vec<Value>,
    features: Vec<Value>,
    decisions: Vec<Value>,
    documents: Vec<Value>,
    flags: Vec<Value>,
    blockers: Vec<Value>,
    links: Vec<Value>,
    skills: Vec<Value>,
    lists: Vec<List>,
    // Docs that hold a record's long text, by its v1 kind and number.
    owned: HashMap<(&'static str, i64), Vec<Uuid>>,
    // Docs added to hold long v1 text, beyond flags and checklists.
    extra: usize,
}

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/projects/{id}/legacy/preview",
            post(preview).layer(DefaultBodyLimit::max(MAX_FILE)),
        )
        .route(
            "/api/projects/{id}/legacy/import",
            post(import).layer(DefaultBodyLimit::max(MAX_FILE)),
        )
        .route("/api/projects/{id}/legacy/report", get(report))
        .route("/api/projects/{id}/legacy/undo", post(undo))
        .route(
            "/api/projects/{id}/legacy/clear-decisions",
            post(clear_decisions),
        )
        .route("/api/projects/{id}/legacy/clear-flags", post(clear_flags))
        .route_layer(middleware::from_fn(owner))
}
async fn owner(
    Extension(Operator(login)): Extension<Operator>,
    req: Request,
    next: Next,
) -> Api<Response> {
    if login != LOCAL {
        return Err(denied());
    }
    Ok(next.run(req).await)
}

// The server issues a stateless confirmation only for the validated target,
// owner grant, file and decision policy. A restart invalidates pending previews.
// Successful imports keep their original token so retry survives a restart.
fn confirmation(stamp: &[u8], file: &str, activate: bool) -> String {
    static KEY: LazyLock<Uuid> = LazyLock::new(Uuid::new_v4);
    let mut mac = Hmac::<Sha256>::new_from_slice(KEY.as_bytes()).unwrap();
    mac.update(stamp);
    mac.update(file.as_bytes());
    mac.update(&[u8::from(activate)]);
    format!("{:x}", mac.finalize().into_bytes())
}

async fn preview(
    State(app): State<App>,
    Path(pid): Path<Uuid>,
    RawQuery(query): RawQuery,
    body: Upload,
) -> Api {
    transfer(&app, pid, query, body, None).await
}
async fn import(
    State(app): State<App>,
    Path(pid): Path<Uuid>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Upload,
) -> Api {
    let token = headers
        .get("x-legacy-preview")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| bad("Preview this file before confirming the import."))?;
    transfer(&app, pid, query, body, Some(token)).await
}

async fn transfer(
    app: &App,
    pid: Uuid,
    query: Option<String>,
    body: Upload,
    confirmed: Option<&str>,
) -> Api {
    let (activate, again) = match query.as_deref() {
        None | Some("activate=false") => (false, false),
        Some("activate=true") => (true, false),
        Some("decisions=again") => (false, true),
        _ => {
            return Err(bad(
                "Use activate=true or activate=false for the reviewed decisions, or decisions=again for the ones removed in Next.",
            ));
        }
    };
    let bytes = body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError(e.status(), "The v1 knowledge file exceeds 16 MiB.".into())
        } else {
            bad("Could not read the v1 knowledge file.")
        }
    })?;
    let mut tx = app.db.begin().await?;
    let (result, imported) =
        exchange(&mut tx, pid, bytes.to_vec(), activate, again, confirmed).await?;
    tx.commit().await?;
    if imported {
        app.changed();
    }
    Ok(Json(result))
}

/// Preview (no token) or import (the preview's token) inside the caller's
/// transaction. `again` also brings back the decisions removed in Next.
/// Reports whether this call saved a new import.
pub(crate) async fn exchange(
    tx: &mut Tx<'_>,
    pid: Uuid,
    bytes: Vec<u8>,
    activate: bool,
    again: bool,
    confirmed: Option<&str>,
) -> Api<(Value, bool)> {
    if bytes.len() > MAX_FILE {
        return Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The v1 knowledge file exceeds 16 MiB.".into(),
        ));
    }
    let file = format!("{:x}", Sha256::digest(&bytes));
    let target = storage::target(tx, pid).await?;
    let mut saved = storage::latest(tx, pid).await?.filter(|r| !r.undone);
    // The same file can bring removed decisions back, once per confirmation.
    if let Some(saved) = saved.take_if(|s| {
        s.rows.summary["file_sha256"] == file && (!again || confirmed == Some(&s.token))
    }) {
        if confirmed.is_some_and(|t| t != saved.token || saved.rows.summary["activate"] != activate)
        {
            return Err(conflict(
                "This file is already imported. Review its receipt. No records were replaced.",
            ));
        }
        return Ok((saved.report(), false));
    }
    let token = match &saved {
        // Work goes on here between a preview and its confirmation. Every
        // record is compared again then, so only the import itself counts.
        Some(saved) if !activate => confirmation(saved.token.as_bytes(), &file, again),
        Some(_) => {
            return Err(bad(
                "Decisions from a newer export arrive as proposals. Accept them in Next.",
            ));
        }
        None => {
            storage::clean(tx, pid).await?;
            confirmation(&target.stamp, &file, activate)
        }
    };
    if confirmed.is_some_and(|t| t != token) {
        return Err(conflict(
            "The file, target or preview changed. Preview again before importing.",
        ));
    }
    let size = bytes.len();
    let preview_only = confirmed.is_none();
    let known = saved.as_ref().map(storage::Receipt::known);
    let (mut rows, flagged) = tokio::task::spawn_blocking(move || {
        let known = known.unwrap_or_default();
        let rows = format::decode(&bytes, activate, preview_only, &known)?;
        let flagged = preview_only.then(|| secrets::scan(&bytes));
        Ok::<_, ApiError>((rows, flagged))
    })
    .await
    .map_err(|_| bad("Could not validate this knowledge file."))??;
    rows.summary["project"] = target.project;
    rows.summary["file_sha256"] = Value::from(file);
    rows.summary["bytes"] = Value::from(size);
    if let Some(saved) = &saved {
        let plan = topup::plan(tx, pid, saved, rows, again).await?;
        if confirmed.is_some() {
            return Ok((plan.save(tx, pid, saved, &token).await?, true));
        }
        rows = Rows::default();
        (rows.summary, rows.items) = plan.listed();
    }
    if let Some(flagged) = flagged {
        // Reuse the host's decision name rule before any target IDs exist.
        let names = sqlx::query_scalar::<_, String>(
            "SELECT decision_title(body) FROM unnest($1::text[]) WITH ORDINALITY AS d(body,pos) ORDER BY pos",
        )
        .bind(rows.items.iter().filter_map(|row| row["text"].as_str()).collect::<Vec<_>>())
        .fetch_all(&mut **tx)
        .await?;
        for (row, name) in rows
            .items
            .iter_mut()
            .filter(|row| row["text"].is_string())
            .zip(names)
        {
            row["title"] = Value::String(name);
        }
        for row in &mut rows.items {
            row["id"] = Value::Null;
        }
        let mut result = rows.summary;
        result["state"] = json!("preview");
        // Where a likely secret is and what kind, never the value.
        result["flagged"] = json!(flagged);
        result["token"] = Value::from(token);
        result["id"] = Value::Null;
        result["imported_at"] = Value::Null;
        result["undone_at"] = Value::Null;
        result["can_undo"] = Value::Bool(false);
        result["items"] = Value::Array(rows.items);
        return Ok((result, false));
    }
    let receipt = storage::save(tx, pid, &rows, &token).await?;
    Ok((receipt, true))
}

/// The project's current import receipt, if any.
pub(crate) async fn latest(tx: &mut Tx<'_>, pid: Uuid) -> Api<Option<Value>> {
    storage::target(tx, pid).await?;
    Ok(storage::latest(tx, pid).await?.map(|saved| saved.report()))
}

/// Undo the given import. Reports whether anything changed.
pub(crate) async fn undo_import(tx: &mut Tx<'_>, pid: Uuid, id: Uuid) -> Api<(Value, bool)> {
    storage::target(tx, pid).await?;
    storage::undo(tx, pid, id).await
}

async fn report(State(app): State<App>, Path(pid): Path<Uuid>, RawQuery(query): RawQuery) -> Api {
    if query.is_some() {
        return Err(bad("Open the receipt without URL parameters."));
    }
    let mut tx = app.db.begin().await?;
    storage::target(&mut tx, pid).await?;
    let receipt = storage::latest(&mut tx, pid)
        .await?
        .map(|saved| saved.report());
    tx.commit().await?;
    Ok(Json(json!({"receipt":receipt})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    id: Uuid,
}
async fn undo(
    State(app): State<App>,
    Path(pid): Path<Uuid>,
    RawQuery(query): RawQuery,
    input: Upload,
) -> Api {
    let invalid = || bad("Confirm the current import receipt to undo.");
    let bytes = input.map_err(|_| invalid())?;
    if query.is_some() || !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(invalid());
    }
    let Undo { id } = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let mut tx = app.db.begin().await?;
    let (receipt, changed) = undo_import(&mut tx, pid, id).await?;
    tx.commit().await?;
    if changed {
        app.markdown.revoke(pid, LOCAL);
        app.changed();
    }
    Ok(Json(receipt))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clear {
    /// The preview's token. Without one, nothing is removed.
    confirm: Option<String>,
}
async fn clear_decisions(
    State(app): State<App>,
    Path(pid): Path<Uuid>,
    Json(input): Json<Clear>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let (report, removed) = clear::decisions(&mut tx, pid, input.confirm.as_deref()).await?;
    tx.commit().await?;
    if removed {
        app.changed();
    }
    Ok(Json(report))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearFlags {
    confirm: Option<String>,
    /// Numbers of flags in Next that stay as they are.
    #[serde(default)]
    keep: Vec<i32>,
}
async fn clear_flags(
    State(app): State<App>,
    Path(pid): Path<Uuid>,
    Json(input): Json<ClearFlags>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let (report, removed) =
        clear::flags(&mut tx, pid, input.keep, input.confirm.as_deref()).await?;
    tx.commit().await?;
    if removed {
        app.changed();
    }
    Ok(Json(report))
}

// Only an accepted decision can supply feature context. Resolve both ends in
// the project's live import and invalidate stale editors at publication time.
pub async fn link_accepted(tx: &mut Tx<'_>, pid: Uuid, id: Uuid) -> Api<()> {
    sqlx::query(
        "WITH linked AS (
           INSERT INTO feature_decisions(feature_id,decision_id)
           SELECT f.id,d.id FROM legacy_items d
           JOIN legacy_imports i ON i.id=d.import_id
           JOIN legacy_items m ON m.import_id=i.id AND m.kind='feature'
                AND m.source_id=(d.details->>'linked_feature_id')::bigint
           JOIN features f ON f.project_id=i.project_id AND f.id=m.id
           WHERE d.id=$2 AND d.kind='decision' AND i.project_id=$1 AND i.undone_at IS NULL
           RETURNING feature_id
         ), changed AS (
           UPDATE features SET revision=revision+1,updated_at=now()
           WHERE id IN (SELECT feature_id FROM linked) RETURNING id
         )
         UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1 AND EXISTS(SELECT FROM changed)")
        .bind(pid).bind(id).execute(&mut **tx).await?;
    Ok(())
}
