//! Flat, per-run staging. Serve database snapshots by capability-checked ID,
//! independent of worktree lifetime. No arbitrary path or HTML gets app authority.
pub(crate) mod disk;
pub(crate) use disk::free_space;

use crate::limits::Limits;
use crate::runner::drive::Proof;
use crate::vault::scrub;
use crate::{
    Api, ApiError, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::{
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path as FsPath, PathBuf},
};
use tokio::{fs, io::AsyncReadExt};
use uuid::Uuid;

const MIB: u64 = 1024 * 1024;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/outputs", get(list))
        .route("/api/outputs/usage", get(usage))
        .route("/api/outputs/disk", post(disk::report))
        .route("/api/outputs/{id}", get(open))
        .route("/api/outputs/{id}/keep", post(keep))
}

// Count stored bytes, including any awaiting the existing expiry sweep.
// The two sums match the partial indexes and octet_length doesn't fetch
// external TOAST data.
async fn totals(db: &mut PgConnection) -> sqlx::Result<(i64, i64)> {
    let (temporary, kept) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT (SELECT coalesce(sum(octet_length(bytes)),0) FROM outputs
                   WHERE bytes IS NOT NULL AND kept_at IS NULL),
                (SELECT coalesce(sum(octet_length(bytes)),0) FROM outputs
                   WHERE kept_at IS NOT NULL)",
    )
    .fetch_one(db)
    .await?;
    Ok((temporary + kept, kept))
}

// All growing writes take the same transaction lock before measuring. Use a
// separate statement for a fresh snapshot after a concurrent writer commits.
async fn budget(tx: &mut PgConnection) -> sqlx::Result<(i64, i64)> {
    sqlx::query("SELECT pg_advisory_xact_lock(1820103372)")
        .execute(&mut *tx)
        .await?;
    let (used, kept) = totals(tx).await?;
    let limits = Limits::read(tx).await?;
    Ok((limits.files() - used, limits.kept() - kept))
}

async fn usage(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mut db = app.db.acquire().await?;
    let (bytes, kept_bytes) = totals(&mut db).await?;
    let limits = Limits::read(&mut *db).await?;
    Ok(Json(json!({
        "bytes":bytes, "limit":limits.files(), "kept_bytes":kept_bytes, "kept_limit":limits.kept()
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filters {
    kind: Option<String>,
    status: Option<String>,
    sort: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Query(q): Query<Filters>,
) -> Api {
    let limit = q.limit.unwrap_or(40);
    if !(1..=50).contains(&limit)
        || !matches!(
            q.kind.as_deref(),
            None | Some("image" | "video" | "deck" | "markdown")
        )
        || !matches!(
            q.status.as_deref(),
            None | Some("kept" | "expiring" | "day")
        )
        || !matches!(
            q.sort.as_deref(),
            None | Some("recent" | "expires" | "size")
        )
    {
        return Err(bad(
            "Choose a supported filter, order and page size from 1 to 50.",
        ));
    }
    let page = sqlx::query_scalar(include_str!("outputs.sql"))
        .bind(project)
        .bind(login)
        .bind(q.kind)
        .bind(q.status)
        .bind(q.sort)
        .bind(i64::from(limit))
        .bind(i64::from(q.offset.unwrap_or_default()))
        .fetch_one(&app.db)
        .await?;
    Ok(Json(page))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retention {
    keep: bool,
    kept_at: Option<String>,
    #[serde(default)]
    confirm_expired: bool,
}

async fn keep(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(request): Json<Retention>,
) -> Api {
    if request.keep == request.kept_at.is_some() || (request.keep && request.confirm_expired) {
        return Err(bad(
            "Release requires the current Keep date. Refresh the output.",
        ));
    }
    let mut tx = app.db.begin().await?;
    let current = sqlx::query_scalar::<_, Value>(
        "SELECT output_info(o.id,o.name,o.kind,o.expires_at,o.kept_at,o.drive_round,
                octet_length(o.bytes),r.status NOT IN ('queued','running'))
         FROM outputs o JOIN runs r ON r.id=o.run_id
         JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE o.id=$1 AND c.owner_login=$2 FOR UPDATE OF o FOR SHARE OF m",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    let held = current["kept_at"].as_str();
    if held.is_some() == request.keep {
        // A retry can observe its own successful write, even after expiry.
        return Ok(Json(current));
    }
    if request.keep {
        if current["evidence"] == true {
            return Err(conflict(
                "Evidence of a feature has no Keep. Download a copy.",
            ));
        }
        if current["expired"] == true {
            return Err(gone());
        }
        if current["can_keep"] != true {
            return Err(conflict(
                "Wait for this run to finish before keeping the file.",
            ));
        }
        // A value stored after publication can still be inside this file.
        let text = sqlx::query_scalar::<_, Option<Vec<u8>>>(
            "SELECT CASE WHEN kind IN ('markdown','deck') THEN bytes END FROM outputs WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if text.is_some_and(|b| scrub::contains_secret(&String::from_utf8_lossy(&b))) {
            return Err(conflict(scrub::BLOCKED));
        }
        let (space, allowance) = budget(&mut tx).await?;
        if space < 0 {
            return Err(conflict(
                "The server is over its file limit. Download this file, or raise the limit in Global settings → Server.",
            ));
        }
        if current["size"].as_i64().unwrap() > allowance {
            return Err(conflict(
                "Keeping this file would exceed the limit for kept files. Release another one, or raise the limit in Global settings → Server.",
            ));
        }
    } else if held != request.kept_at.as_deref() {
        return Err(conflict(
            "This file was kept again. Refresh before releasing it.",
        ));
    }

    // Recheck the clock *after* waiting for the row, membership and quota.
    // A crossing during Release cannot silently turn a return to the original
    // deadline into immediate loss. Use one timestamp for both decisions.
    let result = sqlx::query_scalar::<_, Value>(
        "UPDATE outputs SET kept_at=CASE WHEN $2 THEN statement_timestamp() END,
            bytes=CASE WHEN expires_at>statement_timestamp() THEN bytes END
         WHERE id=$1 AND (expires_at>statement_timestamp() OR $3)
         RETURNING output_info(id,name,kind,expires_at,kept_at,drive_round,octet_length(bytes),true)",
    )
    .bind(id)
    .bind(request.keep)
    .bind(request.confirm_expired)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| if request.keep { gone() } else {
        conflict("The original expiry has passed. Refresh and confirm to remove this file immediately.")
    })?;
    tx.commit().await?;
    if result["expired"] == true {
        app.markdown.release_output(id);
    }
    app.private_changed(&login);
    Ok(Json(result))
}

fn format(name: &str) -> Option<(&'static str, &'static str)> {
    Some(
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" => ("image", "image/png"),
            "webp" => ("image", "image/webp"),
            "jpg" | "jpeg" => ("image", "image/jpeg"),
            "gif" => ("image", "image/gif"),
            "mp4" => ("video", "video/mp4"),
            "webm" => ("video", "video/webm"),
            "md" | "markdown" => ("markdown", "text/plain; charset=utf-8"),
            "html" | "htm" => ("deck", "text/html; charset=utf-8"),
            _ => return None,
        },
    )
}

fn directory(path: &FsPath) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}
fn at(file: &std::fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

// Keep proof files distinct from ordinary developer attachments. Validate
// again on the server, including replies from a paired runner. No active
// document types or paths from the dev machine are accepted here.
pub(crate) fn proof_format(name: &str, data: &[u8]) -> Option<(&'static str, &'static str)> {
    if name.is_empty()
        || name.len() > 180
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return None;
    }
    let (kind, mime) = format(name)?;
    let supported = match mime {
        "image/png" => data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16) == Some(b"IHDR"),
        "image/jpeg" => data.starts_with(b"\xff\xd8\xff"),
        "image/gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        "image/webp" => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
        "video/webm" => data.starts_with(b"\x1a\x45\xdf\xa3"),
        "video/mp4" => data.get(4..8) == Some(b"ftyp"),
        _ => false,
    };
    supported.then_some((kind, mime))
}

pub(crate) async fn proofs(
    app: &App,
    run: Uuid,
    round: usize,
    files: Vec<(String, Vec<u8>)>,
    acceptance: Option<Uuid>,
) -> anyhow::Result<(Vec<Proof>, bool)> {
    let mut tx = app.db.begin().await?;
    let mut skipped = false;
    let mut saved = Vec::new();
    let (mut remaining, _) = budget(&mut tx).await?;
    for (name, data) in files {
        let Some((kind, mime)) = proof_format(&name, &data) else {
            skipped = true;
            continue;
        };
        let size = data.len() as i64;
        if size > remaining {
            skipped = true;
            continue;
        }
        let name = match acceptance {
            Some(id) => format!("integration-{id}-{name}"),
            None => format!("drive-{round}-{name}"),
        };
        let (id, sha256) = sqlx::query_as::<_, (Uuid, String)>(
            "INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,drive_round,acceptance_id)
            VALUES($1,$2,$3,$4,$5,statement_timestamp()+interval '72 hours',$6,$7) RETURNING id,encode(sha256(bytes),'hex')",
        )
        .bind(run)
        .bind(&name)
        .bind(kind)
        .bind(mime)
        .bind(data)
        .bind(i32::try_from(round)?)
        .bind(acceptance)
        .fetch_one(&mut *tx)
        .await?;
        remaining -= size;
        saved.push(Proof {
            id,
            name,
            kind: kind.into(),
            sha256,
        });
    }
    tx.commit().await?;
    Ok((saved, skipped))
}

/// Where a turn puts the files it hands to the person.
pub(crate) fn staging(tree: &FsPath, rid: Uuid) -> PathBuf {
    tree.join(".subfloor-outputs").join(rid.to_string())
}

/// Stands in for the checkout of a chat whose Asks read the project's own
/// folder: nothing is ever put into that one. Like a checkout it keeps what a
/// turn could not hand over.
pub(crate) fn aside(chat: Uuid) -> Option<PathBuf> {
    Some(
        crate::runner::state()?
            .join("asides")
            .join(chat.to_string()),
    )
}

/// Remove it when nothing is left in it.
pub(crate) async fn clear_aside(folder: &FsPath) {
    crate::benchmarks::unused(folder);
    let _ = fs::remove_dir(folder.join(".subfloor-outputs")).await;
    let _ = fs::remove_dir(folder).await;
}

/// Remove those of all other chats.
pub(crate) async fn sweep_aside(recent: &[Uuid]) {
    let Some(root) = crate::runner::state().map(|s| s.join("asides")) else {
        return;
    };
    let Ok(mut list) = fs::read_dir(root).await else {
        return;
    };
    while let Ok(Some(entry)) = list.next_entry().await {
        if !recent
            .iter()
            .any(|id| entry.file_name() == id.to_string().as_str())
        {
            let _ = fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// That folder for an Ask, whose project files stay read-only: made here,
/// and the only place it can write. None when an earlier
/// turn left something else in its place, such as a link out of the checkout.
pub(crate) fn prepare(tree: &FsPath, rid: Uuid) -> Option<PathBuf> {
    let make = |parent: &std::fs::File, name: &str| {
        match std::fs::create_dir(at(parent).join(name)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        directory(&at(parent).join(name))
    };
    let tree = tree.canonicalize().ok()?;
    let parent = make(&directory(&tree).ok()?, ".subfloor-outputs").ok()?;
    make(&parent, &rid.to_string()).ok()?;
    Some(staging(&tree, rid))
}

pub async fn publish(app: &App, tree: &FsPath, rid: Uuid) -> anyhow::Result<()> {
    let root = directory(tree)?;
    let parent = match directory(&at(&root).join(".subfloor-outputs")) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let folder = match directory(&at(&parent).join(rid.to_string())) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut list = fs::read_dir(at(&folder)).await?;
    // A file is whole in memory on its way to the database.
    let room = crate::scheduler::memory::room() as u64;
    let mut skipped = false;
    let mut blocked = false;
    // Published anyway: the person can still preview or download them.
    let mut unreadable = Vec::new();
    while let Some(entry) = list.next_entry().await? {
        let Ok(name) = entry.file_name().into_string() else {
            skipped = true;
            continue;
        };
        let Some((kind, mime)) = format(&name) else {
            skipped = true;
            continue;
        };
        if name.starts_with('.')
            || name.chars().any(|c| c.is_control())
            || !entry.file_type().await?.is_file()
        {
            skipped = true;
            continue;
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())
            .await?;
        let meta = file.metadata().await?;
        let max = if kind == "markdown" { MIB } else { room };
        if meta.nlink() != 1 || !meta.is_file() || meta.len() == 0 || meta.len() > max {
            skipped = true;
            continue;
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(max + 1).read_to_end(&mut bytes).await?;
        if bytes.len() as u64 != meta.len() {
            skipped = true;
            continue;
        }
        // Text outputs are artifacts: refuse rather than rewrite. The file
        // stays where it is. Images and video are not scanned.
        if matches!(kind, "markdown" | "deck")
            && scrub::contains_secret(&String::from_utf8_lossy(&bytes))
        {
            // Noted as a finding too; the refusal is unchanged.
            crate::vault::detect::seen(
                crate::vault::detect::At::new(
                    "kept output",
                    crate::vault::detect::Direction::Model,
                )
                .scope(crate::vault::detect::Scope::run(rid))
                .detail(name.as_str()),
                &String::from_utf8_lossy(&bytes),
            );
            blocked = true;
            continue;
        }
        if kind == "markdown"
            && !crate::markdown::instruction_file(&name)
            && let Some(reason) = crate::markdown::unreadable(&bytes)
        {
            unreadable.push((name.clone(), reason));
        }
        // Never hold the host budget while reading untrusted worktree files.
        // Remove a staging file only after its individual commit succeeds.
        let mut tx = app.db.begin().await?;
        let (remaining, _) = budget(&mut tx).await?;
        if meta.len() > remaining.max(0) as u64 {
            skipped = true;
            continue;
        }
        sqlx::query("INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
            VALUES($1,$2,$3,$4,$5,statement_timestamp()+ CASE WHEN $3 IN ('image','video') THEN interval '72 hours' ELSE interval '7 days' END)")
            .bind(rid).bind(&name).bind(kind).bind(mime).bind(bytes).execute(&mut *tx).await?;
        tx.commit().await?;
        fs::remove_file(entry.path()).await?;
    }
    let _ = fs::remove_dir(at(&parent).join(rid.to_string())).await;
    anyhow::ensure!(!blocked, scrub::BLOCKED);
    if let Some((name, reason)) = unreadable.first() {
        anyhow::bail!("{name} won't open in MD Converter. {reason}");
    }
    anyhow::ensure!(
        !skipped,
        "Some files are of an unsupported kind, or the server has no room for them. They remain in the chat's output folder"
    );
    Ok(())
}

pub async fn expire(app: &App) -> Result<(), sqlx::Error> {
    let owners = sqlx::query_scalar::<_, String>(
        "WITH expired AS (
            UPDATE outputs SET bytes=NULL WHERE kept_at IS NULL AND expires_at<=now()
                AND bytes IS NOT NULL RETURNING run_id)
         SELECT DISTINCT c.owner_login FROM expired e JOIN runs r ON r.id=e.run_id
         JOIN conversations c ON c.id=r.conversation_id",
    )
    .fetch_all(&app.db)
    .await?;
    for login in owners {
        app.private_changed(&login);
    }
    Ok(())
}

fn byte_range(raw: &str, n: usize) -> Option<(usize, usize)> {
    let (a, b) = raw.strip_prefix("bytes=")?.split_once('-')?;
    let start = if a.is_empty() {
        n.saturating_sub(b.parse().ok()?)
    } else {
        a.parse().ok()?
    };
    let end = if b.is_empty() || a.is_empty() {
        n.checked_sub(1)?
    } else {
        b.parse::<usize>().ok()?.min(n.checked_sub(1)?)
    };
    (start <= end).then_some((start, end))
}

fn gone() -> ApiError {
    ApiError(
        StatusCode::GONE,
        "This output has expired. The run summary is still available.".into(),
    )
}

async fn open(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    method: Method,
    h: HeaderMap,
) -> Api<Response> {
    let (kind,mime,size)=sqlx::query_as::<_,(String,String,Option<i32>)>("SELECT o.kind,o.mime,
        CASE WHEN o.kept_at IS NOT NULL OR o.expires_at>now() THEN octet_length(o.bytes) END FROM outputs o JOIN runs r ON r.id=o.run_id
        JOIN conversations c ON r.conversation_id=c.id JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
        WHERE o.id=$1 AND c.owner_login=$2").bind(id).bind(&login).fetch_one(&app.db).await?;
    let size = size.ok_or_else(gone)? as usize;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, mime.parse().unwrap());
    headers.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY,if kind=="deck"{
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
    }else{"sandbox; default-src 'none'; frame-ancestors 'self'"}.parse().unwrap());
    let (code, start, len) = if let Some(range) = h.get(header::RANGE).filter(|_| kind == "video") {
        let Some((start, end)) = range.to_str().ok().and_then(|r| byte_range(r, size)) else {
            headers.insert(
                header::CONTENT_RANGE,
                format!("bytes */{size}").parse().unwrap(),
            );
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response());
        };
        headers.insert(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{size}").parse().unwrap(),
        );
        (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
    } else {
        (StatusCode::OK, 0, size)
    };
    if method == Method::HEAD {
        headers.insert(header::CONTENT_LENGTH, len.to_string().parse().unwrap());
        return Ok((code, headers).into_response());
    }
    let bytes = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT substring(o.bytes FROM $2 FOR $3) FROM outputs o JOIN runs r ON r.id=o.run_id
         JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE o.id=$1 AND c.owner_login=$4 AND (o.kept_at IS NOT NULL OR o.expires_at>now())
            AND o.bytes IS NOT NULL",
    )
    .bind(id)
    .bind(start as i32 + 1)
    .bind(len as i32)
    .bind(login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(gone)?;
    Ok((code, headers, bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        assert_eq!(byte_range("bytes=2-22", 8), Some((2, 7)));
        assert_eq!(byte_range("bytes=-3", 8), Some((5, 7)));
        assert_eq!(byte_range("bytes=0-", 8), Some((0, 7)));
        for range in [
            "bytes=8-",
            "bytes=5-3",
            "bytes=-0",
            "bytes=-",
            "bytes=1-2,3-4",
            "garbage",
        ] {
            assert!(byte_range(range, 8).is_none());
        }
    }
}
