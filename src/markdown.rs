//! MD Converter handoff. Only a source ID enters the API. Each open owns one
//! private file until close, loss of access, or the abandoned-view timeout.
use crate::{
    Api, ApiError, App,
    auth::{LocalConnection, Operator},
    bad, conflict, denied, missing,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path as FsPath, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_BYTES: i32 = 1024 * 1024;
const MAX_VIEWS: usize = 32;
const MAX_PER_USER: usize = 8;
const LIFETIME: Duration = Duration::from_secs(600);

/// What every role is told about the Markdown it saves or attaches: the
/// rules MD Converter actually enforces or renders differently. Constant, so
/// it can sit in a session's fingerprinted prefix.
#[macro_export]
macro_rules! markdown_guidance {
    () => {
        "Markdown you save to Docs or attach must open in MD Converter: any front matter a valid YAML mapping, every code fence closed, stats fences made of :::class1 to :::class4 cards, no raw HTML. AGENTS.md, CLAUDE.md and SKILL.md keep their own format.\n"
    };
}

/// Why MD Converter refuses these bytes, if it does. The one rule for the
/// handoff and for Markdown that agents write into the app.
pub(crate) fn unreadable(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_BYTES as usize {
        // Up to the next tenth, so a text just over does not read as at the limit.
        let tenths = (bytes.len() * 10).div_ceil(1 << 20);
        Some(format!(
            "This Markdown is {}.{} MiB; MD Converter opens up to 1 MiB. Split it into parts, save each as its own document and link them.",
            tenths / 10,
            tenths % 10
        ))
    } else if bytes.is_empty() {
        Some("MD Converter needs a non-empty Markdown file.".into())
    } else if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        Some("MD Converter needs UTF-8 text without NUL bytes.".into())
    } else {
        None
    }
}

/// A boot document or skill: instructions a harness reads from disk in its
/// own standard format. Shown and kept as they are, never through MD
/// Converter. `web/src/output.ts` `instructionFile` is the same rule.
pub(crate) fn instruction_file(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    [
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
        "GEMINI.md",
        "SKILL.md",
    ]
    .iter()
    .any(|file| base.eq_ignore_ascii_case(file))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/markdown/views", post(open))
        .route("/api/markdown/views/{id}/close", post(close))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Source {
    Document { document_id: Uuid, revision: i32 },
    Output { output_id: Uuid },
}

impl Source {
    // Lock membership and the source until the view is registered. A racing
    // removal then either denies the open or sees the view when it revokes.
    async fn load(self, tx: &mut sqlx::PgConnection, login: &str) -> Api<(Uuid, Vec<u8>)> {
        let (project, bytes) = match self {
            Self::Document {
                document_id,
                revision,
            } => {
                if revision < 1 {
                    return Err(bad("Choose a saved document revision."));
                }
                let (project, current, body) = sqlx::query_as::<_, (Uuid, i32, Option<String>)>(
                    "SELECT d.project_id,d.revision,
                        CASE WHEN d.revision=$3 AND octet_length(d.body)<=$4 THEN d.body END
                     FROM documents d JOIN members m USING(project_id)
                     WHERE d.id=$1 AND m.login=$2 FOR SHARE OF d,m",
                )
                .bind(document_id)
                .bind(login)
                .bind(revision)
                .bind(MAX_BYTES)
                .fetch_one(tx)
                .await?;
                if current != revision {
                    return Err(conflict(
                        "This document changed. Reopen it to see the latest revision.",
                    ));
                }
                (project, body.map(String::into_bytes))
            }
            Self::Output { output_id } => {
                let (project, kind, fresh, data) =
                    sqlx::query_as::<_, (Uuid, String, bool, Option<Vec<u8>>)>(
                    "SELECT c.project_id,o.kind,o.bytes IS NOT NULL
                            AND (o.kept_at IS NOT NULL OR o.expires_at>statement_timestamp()),
                        CASE WHEN o.kind='markdown' AND (o.kept_at IS NOT NULL OR o.expires_at>statement_timestamp())
                             AND octet_length(o.bytes)<=$3 THEN o.bytes END
                     FROM outputs o JOIN runs r ON r.id=o.run_id
                     JOIN conversations c ON r.conversation_id=c.id
                     JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
                     WHERE o.id=$1 AND c.owner_login=$2 FOR SHARE OF o,c,m",
                    )
                    .bind(output_id)
                    .bind(login)
                    .bind(MAX_BYTES)
                    .fetch_one(tx)
                    .await?;
                if kind != "markdown" {
                    return Err(bad("MD Converter can only open Markdown files."));
                }
                if !fresh {
                    return Err(ApiError(
                        StatusCode::GONE,
                        "This Markdown output is missing or expired. The run summary is still available.".into(),
                    ));
                }
                (project, data)
            }
        };
        let bytes = bytes.ok_or_else(|| {
            ApiError(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MD Converter can open up to 1 MiB. Download the source to read the full text."
                    .into(),
            )
        })?;
        if let Some(reason) = unreadable(&bytes) {
            return Err(crate::ApiError(axum::http::StatusCode::BAD_REQUEST, reason));
        }
        Ok((project, bytes))
    }
}

struct View {
    login: String,
    project: Uuid,
    remote: bool,
    source: Source,
    expires: Instant,
    file: Option<ViewFile>,
}

#[derive(Default)]
pub struct Views(Mutex<HashMap<Uuid, View>>);

// Reserve before creating anything on disk. Cancellation or a failed handoff
// releases the slot even when a blocking file operation is still completing.
struct Pending<'a> {
    views: &'a Views,
    id: Uuid,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut views = self.views.lock();
        if views.get(&self.id).is_some_and(|v| v.file.is_none()) {
            views.remove(&self.id);
        }
    }
}
impl Pending<'_> {
    fn finish(self, file: ViewFile) -> Api<Uuid> {
        self.views.lock().get_mut(&self.id).ok_or_else(denied)?.file = Some(file);
        Ok(self.id)
    }
}

impl Views {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, View>> {
        self.0.lock().expect("Markdown view registry")
    }

    fn reserve(&self, view: View) -> Api<Pending<'_>> {
        let mut views = self.lock();
        if views.len() >= MAX_VIEWS
            || views.values().filter(|v| v.login == view.login).count() >= MAX_PER_USER
        {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many Markdown views are open. Close one or try again in a few minutes.".into(),
            ));
        }
        let id = Uuid::new_v4();
        views.insert(id, view);
        Ok(Pending { views: self, id })
    }

    pub fn revoke(&self, project: Uuid, login: &str) {
        self.lock()
            .retain(|_, v| v.project != project || v.login != login);
    }

    pub fn release_output(&self, id: Uuid) {
        self.lock().retain(
            |_, view| !matches!(view.source, Source::Output { output_id } if output_id == id),
        );
    }

    pub fn disconnect(&self) {
        self.lock().retain(|_, v| !v.remote);
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    fn expire(&self, now: Instant) {
        self.lock().retain(|_, v| v.expires > now);
    }

    // Piggyback on host maintenance. No work in Postgres when nobody is
    // viewing Markdown, and at most one bounded batch for all open views.
    pub async fn maintain(&self, db: &sqlx::PgPool) -> sqlx::Result<()> {
        self.expire(Instant::now());
        let (mut ids, mut logins, mut sources, mut revisions) = (vec![], vec![], vec![], vec![]);
        for (id, view) in self.lock().iter() {
            let (source, revision) = match view.source {
                Source::Document {
                    document_id,
                    revision,
                } => (document_id, Some(revision)),
                Source::Output { output_id } => (output_id, None),
            };
            ids.push(*id);
            logins.push(view.login.clone());
            sources.push(source);
            revisions.push(revision);
        }
        if ids.is_empty() {
            return Ok(());
        }
        let stale = sqlx::query_scalar::<_, Uuid>(
            "SELECT v.id FROM unnest($1::uuid[],$2::text[],$3::uuid[],$4::int[]) v(id,login,source,rev)
             WHERE CASE WHEN v.rev IS NOT NULL THEN NOT EXISTS(
                  SELECT FROM documents d JOIN members m USING(project_id)
                  WHERE d.id=v.source AND d.revision=v.rev AND m.login=v.login)
             ELSE NOT EXISTS(
                  SELECT FROM outputs o JOIN runs r ON r.id=o.run_id
                  JOIN conversations c ON c.id=r.conversation_id
                  JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
                  WHERE o.id=v.source AND c.owner_login=v.login AND o.kind='markdown'
                    AND (o.kept_at IS NOT NULL OR o.expires_at>now()) AND o.bytes IS NOT NULL) END",
        )
        .bind(ids).bind(logins).bind(sources).bind(revisions)
        .fetch_all(db).await?;
        let mut views = self.lock();
        for id in stale {
            views.remove(&id);
        }
        Ok(())
    }
}

async fn open(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    RawQuery(query): RawQuery,
    payload: Result<Json<Source>, JsonRejection>,
) -> Api {
    if query.is_some() {
        return Err(bad("Open a Markdown view without URL parameters."));
    }
    let Json(source) = payload
        .map_err(|_| bad("Choose one saved document and revision, or one Markdown output."))?;
    let mut tx = app.db.begin().await?;
    let (project, bytes) = source.load(&mut tx, &login).await?;
    let pending = app.markdown.reserve(View {
        login,
        project,
        remote: !local,
        source,
        expires: Instant::now() + LIFETIME,
        file: None,
    })?;
    tx.commit().await?;
    if !local && app.access().host.is_none() {
        return Err(denied());
    }
    let cfg = app.cfg.clone();
    let failure = || {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Couldn't prepare a private Markdown file. Check the host’s storage and try again."
                .into(),
        )
    };
    let (file, text) = tokio::task::spawn_blocking(move || ViewFile::handoff(&cfg.state, &bytes))
        .await
        .map_err(|_| failure())?
        .map_err(|_| failure())?;
    let id = pending.finish(file)?;
    Ok(Json(json!({"id":id, "text":text})))
}

async fn close(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    RawQuery(query): RawQuery,
    Json(body): Json<Value>,
) -> Api {
    if query.is_some() || body != json!({}) {
        return Err(bad("Close a Markdown view with an empty object."));
    }
    let mut views = app.markdown.lock();
    if views.get(&id).is_none_or(|v| v.login != login) {
        return Err(missing());
    }
    views.remove(&id);
    Ok(Json(json!({"ok":true})))
}

// Anchor all child operations to the opened directory, just as output
// publishing does. Never follow a replaced directory or change its mode.
fn directory(state: &FsPath) -> io::Result<File> {
    let path = state.join("markdown-views");
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let dir = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = dir.metadata()?;
    if meta.mode() & 0o7777 != 0o700 || meta.uid() != state.metadata()?.uid() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn at(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

pub fn recover(state: &FsPath) -> io::Result<()> {
    let dir = directory(state)?;
    let owner = dir.metadata()?.uid();
    for entry in fs::read_dir(at(&dir))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(stem) = name
            .to_str()
            .and_then(|n| n.strip_prefix("view-"))
            .and_then(|n| n.strip_suffix(".md"))
        else {
            continue;
        };
        if let Ok(id) = Uuid::parse_str(stem)
            && id.get_version_num() == 4
            && id.to_string() == stem
        {
            let meta = entry.metadata()?;
            if meta.is_file()
                && meta.nlink() == 1
                && meta.uid() == owner
                && meta.mode() & 0o7777 == 0o600
            {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

struct ViewFile {
    _dir: File,
    file: File,
    path: PathBuf,
}

impl ViewFile {
    fn handoff(state: &FsPath, bytes: &[u8]) -> io::Result<(Self, String)> {
        let dir = directory(state)?;
        let path = at(&dir).join(format!("view-{}.md", Uuid::new_v4()));
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)?;
        let mut view = Self {
            _dir: dir,
            file,
            path,
        };
        view.file.write_all(bytes)?;
        view.file.rewind()?;
        let mut text = String::with_capacity(bytes.len());
        (&view.file)
            .take(bytes.len() as u64 + 1)
            .read_to_string(&mut text)?;
        if text.as_bytes() != bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((view, text))
    }
}

impl Drop for ViewFile {
    fn drop(&mut self) {
        // Never unlink an unrelated replacement, even in the private folder.
        if let Ok(meta) = self.path.symlink_metadata()
            && let Ok(original) = self.file.metadata()
            && meta.dev() == original.dev()
            && meta.ino() == original.ino()
            && let Err(e) = fs::remove_file(&self.path)
        {
            eprintln!("Markdown file cleanup failed: {}", e.kind());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converter_refusals_and_instruction_files() {
        assert_eq!(unreadable(b"# Notes\n"), None);
        assert!(unreadable(b"").is_some());
        assert!(unreadable(b"a\0b").is_some());
        assert!(unreadable(&[0xff, 0xfe]).is_some());
        assert!(unreadable(&vec![b'a'; MAX_BYTES as usize + 1]).is_some());
        for name in [
            "AGENTS.md",
            "skills/review/SKILL.md",
            "claude.md",
            r"docs\CLAUDE.local.md",
        ] {
            assert!(instruction_file(name), "{name}");
        }
        for name in ["notes.md", "SKILLS.md", "agents.md.txt", "MY-AGENTS.md"] {
            assert!(!instruction_file(name), "{name}");
        }
    }

    #[test]
    fn only_object_inputs() {
        let id = Uuid::new_v4();
        for input in [
            json!([id]),
            json!([id, 1]),
            json!({"output_id":id,"path":"x.md"}),
        ] {
            assert!(serde_json::from_value::<Source>(input).is_err());
        }
    }

    #[test]
    fn failed_read_and_replaced_file() {
        let state = tempfile::tempdir().unwrap();
        let dir = state.path().join("markdown-views");
        assert!(ViewFile::handoff(state.path(), &[0xff]).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        let (file, _) = ViewFile::handoff(state.path(), b"# Draft").unwrap();
        let name = dir.join(file.path.file_name().unwrap());
        fs::remove_file(&name).unwrap();
        fs::write(&name, "unrelated").unwrap();
        drop(file);
        assert_eq!(fs::read_to_string(name).unwrap(), "unrelated");
    }

    #[test]
    fn abandoned_views_expire_and_unpair_cancels_pending_remote_opens() {
        let state = tempfile::tempdir().unwrap();
        let views = Views::default();
        let now = Instant::now();
        let reserve = |remote| {
            views
                .reserve(View {
                    login: "local".into(),
                    project: Uuid::new_v4(),
                    remote,
                    source: Source::Output {
                        output_id: Uuid::new_v4(),
                    },
                    expires: now + LIFETIME,
                    file: None,
                })
                .ok()
                .unwrap()
        };
        let file = || ViewFile::handoff(state.path(), b"# Notes").unwrap().0;
        let count = || {
            fs::read_dir(state.path().join("markdown-views"))
                .unwrap()
                .count()
        };
        assert!(reserve(false).finish(file()).is_ok());
        assert!(reserve(true).finish(file()).is_ok());
        let pending = reserve(true);
        assert_eq!(count(), 2);
        views.disconnect();
        assert!(pending.finish(file()).is_err());
        views.expire(now + LIFETIME - Duration::from_secs(1));
        assert_eq!(count(), 1);
        views.expire(now + LIFETIME);
        assert_eq!(count(), 0);
        assert!(views.lock().is_empty());
    }
}
