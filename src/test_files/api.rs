//! The screen's and `sf test-files`' requests. Members read and add; only an
//! admin replaces or removes.
use super::{Incoming, Names, Project, commit, listing, note, path_problem, remove};
use crate::{Api, ApiError, App, api::access, auth::Operator, bad, missing};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Extension, Path, Query, State},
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
        .route(
            "/api/projects/{id}/test-files/plan",
            // A large set names many files.
            post(plan).layer(DefaultBodyLimit::max(16 << 20)),
        )
        .route("/api/projects/{id}/test-files/note", post(write_note))
        .route("/api/projects/{id}/test-files/content", get(download))
}

type Actor = Extension<Operator>;

#[derive(Deserialize)]
struct Named {
    path: String,
    #[serde(default)]
    replace: bool,
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let admin = sqlx::query_scalar::<_, bool>(
        "SELECT role='admin' FROM members WHERE project_id=$1 AND login=$2",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    let mut listing = listing(&app, id).await?;
    listing["admin"] = json!(admin);
    Ok(Json(listing))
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
    // Refused before the bytes, where that can be told.
    if let Some(problem) = path_problem(&q.path) {
        return Err(bad(&format!("{} {problem}.", q.path)));
    }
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
struct Planned {
    path: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Plan {
    files: Vec<Planned>,
}

/// What an addition of these files would do, before any byte is sent.
async fn plan(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(plan): Json<Plan>,
) -> Api {
    access(&app, id, &login, false).await?;
    let there = Project::of(&app, id).entries().await?;
    let mut names = Names::default();
    for file in &there {
        names.add(&file.path);
    }
    let there: std::collections::HashMap<_, _> =
        there.into_iter().map(|f| (f.path, f.sha256)).collect();
    let (mut add, mut same, mut changed, mut refused) = (vec![], vec![], vec![], vec![]);
    for file in plan.files {
        if let Some(problem) = path_problem(&file.path)
            .map(str::to_owned)
            .or_else(|| names.problem(&file.path))
        {
            refused.push(json!({"path":file.path,"reason":problem}));
            continue;
        }
        names.add(&file.path);
        match there.get(&file.path) {
            Some(sha256) if *sha256 == file.sha256 => same.push(file.path),
            Some(_) => changed.push(file.path),
            None => add.push(file.path),
        }
    }
    Ok(Json(
        json!({"add":add,"same":same,"changed":changed,"refused":refused}),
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
    let file = tokio::fs::File::open(Project::of(&app, id).object(&sha256))
        .await
        .map_err(|_| missing())?;
    let parts = futures_util::stream::unfold(file, |mut file| async move {
        let mut part = vec![0; 64 * 1024];
        match file.read(&mut part).await {
            Ok(0) => None,
            Ok(n) => {
                part.truncate(n);
                Some((Ok(part), file))
            }
            Err(e) => Some((Err(e), file)),
        }
    });
    let name = q.path.rsplit('/').next().unwrap_or_default();
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        crate::files::encoded(name)
    );
    let mut response = Body::from_stream(parts).into_response();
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
