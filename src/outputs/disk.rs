//! An explicit local-owner check. Nothing here runs during startup, ordinary
//! quota checks, publishing, expiration or project refresh.
use crate::limits::Limits;
use crate::{
    Api, App,
    auth::{LOCAL, LocalConnection, Operator},
    conflict, denied,
};
use axum::{
    Json,
    extract::{Extension, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::{CStr, CString},
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::fs::MetadataExt,
    },
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

static CHECK: Semaphore = Semaphore::const_new(1);
const TREES: i64 = 256;
const ENTRIES: usize = 50_000;
const DEPTH: usize = 32;
const SCAN_TIME: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    project_id: Option<Uuid>,
    #[serde(default)]
    labels: bool,
}

pub(super) async fn report(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(request): Json<Request>,
) -> Api {
    if !local || login != LOCAL {
        return Err(denied());
    }
    let permit = Arc::new(
        CHECK
            .try_acquire()
            .map_err(|_| conflict("A disk check is already running. Try again shortly."))?,
    );

    // One statement timestamp and one snapshot of both partial indexes.
    // octet_length works on the stored byte count without detoasting files.
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = '1s'")
        .execute(&mut *tx)
        .await?;
    let limits = Limits::read(&mut *tx).await?;
    let mut report = sqlx::query_scalar::<_, Value>(
        "WITH files AS (
           SELECT octet_length(bytes) AS size, expires_at,
             CASE WHEN expires_at<=statement_timestamp() THEN 'due'
                  WHEN expires_at<=statement_timestamp()+interval '24 hours' THEN 'day'
                  ELSE 'later' END AS period
           FROM outputs WHERE bytes IS NOT NULL AND kept_at IS NULL
           UNION ALL
           SELECT octet_length(bytes),NULL,'kept' FROM outputs WHERE kept_at IS NOT NULL
         )
         SELECT jsonb_build_object(
           'checked_at',statement_timestamp(),'limit',$1::bigint,'kept_limit',$2::bigint,
           'bytes',coalesce(sum(size),0),'count',count(*),
           'kept_bytes',coalesce(sum(size) FILTER (WHERE period='kept'),0),
           'kept_count',count(*) FILTER (WHERE period='kept'),
           'due_bytes',coalesce(sum(size) FILTER (WHERE period='due'),0),
           'due_count',count(*) FILTER (WHERE period='due'),
           'day_bytes',coalesce(sum(size) FILTER (WHERE period='day'),0),
           'day_count',count(*) FILTER (WHERE period='day'),
           'later_bytes',coalesce(sum(size) FILTER (WHERE period='later'),0),
           'later_count',count(*) FILTER (WHERE period='later'),
           'next_expiry',min(expires_at) FILTER (WHERE period IN ('day','later') AND expires_at<'infinity'))
         FROM files",
    )
    .bind(limits.files())
    .bind(limits.kept())
    .fetch_one(&mut *tx)
    .await?;
    // Only UUIDs derived from conversation records become directory names.
    // Ignore historical path values even when a server has moved.
    let trees = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT c.id,count(*) OVER () FROM conversations c
         WHERE EXISTS (SELECT FROM runs r WHERE r.conversation_id=c.id
                       AND r.kind IN ('build','sprint') AND r.worktree<>'')
           AND NOT EXISTS (SELECT FROM worktree_states w WHERE w.conversation_id=c.id AND w.restored_at IS NULL)
         ORDER BY c.updated_at DESC,c.id LIMIT $1",
    )
    .bind(TREES)
    .fetch_all(&mut *tx)
    .await?;
    let count = trees.first().map_or(0, |row| row.1);
    // Some database roles cannot read the database size. Keep quota details
    // usable in that case, and release the connection before touching disk.
    let database = sqlx::query_scalar::<_, i64>("SELECT pg_database_size(current_database())")
        .fetch_one(&mut *tx)
        .await
        .ok();
    tx.rollback().await?;

    let state = app.cfg.state.clone();
    let worker_permit = Arc::clone(&permit);
    let until = Instant::now() + SCAN_TIME;
    let worker = tokio::task::spawn_blocking(move || {
        // Keep the permit if a client disconnects or a filesystem call stalls.
        let _guard = worker_permit;
        measure(&state, trees.into_iter().map(|row| row.0), until)
    });
    let (available, mut measured) = tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    measured.sort_by_key(|tree| std::cmp::Reverse(tree.bytes));
    let mut largest = Vec::new();
    if let Some(project) = request.project_id
        && !measured.is_empty()
    {
        // Check current membership after the walk. No other user's names or
        // identifiers, even for the local administrator of a shared project.
        let ids: Vec<_> = measured.iter().map(|tree| tree.id).collect();
        let own = sqlx::query_as::<_, (Uuid, String, Option<Value>)>(
            "SELECT c.id,c.title,last.work FROM conversations c
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             LEFT JOIN LATERAL (
                 SELECT jsonb_build_object('kind',coalesce(before.kind,r.kind),'work_ref',w.work_ref) AS work
                 FROM (SELECT id,kind,job_parent,live_drive FROM runs WHERE conversation_id=c.id
                       ORDER BY created_at DESC,id DESC LIMIT 1) r
                 LEFT JOIN LATERAL (
                     SELECT kind,coalesce(work_of(job_parent),id) AS work FROM runs
                     WHERE conversation_id=c.id AND live_drive IS NULL AND r.live_drive IS NOT NULL
                     ORDER BY created_at DESC,id DESC LIMIT 1
                 ) before ON true
                 JOIN work_references w ON w.run_id=coalesce(before.work,work_of(r.job_parent),r.id)
                    AND w.conversation_id=c.id AND w.project_id=c.project_id AND w.owner_login=c.owner_login
                 WHERE $4 AND w.work_ref IS NOT NULL
             ) last ON true
             WHERE c.project_id=$1 AND c.owner_login=$2 AND c.id=ANY($3)
             ORDER BY array_position($3,c.id) LIMIT 5",
        )
        .bind(project)
        .bind(LOCAL)
        .bind(&ids)
        .bind(request.labels)
        .fetch_all(&app.db)
        .await?;
        for (id, title, work) in own {
            if let Some(tree) = measured.iter().find(|tree| tree.id == id) {
                let mut row = json!({"conversation_id":id,"title":title,
                    "bytes":tree.bytes,"partial":tree.partial});
                if let Some(work) = work {
                    row["work"] = work;
                }
                largest.push(row);
            }
        }
    }
    report["database_bytes"] = json!(database);
    report["test_file_bytes"] = json!(crate::test_files::stored(&app.db).await?);
    report["state_available_bytes"] = json!(available);
    report["worktrees"] = json!({
        "count":count, "measured":measured.len(), "largest":largest,
        "bytes":measured.iter().map(|tree| tree.bytes).sum::<u64>(),
        "partial":count != measured.len() as i64 || measured.iter().any(|tree| tree.partial)
    });
    Ok(Json(report))
}

/// Disk use by project for the owner's audit: stored outputs from the
/// database, and with `walk` the same bounded worktree walk as the check
/// above. Sizes only; no names, titles or paths.
pub(crate) async fn by_project(app: &App, walk: bool) -> Api<Value> {
    let _permit = CHECK
        .try_acquire()
        .map_err(|_| conflict("A disk check is already running. Try again shortly."))?;
    let outputs = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT c.project_id,coalesce(sum(octet_length(o.bytes)),0)::bigint FROM outputs o
         JOIN runs r ON r.id=o.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE o.bytes IS NOT NULL AND c.project_id IS NOT NULL GROUP BY c.project_id",
    )
    .fetch_all(&app.db)
    .await?;
    let database = sqlx::query_scalar::<_, i64>("SELECT pg_database_size(current_database())")
        .fetch_one(&app.db)
        .await
        .ok();
    let trees = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT c.id,c.project_id FROM conversations c
         WHERE c.project_id IS NOT NULL AND EXISTS (SELECT FROM runs r WHERE r.conversation_id=c.id
                       AND r.kind IN ('build','sprint') AND r.worktree<>'')
           AND NOT EXISTS (SELECT FROM worktree_states w WHERE w.conversation_id=c.id AND w.restored_at IS NULL)
         ORDER BY c.updated_at DESC,c.id LIMIT $1",
    )
    .bind(TREES)
    .fetch_all(&app.db)
    .await?;
    let owners: std::collections::HashMap<Uuid, Uuid> = trees.iter().copied().collect();
    let state = app.cfg.state.clone();
    let until = Instant::now() + SCAN_TIME;
    let ids: Vec<Uuid> = if walk {
        trees.iter().map(|t| t.0).collect()
    } else {
        Vec::new()
    };
    let (available, measured) = tokio::time::timeout(
        Duration::from_secs(1),
        tokio::task::spawn_blocking(move || measure(&state, ids.into_iter(), until)),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let mut projects = serde_json::Map::new();
    for (project, bytes) in outputs {
        projects.insert(project.to_string(), json!({"outputs_bytes": bytes}));
    }
    for tree in &measured {
        let Some(project) = owners.get(&tree.id) else {
            continue;
        };
        let entry = projects
            .entry(project.to_string())
            .or_insert_with(|| json!({"outputs_bytes": 0}));
        let total = entry["worktree_bytes"].as_u64().unwrap_or(0) + tree.bytes;
        entry["worktree_bytes"] = json!(total);
        entry["worktrees"] = json!(entry["worktrees"].as_u64().unwrap_or(0) + 1);
        if tree.partial {
            entry["partial"] = json!(true);
        }
    }
    Ok(
        json!({"database_bytes": database, "state_available_bytes": available,
        "worktrees_measured": walk, "partial": walk && measured.len() < trees.len(),
        "projects": projects}),
    )
}

struct Tree {
    id: Uuid,
    bytes: u64,
    partial: bool,
}

struct Budget {
    until: Instant,
    left: usize,
    seen: HashSet<(u64, u64)>,
}

fn measure(
    state: &Path,
    ids: impl Iterator<Item = Uuid>,
    until: Instant,
) -> (Option<u64>, Vec<Tree>) {
    let mut budget = Budget {
        until,
        left: ENTRIES,
        seen: HashSet::new(),
    };
    let mut measured = Vec::new();
    let Ok(path) = CString::new(state.as_os_str().as_encoded_bytes()) else {
        return (None, measured);
    };
    let Ok(state) = open(None, &path, libc::O_DIRECTORY | libc::O_PATH) else {
        return (None, measured);
    };
    let available = available_space(&state);
    let Ok(root) = open(
        Some(state.as_raw_fd()),
        c"worktrees",
        libc::O_DIRECTORY | libc::O_PATH,
    ) else {
        return (available, measured);
    };
    for id in ids {
        if budget.exhausted() {
            break;
        }
        let name = CString::new(id.to_string()).expect("UUID");
        let Ok(dir) = directory(root.as_raw_fd(), &name) else {
            continue;
        };
        let mut tree = Tree {
            id,
            bytes: 0,
            partial: false,
        };
        budget.walk(dir, &mut tree, 0);
        measured.push(tree);
    }
    (available, measured)
}

/// The bytes free on the disk that holds `folder`.
pub(crate) fn free_space(folder: &std::path::Path) -> Option<u64> {
    available_space(&File::open(folder).ok()?)
}

fn available_space(state: &File) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::uninit();
    // SAFETY: fstatvfs initializes the output on success. The fd remains open.
    if unsafe { libc::fstatvfs(state.as_raw_fd(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    info.f_bavail.checked_mul(info.f_frsize)
}

// Pin every component with openat2. The canonical SF_STATE itself can be
// mounted. Nothing below it can cross a mount (including a bind mount) or
// follow a link. If unavailable, omit this measurement without a path fallback.
fn open(parent: Option<RawFd>, name: &CStr, flags: i32) -> io::Result<File> {
    // SAFETY: open_how consists of integer fields. Zero initializes reserved bits.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    if parent.is_some() {
        how.resolve |= libc::RESOLVE_NO_XDEV | libc::RESOLVE_BENEATH;
    }
    // SAFETY: name and how are valid for the duration of this syscall.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            parent.unwrap_or(libc::AT_FDCWD),
            name.as_ptr(),
            &how,
            size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat2 returned a new descriptor owned by this File.
    Ok(unsafe { File::from_raw_fd(fd as RawFd) })
}

fn directory(parent: RawFd, name: &CStr) -> io::Result<File> {
    open(
        Some(parent),
        name,
        libc::O_DIRECTORY | libc::O_NOATIME | libc::O_RDONLY,
    )
}

// std::fs::read_dir would reopen the directory without O_NOATIME.
struct Entries(*mut libc::DIR);

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: sole owner of a successful fdopendir, closed once.
        unsafe { libc::closedir(self.0) };
    }
}

impl Budget {
    fn exhausted(&self) -> bool {
        self.left == 0 || Instant::now() >= self.until
    }

    fn walk(&mut self, dir: File, tree: &mut Tree, depth: usize) {
        let fd = dir.as_raw_fd();
        // SAFETY: fdopendir owns this readable directory fd on success.
        let raw = unsafe { libc::fdopendir(fd) };
        if raw.is_null() {
            tree.partial = true;
            return;
        }
        std::mem::forget(dir);
        let entries = Entries(raw);
        while !self.exhausted() {
            // SAFETY: the live directory stream has one reader. Its NUL-terminated
            // d_name is consumed before the next readdir on this stream.
            let name = unsafe {
                *libc::__errno_location() = 0;
                let entry = libc::readdir(entries.0);
                if entry.is_null() {
                    tree.partial |= *libc::__errno_location() != 0;
                    return;
                }
                CStr::from_ptr(std::ptr::addr_of!((*entry).d_name).cast())
            };
            if name == c"." || name == c".." {
                continue;
            }
            self.left -= 1;
            // Actual provider homes live outside worktrees. Leave even a
            // misplaced local provider directory alone.
            if matches!(name.to_bytes(), b".codex" | b".claude" | b".opencode") {
                tree.partial = true;
                continue;
            }
            // O_PATH only pins metadata, even for a FIFO, socket or device.
            let Ok(file) = open(Some(fd), name, libc::O_PATH) else {
                tree.partial = true;
                continue;
            };
            let Ok(meta) = file.metadata() else {
                tree.partial = true;
                continue;
            };
            if meta.is_file() && self.seen.insert((meta.dev(), meta.ino())) {
                tree.bytes += meta.blocks() * 512;
            } else if meta.is_dir() {
                if depth < DEPTH
                    && let Ok(child) = directory(file.as_raw_fd(), c".")
                {
                    self.walk(child, tree, depth + 1);
                } else {
                    tree.partial = true;
                }
            }
        }
        tree.partial = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_respects_global_entry_budget_and_deadline() {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join("tree");
        std::fs::create_dir(&path).unwrap();
        for i in 0..5 {
            std::fs::write(path.join(i.to_string()), b"file").unwrap();
        }
        let mut budget = Budget {
            until: Instant::now() + SCAN_TIME,
            left: 3,
            seen: HashSet::new(),
        };
        let mut tree = Tree {
            id: Uuid::new_v4(),
            bytes: 0,
            partial: false,
        };
        budget.walk(File::open(&path).unwrap(), &mut tree, 0);
        assert!(tree.partial);
        assert_eq!(budget.seen.len(), 3);
        budget.left = ENTRIES;
        budget.until = Instant::now();
        tree.partial = false;
        budget.walk(File::open(&path).unwrap(), &mut tree, 0);
        assert!(tree.partial);
        assert_eq!(budget.left, ENTRIES);
    }
}
