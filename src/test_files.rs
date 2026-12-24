//! A project's test files: inputs its tests need that do not belong in Git,
//! such as Revit families or large samples. They stay until someone removes
//! them; they are no evidence and are never committed or released.
//!
//! On this server each content is kept once, by its SHA-256, below the state
//! folder, and the database holds names, sizes and who added them. `view` is
//! the folder of hard links `SF_TEST_FILES` names for agents; checks see it
//! read-only. Machines get copies (`send`).
use crate::{Api, ApiError, App, bad, conflict, missing, runner};
use anyhow::{Context, Result};
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tokio::sync::Mutex;
use uuid::Uuid;

mod agent;
mod api;
mod send;

pub(crate) use agent::{Caller, Request};
pub(crate) use api::routes;
pub(crate) use send::{to_box, to_runner};

/// Below the server's state. `runner::confine` hides it from every harness,
/// which gets back only its own project's `view`.
pub(crate) const FOLDER: &str = "test-files";
/// Where a sandboxed check has them.
pub(crate) const MOUNT: &str = "/opt/subfloor/test-files";
pub(crate) const VARIABLE: &str = "SF_TEST_FILES";
/// The tracked list of the folders a project's checks need, one a line.
const LIST: &str = ".subfloor/test-files";
/// Free space an added file leaves for the rest of the server.
const KEEP_FREE: u64 = 1 << 30;
/// The longest name: with the folders a machine keeps them in, it still fits
/// in Windows' 260 characters.
const LONGEST: usize = 180;

/// One change of the files, the rows and the links at a time.
static CHANGING: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub(crate) struct Entry {
    pub path: String,
    pub size: i64,
    pub sha256: String,
}

/// Why `path` cannot name a test file here or on any machine, or None.
pub(crate) fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("is empty");
    }
    if path.starts_with('/') {
        return Some("must be a name inside the folder");
    }
    if path.chars().count() > LONGEST {
        return Some("is longer than 180 characters");
    }
    for part in path.split('/') {
        if matches!(part, "" | "." | "..") {
            return Some("must be a name inside the folder");
        }
        if part.len() > 255 {
            return Some("has a part that is too long");
        }
        if part
            .chars()
            .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        {
            return Some("has a character Windows does not allow");
        }
        if part.ends_with(['.', ' ']) || part.starts_with(' ') {
            return Some("has a part that begins with a space or ends in a dot or space");
        }
        let stem = part.split('.').next().unwrap_or_default();
        let stem = stem.trim_end().to_ascii_uppercase();
        let numbered = |of: &str| {
            stem.strip_prefix(of)
                .is_some_and(|n| n.len() == 1 && ("1"..="9").contains(&n))
        };
        if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || numbered("COM")
            || numbered("LPT")
        {
            return Some("has a name Windows reserves");
        }
    }
    None
}

/// Names already taken, to refuse ones that cannot live beside them on every
/// system: a file where a folder is, or a name differing only by case.
#[derive(Default)]
pub(crate) struct Names(HashMap<String, (String, bool)>);

impl Names {
    pub(crate) fn add(&mut self, path: &str) {
        let mut ends: Vec<_> = path.match_indices('/').map(|(at, _)| at).collect();
        ends.push(path.len());
        for end in ends {
            let name = &path[..end];
            self.0
                .entry(name.to_lowercase())
                .or_insert_with(|| (name.to_owned(), end == path.len()));
        }
    }

    pub(crate) fn problem(&self, path: &str) -> Option<String> {
        let mut ends: Vec<_> = path.match_indices('/').map(|(at, _)| at).collect();
        ends.push(path.len());
        for end in ends {
            let name = &path[..end];
            let Some((taken, file)) = self.0.get(&name.to_lowercase()) else {
                continue;
            };
            let last = end == path.len();
            if taken != name {
                return Some(format!("differs only by letter case from {taken}"));
            }
            if last && !file {
                return Some("is a folder there".into());
            }
            if !last && *file {
                return Some(format!("needs a folder where the file {taken} is"));
            }
        }
        None
    }
}

/// One project's test files on this server.
#[derive(Clone, Debug)]
pub(crate) struct Project {
    db: PgPool,
    state: PathBuf,
    pub id: Uuid,
}

impl Project {
    pub(crate) fn new(db: PgPool, state: PathBuf, id: Uuid) -> Self {
        Self { db, state, id }
    }

    pub(crate) fn of(app: &App, id: Uuid) -> Self {
        Self::new(app.db.clone(), app.cfg.state.clone(), id)
    }

    fn objects(&self) -> PathBuf {
        self.state.join(FOLDER).join("objects")
    }

    pub(crate) fn object(&self, sha256: &str) -> PathBuf {
        self.objects().join(sha256)
    }

    /// The folder of links, whether or not it is there.
    pub(crate) fn folder(&self) -> PathBuf {
        self.state.join(FOLDER).join(self.id.to_string())
    }

    pub(crate) async fn entries(&self) -> sqlx::Result<Vec<Entry>> {
        sqlx::query_as("SELECT path,size,sha256 FROM test_files WHERE project_id=$1 ORDER BY path")
            .bind(self.id)
            .fetch_all(&self.db)
            .await
    }

    /// The folder of links, made to hold exactly the project's test files.
    /// None: it has none.
    pub(crate) async fn view(&self) -> Result<Option<PathBuf>> {
        let _one = CHANGING.lock().await;
        self.link().await
    }

    async fn link(&self) -> Result<Option<PathBuf>> {
        let entries = self.entries().await?;
        let (view, objects) = (self.folder(), self.objects());
        let none = entries.is_empty();
        let at = view.clone();
        tokio::task::spawn_blocking(move || link(&at, &objects, &entries))
            .await?
            .context("The test files folder could not be prepared")?;
        Ok((!none).then_some(view))
    }

    /// All of them, for an agent's own command.
    pub(crate) async fn all(&self) -> Result<Option<Set>> {
        let Some(view) = self.view().await? else {
            return Ok(None);
        };
        let files = self.entries().await?;
        Ok(Some(Set {
            wanted: files.clone(),
            files,
            roots: Vec::new(),
            view,
        }))
    }

    /// What a check of `tree` in `repo` gets: all of them, or those below the
    /// folders its `.subfloor/test-files` lists. None: nothing to give.
    pub(crate) async fn checks(&self, repo: &Path, tree: &str) -> Result<Option<Set>> {
        let list = runner::tracked(repo, tree, LIST).await?;
        let roots = list.as_deref().map(listed).unwrap_or_default();
        let files = self.entries().await?;
        let mut wanted = files.clone();
        if !roots.is_empty() {
            for root in &roots {
                anyhow::ensure!(
                    files.iter().any(|f| below(&f.path, root)),
                    "{LIST} lists {root}, but the project has no test files there."
                );
            }
            wanted.retain(|f| roots.iter().any(|root| below(&f.path, root)));
        }
        if wanted.is_empty() {
            return Ok(None);
        }
        let view = self.view().await?.context("The test files changed")?;
        Ok(Some(Set {
            files,
            wanted,
            roots,
            view,
        }))
    }
}

/// The names in a `.subfloor/test-files`, one a line.
fn listed(text: &str) -> Vec<String> {
    let mut roots: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            line.trim_start_matches("./")
                .trim_end_matches('/')
                .to_owned()
        })
        .collect();
    roots.sort();
    roots.dedup();
    // One inside another adds nothing.
    let all = roots.clone();
    roots.retain(|root| !all.iter().any(|other| other != root && below(root, other)));
    roots
}

fn below(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Make `view` hold exactly these files, each a link to its object.
fn link(view: &Path, objects: &Path, entries: &[Entry]) -> io::Result<()> {
    let wanted: HashMap<PathBuf, PathBuf> = entries
        .iter()
        .map(|e| (view.join(&e.path), objects.join(&e.sha256)))
        .collect();
    let folders: HashSet<PathBuf> = wanted
        .keys()
        .flat_map(|path| path.ancestors().skip(1))
        .map(Path::to_owned)
        .collect();
    if view.is_dir() {
        prune(view, &wanted, &folders)?;
    } else if wanted.is_empty() {
        return Ok(());
    }
    let mut dirs = fs::DirBuilder::new();
    dirs.mode(0o700).recursive(true);
    dirs.create(view)?;
    for (path, object) in &wanted {
        if path.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(parent) = path.parent() {
            dirs.create(parent)?;
        }
        fs::hard_link(object, path)?;
    }
    Ok(())
}

/// Remove what is not wanted, or is another file than the wanted one.
fn prune(
    folder: &Path,
    wanted: &HashMap<PathBuf, PathBuf>,
    folders: &HashSet<PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let found = path.symlink_metadata()?;
        if found.is_dir() {
            prune(&path, wanted, folders)?;
            // A check can have it mounted: one still wanted stays itself.
            if !folders.contains(&path) {
                fs::remove_dir(&path)?;
            }
            continue;
        }
        let same = wanted
            .get(&path)
            .and_then(|object| object.metadata().ok())
            .is_some_and(|object| object.ino() == found.ino() && object.dev() == found.dev());
        if !same {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The test files a check or a machine gets.
#[derive(Debug, Clone)]
pub(crate) struct Set {
    /// Every test file of the project; a machine keeps these.
    pub files: Vec<Entry>,
    /// Those this work needs.
    pub wanted: Vec<Entry>,
    /// The listed names `wanted` is narrowed to; empty for all.
    pub roots: Vec<String>,
    pub view: PathBuf,
}

impl Set {
    /// Bubblewrap arguments: these files read-only at `MOUNT`, and the
    /// variable that names it.
    pub(crate) fn sandbox_args(&self) -> Vec<OsString> {
        let mount = Path::new(MOUNT);
        let mut args: Vec<OsString> = Vec::new();
        if self.roots.is_empty() {
            args.extend(["--ro-bind".into(), self.view.clone().into(), mount.into()]);
        } else {
            args.extend(["--tmpfs".into(), mount.into()]);
            for root in &self.roots {
                args.extend([
                    "--ro-bind".into(),
                    self.view.join(root).into(),
                    mount.join(root).into(),
                ]);
            }
            args.extend(["--remount-ro".into(), mount.into()]);
        }
        args.extend(["--setenv".into(), VARIABLE.into(), MOUNT.into()]);
        args
    }
}

/// What a turn has of them.
#[derive(Clone, Debug)]
pub(crate) struct Turn {
    pub project: Project,
    /// The folder `SF_TEST_FILES` names; none without files.
    pub view: Option<PathBuf>,
    count: usize,
}

impl Turn {
    pub(crate) async fn of(app: &App, project: Uuid) -> Result<Self> {
        let project = Project::of(app, project);
        let view = project.view().await?;
        let count = match view {
            Some(_) => project.entries().await?.len(),
            None => 0,
        };
        Ok(Self {
            project,
            view,
            count,
        })
    }

    /// The one line PLN, DEV and REV get; nothing without files.
    pub(crate) fn line(&self) -> Option<String> {
        let view = self.view.as_ref()?;
        let files = if self.count == 1 { "file" } else { "files" };
        Some(format!(
            "This project has {} test {files}, inputs its tests need that stay outside Git, in $SF_TEST_FILES ({}), read only: list them with `sc test-files list`, add one with `sc test-files add FILE --note \"...\"`, never commit them, and remove or replace one only when the person asks.",
            self.count,
            view.display()
        ))
    }
}

fn failed(what: &str, error: impl std::fmt::Display) -> ApiError {
    eprintln!("{what}: {error}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "The server could not save this file.".into(),
    )
}

/// A file on its way in, hashed as it arrives. It becomes an object only once
/// it is whole.
pub(crate) struct Incoming {
    temp: tempfile::NamedTempFile,
    hash: Sha256,
    size: u64,
    /// Where the disk was last looked at.
    looked: u64,
}

impl Incoming {
    /// `expected` bytes are on their way, when that is known.
    pub(crate) fn new(project: &Project, expected: u64) -> Api<Self> {
        let folder = project.objects();
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&folder)
            .map_err(|e| failed("Could not open the test files folder", e))?;
        room(&folder, expected)?;
        let temp = tempfile::Builder::new()
            .prefix("incoming-")
            .tempfile_in(folder)
            .map_err(|e| failed("Could not save a test file", e))?;
        Ok(Self {
            temp,
            hash: Sha256::new(),
            size: 0,
            looked: 0,
        })
    }

    pub(crate) fn push(&mut self, part: &[u8]) -> Api<()> {
        self.hash.update(part);
        self.size += part.len() as u64;
        if self.size - self.looked > 64 << 20 {
            self.looked = self.size;
            if let Some(folder) = self.temp.path().parent() {
                room(folder, 0)?;
            }
        }
        self.temp
            .write_all(part)
            .map_err(|e| failed("Could not save a test file", e))
    }

    fn sha256(&self) -> String {
        hex(&self.hash.clone().finalize())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn room(folder: &Path, more: u64) -> Api<()> {
    match crate::outputs::free_space(folder) {
        Some(free) if free < KEEP_FREE.saturating_add(more) => {
            Err(conflict("This server's disk is too full for this file."))
        }
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kept {
    Added,
    Same,
    Replaced,
}

/// Put a whole incoming file at `path`.
pub(crate) async fn commit(
    project: &Project,
    path: &str,
    incoming: Incoming,
    replace: bool,
    by: &str,
    via: Option<&str>,
) -> Api<Kept> {
    if let Some(problem) = path_problem(path) {
        return Err(bad(&format!("{path} {problem}.")));
    }
    let _one = CHANGING.lock().await;
    // What can collide with it begins with the same folder or name.
    let top = path.split('/').next().unwrap_or(path);
    let taken = sqlx::query_as::<_, (String, String)>(
        "SELECT path,sha256 FROM test_files WHERE project_id=$1
           AND (lower(path)=lower($2) OR starts_with(lower(path),lower($2)||'/'))",
    )
    .bind(project.id)
    .bind(top)
    .fetch_all(&project.db)
    .await?;
    let mut names = Names::default();
    for (name, _) in &taken {
        names.add(name);
    }
    if let Some(problem) = names.problem(path) {
        return Err(bad(&format!("{path} {problem}.")));
    }
    let sha256 = incoming.sha256();
    let old = taken.iter().find(|(name, _)| name == path).map(|t| &t.1);
    let kept = match old {
        Some(old) if *old == sha256 => Kept::Same,
        Some(_) if !replace => {
            return Err(conflict(&format!(
                "{path} is there with other content. Replace it on purpose."
            )));
        }
        Some(_) => Kept::Replaced,
        None => Kept::Added,
    };
    let size = incoming.size as i64;
    let object = project.object(&sha256);
    // The same content again repairs a copy that was damaged.
    let temp = incoming.temp;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o400))
        .and_then(|()| temp.persist(&object).map(drop).map_err(|e| e.error))
        .map_err(|e| failed("Could not save a test file", e))?;
    if kept != Kept::Same {
        sqlx::query(
            "INSERT INTO test_files(project_id,path,size,sha256,added_by,added_via)
             VALUES($1,$2,$3,$4,$5,$6)
             ON CONFLICT(project_id,path) DO UPDATE SET size=excluded.size,sha256=excluded.sha256,
               added_by=excluded.added_by,added_via=excluded.added_via,added_at=now()",
        )
        .bind(project.id)
        .bind(path)
        .bind(size)
        .bind(&sha256)
        .bind(by)
        .bind(via)
        .execute(&project.db)
        .await?;
    }
    if let Some(old) = old.filter(|old| **old != sha256) {
        forget(project, old).await?;
    }
    project
        .link()
        .await
        .map_err(|e| failed("Could not link a test file", format!("{e:#}")))?;
    Ok(kept)
}

/// Delete an object no test file names any more.
async fn forget(project: &Project, sha256: &str) -> Api<()> {
    let used: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM test_files WHERE sha256=$1)")
        .bind(sha256)
        .fetch_one(&project.db)
        .await?;
    if !used {
        match fs::remove_file(project.object(sha256)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                eprintln!("Could not remove a test file's content: {e}");
            }
            _ => {}
        }
    }
    Ok(())
}

/// Remove a file or a folder of them. How many and how many bytes left.
pub(crate) async fn remove(project: &Project, path: &str) -> Api<(usize, i64)> {
    let path = path.trim_end_matches('/');
    let _one = CHANGING.lock().await;
    let gone = sqlx::query_as::<_, (String, i64)>(
        "DELETE FROM test_files WHERE project_id=$1 AND (path=$2 OR starts_with(path,$2||'/'))
         RETURNING sha256,size",
    )
    .bind(project.id)
    .bind(path)
    .fetch_all(&project.db)
    .await?;
    if gone.is_empty() {
        return Err(missing());
    }
    // Notes on what is gone go with it.
    sqlx::query(
        "DELETE FROM test_file_notes n WHERE project_id=$1 AND NOT EXISTS(SELECT FROM test_files f
           WHERE f.project_id=$1 AND (f.path=n.path OR starts_with(f.path,n.path||'/')))",
    )
    .bind(project.id)
    .execute(&project.db)
    .await?;
    let bytes = gone.iter().map(|g| g.1).sum();
    for (sha256, _) in &gone {
        forget(project, sha256).await?;
    }
    project
        .link()
        .await
        .map_err(|e| failed("Could not unlink a test file", format!("{e:#}")))?;
    Ok((gone.len(), bytes))
}

/// Set or, with nothing, clear the note on a file or folder.
pub(crate) async fn note(project: &Project, path: &str, note: &str) -> Api<()> {
    let (path, note) = (path.trim_end_matches('/'), note.trim());
    if note.chars().count() > 500 || note.contains('\0') {
        return Err(bad("Keep a note under 500 characters."));
    }
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_files WHERE project_id=$1 AND (path=$2 OR starts_with(path,$2||'/')))",
    )
    .bind(project.id)
    .bind(path)
    .fetch_one(&project.db)
    .await?;
    if !there {
        return Err(missing());
    }
    let change = if note.is_empty() {
        "DELETE FROM test_file_notes WHERE project_id=$1 AND path=$2 AND $3=''"
    } else {
        "INSERT INTO test_file_notes(project_id,path,note) VALUES($1,$2,$3)
         ON CONFLICT(project_id,path) DO UPDATE SET note=excluded.note"
    };
    sqlx::query(change)
        .bind(project.id)
        .bind(path)
        .bind(crate::vault::scrub::scrub(note).as_ref())
        .execute(&project.db)
        .await?;
    Ok(())
}

/// The files with who added them, and the notes by name.
pub(crate) async fn listing(app: &App, project: Uuid) -> Api<Value> {
    let files: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('path',path,'size',size,'sha256',sha256,'added_at',added_at,
           'by',coalesce(credit(added_by,added_via,(SELECT sole_member($1)),$2),added_via))
         FROM test_files WHERE project_id=$1 ORDER BY path",
    )
    .bind(project)
    .bind(crate::teammates::owner(app))
    .fetch_all(&app.db)
    .await?;
    let notes: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_object_agg(path,note),'{}') FROM test_file_notes WHERE project_id=$1",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await?;
    let bytes: i64 = files.iter().filter_map(|f| f["size"].as_i64()).sum();
    Ok(json!({"files":files,"notes":notes,"count":files.len(),"bytes":bytes}))
}

/// What every test file takes on this disk, each content once.
pub(crate) async fn stored(db: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT coalesce(sum(size),0)::bigint FROM (SELECT DISTINCT sha256,size FROM test_files) f",
    )
    .fetch_one(db)
    .await
}

/// After a stop in the middle of a change: unfinished uploads and contents no
/// file names leave.
pub(crate) async fn tidy(app: App) {
    let project = Project::of(&app, Uuid::nil());
    let _one = CHANGING.lock().await;
    let Ok(found) = fs::read_dir(project.objects()) else {
        return;
    };
    let named: HashSet<String> = match sqlx::query_scalar("SELECT sha256 FROM test_files")
        .fetch_all(&app.db)
        .await
    {
        Ok(rows) => rows.into_iter().collect(),
        Err(e) => {
            eprintln!("Could not tidy the test files: {e}");
            return;
        }
    };
    for entry in found.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| named.contains(name))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_and_work_on_windows() {
        for good in [
            "a.rfa",
            "families/Door 900.rfa",
            "x.y/z",
            "Åse/münchen.txt",
            "com10",
        ] {
            assert_eq!(path_problem(good), None, "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            "a/",
            "./a",
            "a\\b",
            "C:/x",
            "a|b",
            "a?b",
            "a*b",
            "a\"b",
            "a<b",
            "a>b",
            "a\nb",
            "a\0b",
            "dot.",
            "space ",
            " lead",
            "a./b",
            "CON",
            "nul.txt",
            "com1",
            "LPT9.rfa",
            "aux /x",
        ] {
            assert!(path_problem(bad).is_some(), "{bad:?}");
        }
        assert!(path_problem(&"x".repeat(181)).is_some());
    }

    #[test]
    fn names_that_cannot_live_together_are_refused() {
        let mut names = Names::default();
        names.add("families/Door.rfa");
        for good in ["families/Window.rfa", "families/Door.rfa", "other/door.rfa"] {
            assert_eq!(names.problem(good), None, "{good}");
        }
        for bad in [
            "families/door.rfa",
            "Families/x.rfa",
            "families",
            "families/Door.rfa/x",
        ] {
            assert!(names.problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn the_list_narrows_to_its_folders() {
        let roots =
            listed("# what the checks need\nfamilies/\n\n./samples/small\nfamilies/doors\n");
        assert_eq!(roots, ["families", "samples/small"]);
        assert!(below("families/a.rfa", "families") && below("families", "families"));
        assert!(!below("families2/a", "families"));
    }

    #[test]
    fn the_view_holds_exactly_the_named_files() {
        let root = tempfile::tempdir().unwrap();
        let (view, objects) = (root.path().join("view"), root.path().join("objects"));
        fs::create_dir(&objects).unwrap();
        for name in ["a", "b"] {
            fs::write(objects.join(name), name).unwrap();
        }
        let entry = |path: &str, sha: &str| Entry {
            path: path.into(),
            size: 1,
            sha256: sha.into(),
        };
        link(
            &view,
            &objects,
            &[entry("x/one", "a"), entry("x/y/two", "b")],
        )
        .unwrap();
        assert_eq!(fs::read_to_string(view.join("x/y/two")).unwrap(), "b");
        // A test put its own file in place and left another: both go.
        fs::remove_file(view.join("x/one")).unwrap();
        fs::write(view.join("x/one"), "changed").unwrap();
        fs::write(view.join("x/left"), "behind").unwrap();
        link(&view, &objects, &[entry("x/one", "a")]).unwrap();
        assert_eq!(fs::read_to_string(view.join("x/one")).unwrap(), "a");
        assert!(!view.join("x/left").exists() && !view.join("x/y").exists());
        link(&view, &objects, &[]).unwrap();
        assert!(view.is_dir() && fs::read_dir(&view).unwrap().next().is_none());
    }
}
