//! Benchmarks. An agent that tests or measures leaves each result as a
//! Markdown file in its workspace's benchmarks folder, and the host reads the
//! new and changed ones into the records. The newest file of a name is the
//! current result and stays; earlier ones go with the work they belong to
//! (migrations/0138_evidence.sql).

mod scan;

pub(crate) use scan::{Found, LIMIT, scan};

use crate::{
    Api, App,
    api::access,
    auth::Operator,
    bad,
    vault::{detect, scrub},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Extension, Path as UrlPath, State},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

pub(crate) const FOLDER: &str = "benchmarks";
/// The folder's name where the project has its own `benchmarks`.
pub(crate) const OTHER: &str = ".subfloor-benchmarks";
/// Keeps the folder out of Git without a change to any file of the project.
const MARKER: &str = "# Subfloor keeps this folder out of Git.\n*\n";
const README: &str = "# Benchmarks\n\nOne file per thing measured: `feature-<number>/[spec-<number>/]<name>.md`.\nWrite structured Markdown: a title, then headings, lists or tables as the project needs.\n";
/// Notes one turn is told, and files one import request holds.
const NOTES: usize = 10;
const FILES: usize = 100;

/// The workspace's benchmarks folder, made if it is not there.
pub(crate) fn folder(workspace: &Path) -> Option<PathBuf> {
    [FOLDER, OTHER].into_iter().find_map(|name| {
        let folder = workspace.join(name);
        let made = std::fs::create_dir(&folder).is_ok();
        // A link, a file, or a folder of that name the project has.
        if !std::fs::symlink_metadata(&folder).ok()?.is_dir()
            || !made && std::fs::read_to_string(folder.join(".gitignore")).ok()? != MARKER
        {
            return None;
        }
        for (file, text) in [(".gitignore", MARKER), ("README.md", README)] {
            let new = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(folder.join(file));
            match new {
                Ok(mut new) => new.write_all(text.as_bytes()).ok()?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return None,
            }
        }
        Some(folder)
    })
}

/// Take away a folder nothing was put into, so that a chat's stand-in for a
/// checkout goes with it.
pub(crate) fn unused(workspace: &Path) {
    for folder in [FOLDER, OTHER].map(|name| workspace.join(name)) {
        let ours = std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir())
            && std::fs::read_to_string(folder.join(".gitignore")).is_ok_and(|text| text == MARKER)
            && std::fs::read_dir(&folder).is_ok_and(|mut list| {
                list.all(|e| {
                    e.is_ok_and(|e| {
                        [".gitignore", "README.md"]
                            .iter()
                            .any(|n| e.file_name() == *n)
                    })
                })
            });
        if ours {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// Where an Ask in the project's own folder has its benchmarks folder: the
/// real one is below the server's state, which no agent is told.
pub(crate) const ASIDE: &str = "/tmp/.subfloor-benchmarks";

/// What every role is told, in every harness, once per session and again after
/// a compaction. `at` is the folder as the agent reaches it.
fn told(at: &str) -> String {
    format!(
        "Benchmarks: put each result you test or measure in {at}/feature-<number>/[spec-<number>/]<name of the thing measured>.md, use Markdown, use headings ({at}/README.md). When the question is how fast something is, or what to do or optimize next, call project_records with kind benchmark and a query; do not look through files, chats or old reports.\n"
    )
}

/// One turn's benchmarks: what it is told, and what was found in its
/// workspace and the copies its checks and drives ran in.
#[derive(Clone, Default)]
pub(crate) struct Bench(Arc<Mutex<Turn>>);

#[derive(Default)]
struct Turn {
    line: String,
    folders: Vec<PathBuf>,
    /// Under the lasting folder each came from, or none for a copy.
    found: Vec<(String, Found)>,
}

impl Bench {
    /// What goes with this turn's message.
    pub(crate) fn line(&self) -> String {
        self.0.lock().expect("a turn's benchmarks").line.clone()
    }

    /// The folders a read-only turn may write after all.
    pub(crate) fn folders(&self) -> Vec<PathBuf> {
        self.0.lock().expect("a turn's benchmarks").folders.clone()
    }

    /// Reads a copy's folder when this is dropped, before the copy goes: also
    /// when what ran in it was stopped.
    pub(crate) fn reading(&self, folder: PathBuf) -> Open {
        Open {
            bench: self.clone(),
            folders: vec![folder],
            lasting: false,
        }
    }

    fn keep(&self, key: &str, folder: &Path) {
        let found = scan(folder);
        let mut turn = self.0.lock().expect("a turn's benchmarks");
        turn.found
            .extend(found.into_iter().map(|file| (key.to_owned(), file)));
    }

    /// Take what another machine's runner sent: `[path, base64]`.
    pub(crate) fn sent(&self, files: &[(String, String)]) {
        let mut turn = self.0.lock().expect("a turn's benchmarks");
        turn.found
            .extend(files.iter().take(FILES).filter_map(|(path, data)| {
                let found = Found {
                    path: path.clone(),
                    text: STANDARD.decode(data).ok()?,
                    modified: None,
                };
                Some((String::new(), found))
            }));
    }
}

/// Reads the folders when the turn ends, however it ends.
pub(crate) struct Open {
    bench: Bench,
    folders: Vec<PathBuf>,
    /// They outlast the turn, so what is unchanged in them is not read again.
    lasting: bool,
}

impl Drop for Open {
    fn drop(&mut self) {
        for folder in &self.folders {
            let key = folder.to_string_lossy();
            self.bench
                .keep(if self.lasting { &key } else { "" }, folder);
        }
    }
}

/// Whether `session` of this turn's chat or sprint was compacted since it last
/// ran, and may have dropped what it was told.
async fn compacted(db: &PgPool, run: Uuid, session: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT r.native_compacted FROM runs me
         JOIN runs r ON r.conversation_id=me.conversation_id OR r.parent_run=me.id
         WHERE me.id=$1 AND r.id<>me.id AND r.session_id=$2
         ORDER BY r.created_at DESC,r.id DESC LIMIT 1",
    )
    .bind(run)
    .bind(session)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Set up a turn that starts in `workspaces`, the first of which is where the
/// agent is, in `session` if it goes on in one. `aside` says that folder is not
/// its working folder.
pub(crate) async fn open(
    db: &PgPool,
    bench: &Bench,
    run: Uuid,
    session: Option<Uuid>,
    workspaces: &[&Path],
    aside: bool,
    lasting: bool,
) -> Open {
    let folders: Vec<PathBuf> = workspaces.iter().filter_map(|w| folder(w)).collect();
    let mut line = String::new();
    if let Some(first) = folders.first() {
        let at = match first.file_name() {
            _ if aside => ASIDE.into(),
            Some(name) => name.to_string_lossy(),
            None => FOLDER.into(),
        };
        // A session that goes on has read this, and a follow-up is only what
        // was typed. Another model or working folder starts a new session.
        let new = match session {
            None => true,
            Some(session) => compacted(db, run, session).await,
        };
        if new {
            line = told(&at);
        }
        // What was wrong last time is said once.
        let notes = sqlx::query_scalar::<_, String>(
            "DELETE FROM benchmark_notes n USING runs r
             WHERE r.id=$1 AND n.conversation_id=r.conversation_id RETURNING n.note",
        )
        .bind(run)
        .fetch_all(db)
        .await
        .unwrap_or_default();
        for note in notes.iter().take(NOTES) {
            line += &format!("{}\n", note.replace("{folder}", &at));
        }
    }
    let mut turn = bench.0.lock().expect("a turn's benchmarks");
    *turn = Turn {
        line,
        folders: folders.clone(),
        found: std::mem::take(&mut turn.found),
    };
    drop(turn);
    Open {
        bench: bench.clone(),
        folders,
        lasting,
    }
}

/// Where results come from, and what a file's path may leave out.
struct Source {
    project: Uuid,
    run: Option<Uuid>,
    chat: Option<Uuid>,
    /// The one feature the run works on.
    feature: Option<i32>,
    role: String,
    by: String,
    commit: Option<String>,
    /// An import: the file's own time is when it was measured.
    dated: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "result", content = "why", rename_all = "lowercase")]
pub(crate) enum Outcome {
    Added,
    /// Already the current result.
    Same,
    /// A newer result of that name is there.
    Older,
    Refused(String),
}

/// The files one run left in its workspaces, into the records. After a turn, a
/// check or a drive, on this machine or another.
pub(crate) async fn store(db: &PgPool, bench: &Bench, run: Uuid, role: &str) {
    let found = std::mem::take(&mut bench.0.lock().expect("a turn's benchmarks").found);
    if found.is_empty() {
        return;
    }
    let taken = async {
        let Some((project, chat, feature, worktree, login)) =
            // An Ask with no worktree of its own reads the project's folder.
            sqlx::query_as::<_, (Uuid, Uuid, Option<i32>, String, String)>(
                "SELECT c.project_id,c.id,n.number,coalesce(nullif(r.worktree,''),p.path),
                    c.owner_login
                 FROM runs r JOIN conversations c ON c.id=r.conversation_id
                 JOIN projects p ON p.id=c.project_id
                 LEFT JOIN feature_numbers n ON n.feature_id=r.feature_id WHERE r.id=$1",
            )
            .bind(run)
            .fetch_optional(db)
            .await?
        else {
            return Ok(());
        };
        let source = Source {
            project,
            run: Some(run),
            chat: Some(chat),
            feature,
            role: role.to_owned(),
            by: login,
            commit: head(Path::new(&worktree)).await,
            dated: false,
        };
        for (workspace, file) in &found {
            let sha = Sha256::digest(&file.text).to_vec();
            // Unchanged since it was read: not a new run, and told already.
            if !workspace.is_empty()
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM benchmark_read
                     WHERE workspace=$1 AND path=$2 AND sha256=$3)",
                )
                .bind(workspace)
                .bind(&file.path)
                .bind(&sha)
                .fetch_one(db)
                .await?
            {
                continue;
            }
            if let Outcome::Refused(why) = take(db, &source, file).await? {
                let note = format!(
                    "Not recorded: {{folder}}/{}, {why}. The path is {{folder}}/feature-<number>/[spec-<number>/]<name>.md.",
                    shown_path(&file.path)
                );
                sqlx::query("INSERT INTO benchmark_notes(conversation_id,note) VALUES($1,$2)")
                    .bind(source.chat)
                    .bind(note)
                    .execute(db)
                    .await?;
            }
            if !workspace.is_empty() {
                sqlx::query(
                    "INSERT INTO benchmark_read(workspace,path,sha256) VALUES($1,$2,$3)
                     ON CONFLICT (workspace,path) DO UPDATE SET sha256=EXCLUDED.sha256",
                )
                .bind(workspace)
                .bind(&file.path)
                .bind(&sha)
                .execute(db)
                .await?;
            }
        }
        sqlx::query("SELECT benchmark_prune($1)")
            .bind(project)
            .execute(db)
            .await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if let Err(e) = taken {
        // The files stay where they are, and the next turn reads them.
        eprintln!("Could not record benchmarks: {e}");
    }
}

/// A file's path as it may be repeated in a message.
fn shown_path(path: &str) -> String {
    if scrub::contains_secret(path) {
        return "(a file)".to_owned();
    }
    path.to_owned()
}

async fn head(worktree: &Path) -> Option<String> {
    if !worktree.is_absolute() || !worktree.join(".git").exists() {
        return None;
    }
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(worktree)
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .await
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

/// The number a folder names: `feature-62`, `Feature_62`, `F62`, `62-evidence`.
fn number(folder: &str, word: &str) -> Option<i32> {
    let lower = folder.to_lowercase();
    let rest = lower
        .strip_prefix(word)
        .or_else(|| lower.strip_prefix(&word[..1]))
        .unwrap_or(&lower)
        .trim_start_matches(['-', '_']);
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = rest[digits..].chars().next();
    if after.is_some_and(|c| !matches!(c, '-' | '_')) {
        return None;
    }
    rest[..digits].parse().ok().filter(|n| *n > 0)
}

/// The feature, spec and name a path says.
fn place(path: &str) -> Result<(Option<i32>, Option<i32>, &str), &'static str> {
    let mut folders: Vec<&str> = path.split('/').collect();
    let file = folders.pop().unwrap_or_default();
    let name = file
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        .map(|(name, _)| name.trim())
        .ok_or("it is not a Markdown file")?;
    if name.is_empty() || name.len() > 240 {
        return Err("its name is empty or too long");
    }
    let feature = folders.first().and_then(|f| number(f, "feature"));
    let spec = match (feature, folders.as_slice()) {
        (Some(_), [_, spec]) => Some(number(spec, "spec").ok_or("its spec folder has no number")?),
        (_, [] | [_]) | (None, [_, _]) => None,
        _ => return Err("it is too many folders deep"),
    };
    Ok((feature, spec, name))
}

/// One file into the records, or why not.
async fn take(db: &PgPool, source: &Source, file: &Found) -> sqlx::Result<Outcome> {
    let refused = |why: &str| Ok(Outcome::Refused(why.to_owned()));
    let (feature, spec, name) = match place(&file.path) {
        Ok(place) => place,
        Err(why) => return refused(why),
    };
    if file.text.len() > LIMIT {
        return refused("it is over 16 KB");
    }
    let Ok(body) = std::str::from_utf8(&file.text) else {
        return refused("it is not UTF-8 text");
    };
    if body.trim().is_empty() || body.contains('\0') {
        return refused("it is empty or not text");
    }
    if scrub::contains_secret(body) || scrub::contains_secret(name) {
        let scope = detect::Scope {
            project: Some(source.project),
            chat: source.chat,
            run: source.run,
        };
        detect::seen(
            detect::At::new("benchmarks", detect::Direction::Model).scope(scope),
            body,
        );
        return refused("it holds a secret");
    }
    let mut tx = db.begin().await?;
    let Some(number) = feature.or(source.feature) else {
        return refused("its path names no feature");
    };
    let Some((feature, dropped)) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT f.id,f.status='retired' FROM feature_numbers n JOIN features f ON f.id=n.feature_id
         WHERE n.project_id=$1 AND n.number=$2 FOR SHARE OF f",
    )
    .bind(source.project)
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return refused(&format!("there is no feature {number}"));
    };
    // Its results would never be taken back again.
    if dropped {
        return refused(&format!("feature {number} was dropped"));
    }
    let spec = match spec {
        Some(spec) => match sqlx::query_scalar::<_, Uuid>(
            "SELECT d.id FROM documents d JOIN document_numbers n ON n.document_id=d.id
             WHERE d.project_id=$1 AND n.number=$2 AND d.kind='spec'
                AND (d.feature_id=$3 OR d.feature_id IS NULL)",
        )
        .bind(source.project)
        .bind(spec)
        .bind(feature)
        .fetch_optional(&mut *tx)
        .await?
        {
            Some(id) => Some(id),
            None => return refused(&format!("feature {number} has no spec {spec}")),
        },
        None => None,
    };
    let id = sqlx::query_scalar::<_, Uuid>(
        "WITH old AS (SELECT id FROM benchmarks WHERE project_id=$1 AND lower(name)=lower($2)),
         new AS (INSERT INTO benchmarks(project_id,number,name)
            SELECT $1,coalesce(max(number),0)+1,$2 FROM benchmarks WHERE project_id=$1
            HAVING NOT EXISTS(SELECT FROM old) RETURNING id)
         SELECT id FROM old UNION ALL SELECT id FROM new",
    )
    .bind(source.project)
    .bind(name)
    .fetch_one(&mut *tx)
    .await?;
    let seconds = file
        .modified
        .filter(|_| source.dated)
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| t.as_secs_f64());
    let current = sqlx::query_as::<_, (bool, bool)>(
        "SELECT body=$2 AND feature_id IS NOT DISTINCT FROM $3,
            coalesce(measured_at>least(to_timestamp($4),now()),false)
         FROM benchmark_runs WHERE benchmark_id=$1 ORDER BY measured_at DESC,seq DESC LIMIT 1",
    )
    .bind(id)
    .bind(body)
    .bind(feature)
    .bind(seconds)
    .fetch_optional(&mut *tx)
    .await?;
    match current {
        Some((true, _)) => return Ok(Outcome::Same),
        Some((_, true)) => return Ok(Outcome::Older),
        _ => {}
    }
    sqlx::query(
        "INSERT INTO benchmark_runs
            (benchmark_id,feature_id,spec_id,body,commit_id,run_id,role,added_by,measured_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,coalesce(least(to_timestamp($9),now()),now()))",
    )
    .bind(id)
    .bind(feature)
    .bind(spec)
    .bind(body)
    .bind(&source.commit)
    .bind(source.run)
    .bind(&source.role)
    .bind(&source.by)
    .bind(seconds)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Outcome::Added)
}

pub fn routes() -> Router<App> {
    Router::new().route(
        "/api/projects/{id}/benchmarks",
        post(import)
            // A hundred files, as base64.
            .layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    files: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    /// Base64.
    text: String,
    /// Seconds since 1970.
    modified: u64,
}

/// Results measured before, each dated by its file.
async fn import(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    UrlPath(project): UrlPath<Uuid>,
    Json(input): Json<Import>,
) -> Api {
    access(&app, project, &login, true).await?;
    if input.files.len() > FILES {
        return Err(bad("Send at most 100 files at a time."));
    }
    let source = Source {
        project,
        run: None,
        chat: None,
        feature: None,
        role: "import".to_owned(),
        by: login,
        commit: None,
        dated: true,
    };
    let mut results = Vec::new();
    for entry in input.files {
        let file = Found {
            text: STANDARD
                .decode(&entry.text)
                .map_err(|_| bad("Send each file's text as base64."))?,
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(entry.modified)),
            path: entry.path,
        };
        let mut result = json!(take(&app.db, &source, &file).await?);
        result["path"] = json!(shown_path(&file.path));
        results.push(result);
    }
    sqlx::query("SELECT benchmark_prune($1)")
        .bind(project)
        .execute(&app.db)
        .await?;
    Ok(Json(json!(results)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_read_as_people_write_it() {
        for folder in [
            "feature-62",
            "Feature-62",
            "feature_62",
            "F62",
            "62-evidence",
            "62",
        ] {
            assert_eq!(number(folder, "feature"), Some(62), "{folder}");
        }
        for folder in ["featur-62", "search-20000", "f62x", "feature-"] {
            assert_eq!(number(folder, "feature"), None, "{folder}");
        }
        assert_eq!(
            place("feature-6/spec-45/a b.md"),
            Ok((Some(6), Some(45), "a b"))
        );
        assert_eq!(place("F6/45/x.MD"), Ok((Some(6), Some(45), "x")));
        assert_eq!(place("x.md"), Ok((None, None, "x")));
        assert_eq!(place("spec-45/x.md"), Ok((None, None, "x")));
        assert_eq!(place("featur-6/x.md"), Ok((None, None, "x")));
        assert!(place("feature-6/x.txt").is_err());
        assert!(place("feature-6/spec-x/y.md").is_err());
        assert!(place("feature-6/spec-1/more/y.md").is_err());
    }

    #[test]
    fn the_folder_never_takes_the_projects_own() {
        let tree = std::env::temp_dir().join(format!("sf-bench-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tree).unwrap();
        let own = folder(&tree).unwrap();
        assert_eq!(own, tree.join(FOLDER));
        assert_eq!(folder(&tree).unwrap(), own);
        assert!(own.join("README.md").exists() && scan(&own).is_empty());
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::create_dir(tree.join(FOLDER)).unwrap();
        std::fs::write(tree.join(FOLDER).join("bench.rs"), "").unwrap();
        assert_eq!(folder(&tree).unwrap(), tree.join(OTHER));
        assert!(!tree.join(FOLDER).join(".gitignore").exists());
        std::fs::remove_dir_all(tree).unwrap();
    }
}
