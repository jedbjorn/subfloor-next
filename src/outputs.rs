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
            None | Some("image" | "video" | "deck" | "markdown" | "archive")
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

const KINDS: &str = "a standalone HTML deck, Markdown, PNG, GIF, JPEG, WebP, MP4 or WebM";

fn size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < MIB => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.1} MB", b as f64 / MIB as f64),
    }
}

/// How a file came to be with the person.
#[derive(PartialEq)]
enum Saved {
    New,
    Same,
    Replaced,
}

pub(crate) async fn save_box_archive(app: &App, run: Uuid, name: &str, file: std::fs::File) -> anyhow::Result<()> {
    save(app, run, name, file, Some(("archive", "application/gzip"))).await?.map_err(anyhow::Error::msg)?;
    app.changed();
    Ok(())
}

pub(crate) async fn save_box_note(
    app: &App, run: Uuid, name: &str, scratch: &FsPath, message: &str,
) -> anyhow::Result<()> {
    use std::io::Write;
    let mut note = tempfile::NamedTempFile::new_in(scratch)?;
    note.write_all(message.as_bytes())?;
    save(app, run, name, note.reopen()?, Some(("markdown", "text/markdown")))
        .await?.map_err(anyhow::Error::msg)?;
    app.changed();
    Ok(())
}

/// Save one file of a turn for the person, or say why not. The same name again
/// in one run is the same file: a changed one takes the place of the first.
/// Also returned: what the person will find wrong with it.
async fn save(
    app: &App,
    rid: Uuid,
    name: &str,
    file: std::fs::File,
    host_format: Option<(&'static str, &'static str)>,
) -> anyhow::Result<Result<(Saved, u64, Option<String>), String>> {
    let refused = |why: String| Ok(Err(why));
    if name.starts_with('.')
        || name.len() > 180
        || (name.chars()).any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return refused("its name has to be a plain file name of up to 180 bytes".into());
    }
    let Some((kind, mime)) = host_format.or_else(|| format(name)) else {
        return refused(format!("it is not {KINDS}"));
    };
    let meta = file.metadata()?;
    // One taken out of the command's queue has no name any more.
    if meta.nlink() > 1 || !meta.is_file() {
        return refused("it is not a plain file".into());
    }
    if meta.len() == 0 {
        return refused("it is empty".into());
    }
    if kind == "markdown" && meta.len() > MIB {
        return refused(format!(
            "Markdown holds up to 1 MB, and it has {}",
            size(meta.len())
        ));
    }
    let full = || {
        refused(format!(
            "the server has no room for its {}",
            size(meta.len())
        ))
    };
    // A file is whole in memory on its way to the database.
    if meta.len() > crate::scheduler::memory::room() as u64 {
        return full();
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    let file = fs::File::from_std(file);
    file.take(meta.len() + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 != meta.len() {
        return refused("it was still being written".into());
    }
    // Text outputs are artifacts: refuse rather than rewrite. Images and
    // video are not scanned.
    if matches!(kind, "markdown" | "deck")
        && scrub::contains_secret(&String::from_utf8_lossy(&bytes))
    {
        // Noted as a finding too; the refusal is unchanged.
        crate::vault::detect::seen(
            crate::vault::detect::At::new("kept output", crate::vault::detect::Direction::Model)
                .scope(crate::vault::detect::Scope::run(rid))
                .detail(name),
            &String::from_utf8_lossy(&bytes),
        );
        return refused("it holds a secret. Take it out".into());
    }
    let unreadable = (kind == "markdown" && !crate::markdown::instruction_file(name))
        .then(|| crate::markdown::unreadable(&bytes))
        .flatten();
    // Never hold the host budget while reading untrusted worktree files.
    let mut tx = app.db.begin().await?;
    let (remaining, _) = budget(&mut tx).await?;
    let before = sqlx::query_as::<_, (Uuid, bool, bool)>(
        "SELECT id,coalesce(bytes=$3,false),
            drive_round IS NOT NULL OR acceptance_id IS NOT NULL OR kept_at IS NOT NULL
         FROM outputs WHERE run_id=$1 AND name=$2",
    )
    .bind(rid)
    .bind(name)
    .bind(&bytes)
    .fetch_optional(&mut *tx)
    .await?;
    match before {
        Some((_, true, _)) => return Ok(Ok((Saved::Same, meta.len(), unreadable))),
        Some((_, _, true)) => return refused("another file of this work has this name".into()),
        _ => {}
    }
    if meta.len() > remaining.max(0) as u64 {
        return full();
    }
    if let Some((id, ..)) = before {
        sqlx::query("DELETE FROM outputs WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
        VALUES($1,$2,$3,$4,$5,statement_timestamp()+ CASE WHEN $3 IN ('image','video') THEN interval '72 hours' ELSE interval '7 days' END)")
        .bind(rid).bind(name).bind(kind).bind(mime).bind(bytes).execute(&mut *tx).await?;
    tx.commit().await?;
    let how = match before {
        Some((id, ..)) => {
            app.markdown.release_output(id);
            Saved::Replaced
        }
        None => Saved::New,
    };
    Ok(Ok((how, meta.len(), unreadable)))
}

/// `sc output publish`: a file for the person, saved when it answers.
pub(crate) struct Publish {
    pub app: App,
    /// The row the person sees it on: the chat turn or the whole build.
    pub run: Uuid,
}

impl crate::marks::Act for Publish {
    fn word(&self) -> &'static str {
        "output"
    }
    fn help(&self) -> String {
        format!(
            "sc output publish FILE [--name NAME]   give the person this file: {KINDS}\n\
             The same name again in this work replaces the file."
        )
    }
    fn repeats(&self) -> bool {
        true
    }
    fn act(&self, mut args: crate::marks::Args) -> crate::marks::Acting<'_> {
        Box::pin(async move {
            let unclear = |why| crate::marks::unclear(why, "output");
            let word = args.text("publish and the file").map_err(unclear)?;
            if word != "publish" {
                return Err(unclear(format!("sc output has no “{word}”.")));
            }
            let named = args.option("name").map_err(unclear)?;
            let path = args.text("the file").map_err(unclear)?;
            args.end().map_err(unclear)?;
            let Some(file) = args.1 else {
                return Err(unclear("Name the file right after publish.".into()));
            };
            let own = path.rsplit('/').next().unwrap_or_default().to_owned();
            let name = named.unwrap_or(own);
            match save(&self.app, self.run, &name, file, None).await {
                Ok(Ok((how, bytes, wrong))) => {
                    let said = match how {
                        Saved::New => format!("Published {name}, {}.", size(bytes)),
                        Saved::Replaced => {
                            format!(
                                "Published {name}, {}, in place of the earlier one.",
                                size(bytes)
                            )
                        }
                        Saved::Same => {
                            return Ok(format!("{name} is published already, unchanged."));
                        }
                    };
                    let wrong = wrong.map(|w| format!("It won't open in MD Converter: {w}"));
                    Ok(crate::receipt::and(said, &wrong.unwrap_or_default()))
                }
                Ok(Err(why)) => Err(format!("{name} is not published: {why}.")),
                Err(e) => {
                    eprintln!("Could not publish an output of {}: {e:#}", self.run);
                    Err(format!(
                        "{name} is not published: the app could not save it now. Try once more."
                    ))
                }
            }
        })
    }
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
// document types or paths from the dev box are accepted here.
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
    tx: &mut PgConnection,
    run: Uuid,
    round: usize,
    files: Vec<(String, Vec<u8>)>,
    acceptance: Option<Uuid>,
) -> anyhow::Result<(Vec<Proof>, Vec<(String, String)>)> {
    let (mut saved, mut refused) = (Vec::new(), Vec::new());
    let (mut remaining, _) = budget(tx).await?;
    for (name, data) in files {
        let Some((kind, mime)) = proof_format(&name, &data) else {
            refused.push((name, "no PNG, GIF, JPEG, WebP, MP4 or WebM".into()));
            continue;
        };
        let bytes = data.len() as i64;
        if bytes > remaining {
            let why = format!("the server has no room for its {}", size(bytes as u64));
            refused.push((name, why));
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
        remaining -= bytes;
        saved.push(Proof {
            id,
            name,
            kind: kind.into(),
            sha256,
        });
    }
    Ok((saved, refused))
}

/// Stands in for the checkout of a chat whose Asks read the project's own
/// folder: nothing is ever put into that one.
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

fn made(parent: &std::fs::File, name: &str) -> io::Result<std::fs::File> {
    match std::fs::create_dir(at(parent).join(name)) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    directory(&at(parent).join(name))
}

/// Where the host puts long texts and the person's files for a turn. None
/// when an earlier turn left something else in its place, such as a link out
/// of the checkout.
pub(crate) fn shelf(tree: &FsPath) -> Option<PathBuf> {
    let tree = tree.canonicalize().ok()?;
    made(&directory(&tree).ok()?, ".subfloor-outputs").ok()?;
    Some(tree.join(".subfloor-outputs"))
}

/// The output folder of an Ask from before `sc output publish`.
pub(crate) fn prepare(tree: &FsPath, rid: Uuid) -> Option<PathBuf> {
    let shelf = shelf(tree)?;
    made(&directory(&shelf).ok()?, &rid.to_string()).ok()?;
    Some(shelf.join(rid.to_string()))
}

/// Whether this work began before the update that brought `sc output publish`
/// and `sc benchmark save`. It was told of folders instead, so those are still
/// made for it and swept when it ends.
///
/// This and all that asks it can go with the first release after Beta v1.0:
/// no work from before the update runs any more by then. With it go
/// `publish` and `prepare` here, the `folders` of `benchmarks`
/// with `ASIDE` and `unused`, and `process::older`.
pub(crate) async fn older(db: &sqlx::PgPool, rid: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT r.created_at<m.installed_on FROM runs r,_sqlx_migrations m WHERE r.id=$1 AND m.version=187",
    )
    .bind(rid)
    .fetch_optional(db)
    .await
    .inspect_err(|e| eprintln!("Could not read when {rid} began: {e}"))
    .is_ok_and(|older| older == Some(true))
}

/// Publish what a turn from before `sc output publish` left in its output
/// folder, once. What is refused stays there, and `role` hears of it next
/// time.
pub async fn publish(app: &App, tree: &FsPath, rid: Uuid, role: &str) -> anyhow::Result<()> {
    if !older(&app.db, rid).await {
        return Ok(());
    }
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
    let mut refused = Vec::new();
    // Published anyway: the person can still preview or download them.
    let mut unreadable = None;
    while let Some(entry) = list.next_entry().await? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path());
        let saved = match file {
            Ok(file) => save(app, rid, &name, file, None).await?,
            Err(_) => Err("it is not a plain file".into()),
        };
        match saved {
            // Its commit succeeded: only now the staging file goes.
            Ok((_, _, wrong)) => {
                fs::remove_file(entry.path()).await?;
                unreadable = unreadable.or(wrong.map(|reason| (name, reason)));
            }
            Err(why) => refused.push((name, why)),
        }
    }
    let _ = fs::remove_dir(at(&parent).join(rid.to_string())).await;
    if !refused.is_empty() {
        let refused = crate::receipt::refused(&refused);
        let note = format!("Not published for the person last time: {refused}.");
        crate::receipt::later(&app.db, rid, Some(role), &note).await;
        anyhow::bail!("Not saved: {refused}. They remain in the chat's output folder");
    }
    if let Some((name, reason)) = unreadable {
        anyhow::bail!("{name} won't open in MD Converter. {reason}");
    }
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
