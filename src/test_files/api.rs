//! The screen's and `sf test-files`' requests. Members read and add; only an
//! admin replaces or removes.
use super::{Incoming, Project, commit, listing, note, remove};
use crate::{Api, ApiError, App, api::access, auth::Operator, bad, missing};
use axum::{
    Json, Router,
    body::Body,
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use uuid::Uuid;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/projects/{id}/test-files",
            get(list).put(upload).delete(delete),
        )
        .route("/api/projects/{id}/test-files/note", post(write_note))
        .route("/api/projects/{id}/test-files/content", get(download))
}

type Actor = Extension<Operator>;

/// The largest file sent in one piece.
const SMALL: i64 = 1 << 20;

#[derive(Deserialize)]
struct Named {
    path: String,
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    without_digest: bool,
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(query): Query<Listing>,
) -> Api {
    access(&app, id, &login, false).await?;
    Ok(Json(listing(&app, id, !query.without_digest).await?))
}

/// The body is the file, as large as it is.
async fn upload(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(q): Query<Named>,
    headers: HeaderMap,
    body: Body,
) -> Api {
    access(&app, id, &login, q.replace).await?;
    let expected = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    let project = Project::of(&app, id);
    let mut incoming = Incoming::new(&project, expected)?;
    let mut parts = body.into_data_stream();
    while let Some(part) = parts.next().await {
        let part = part.map_err(|_| bad("The upload was cut off. Add the file again."))?;
        incoming.push(&part)?;
    }
    let size = incoming.size;
    let sha256 = incoming.sha256();
    let kept = commit(&project, &q.path, incoming, q.replace, &login, None).await?;
    app.changed();
    Ok(Json(
        json!({"path":q.path,"size":size,"sha256":sha256,"outcome":kept}),
    ))
}

#[derive(Deserialize)]
struct Noted {
    path: String,
    note: String,
}

async fn write_note(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(q): Json<Noted>,
) -> Api {
    access(&app, id, &login, false).await?;
    note(&Project::of(&app, id), &q.path, &q.note).await?;
    app.changed();
    crate::api::ok()
}

async fn delete(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(q): Query<Named>,
) -> Api {
    access(&app, id, &login, true).await?;
    let (count, bytes) = remove(&Project::of(&app, id), &q.path).await?;
    app.changed();
    Ok(Json(json!({"removed":count,"bytes":bytes})))
}

async fn download(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(q): Query<Named>,
) -> Result<Response, ApiError> {
    access(&app, id, &login, false).await?;
    let (sha256, size): (String, i64) =
        sqlx::query_as("SELECT sha256,size FROM test_files WHERE project_id=$1 AND path=$2")
            .bind(id)
            .bind(&q.path)
            .fetch_one(&app.db)
            .await?;
    let mut file = tokio::fs::File::open(Project::of(&app, id).object(&sha256))
        .await
        .map_err(|_| missing())?;
    // A small file leaves with its headers. Streamed, its bytes would wait for
    // the client to acknowledge those, some 40 ms a file.
    let body = if size <= SMALL {
        let mut all = Vec::new();
        file.read_to_end(&mut all).await.map_err(|_| missing())?;
        Body::from(all)
    } else {
        Body::from_stream(futures_util::stream::unfold(file, |mut file| async move {
            let mut part = vec![0; 64 * 1024];
            match file.read(&mut part).await {
                Ok(0) => None,
                Ok(n) => {
                    part.truncate(n);
                    Some((Ok(part), file))
                }
                Err(e) => Some((Err(e), file)),
            }
        }))
    };
    let name = q.path.rsplit('/').next().unwrap_or_default();
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        crate::files::encoded(name)
    );
    let mut response = body.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from(size.max(0) as u64),
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}
