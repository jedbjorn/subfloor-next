//! Benchmarks. An agent that tests or measures saves each result with
//! `sc benchmark save`. A check or a live drive is no agent and has no such
//! command: it leaves Markdown files in its own copy's benchmarks folder, and
//! the host reads them before the copy goes. The newest result of a name is
//! the current result and stays; earlier ones go with the work they belong to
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
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

pub(crate) const FOLDER: &str = "benchmarks";
/// The folder's name where the project has its own `benchmarks`.
pub(crate) const OTHER: &str = ".subfloor-benchmarks";
/// Keeps the folder out of Git without a change to any file of the project.
const MARKER: &str = "# Subfloor keeps this folder out of Git.\n*\n";
const README: &str = "# Benchmarks\n\nA check or a live drive leaves its results here, one file per thing measured: `feature-<number>/[spec-<number>/]<name>.md`.\nWrite structured Markdown: a title, then headings, lists or tables as the project needs.\n";
/// Files one import request holds, or one reply of a runner.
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

/// Where an Ask in the project's own folder had its benchmarks folder. Goes
/// with `outputs::older`.
pub(crate) const ASIDE: &str = "/tmp/.subfloor-benchmarks";

/// What every role is told, in every harness, once per session and again after
/// a compaction.
const TOLD: &str = "Benchmarks: save each result you test or measure with sc benchmark save FILE [--feature NUMBER] [--spec NUMBER]: one Markdown file with headings for each thing measured, named after it. When the question is how fast something is, or what to do or optimize next, call project_records with kind benchmark and a query; do not look through files, chats or old reports.\n";

/// One turn's benchmarks: what it is told, and what was found in its
/// workspace and the copies its checks and drives ran in.
#[derive(Clone, Default)]
pub(crate) struct Bench(Arc<Mutex<Turn>>);

#[derive(Default)]
struct Turn {
    line: String,
    /// It began before `sc benchmark save` and has these folders.
    older: bool,
    folders: Vec<PathBuf>,
    /// Under the lasting folder each came from, or none for a copy.
    found: Vec<(String, Found)>,
    /// What was not read: more files than one folder or reply may hold.
    over: Vec<(String, String)>,
    /// What the agent was told of its last turn.
    notes: Vec<String>,
}

impl Bench {
    /// What goes with this turn's message.
    pub(crate) fn line(&self) -> String {
        self.0.lock().expect("a turn's benchmarks").line.clone()
    }

    /// Whether this turn began when results were still left in a folder.
    pub(crate) fn older(&self) -> bool {
        self.0.lock().expect("a turn's benchmarks").older
    }

    /// The folders such a turn may write, also when it is read-only.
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

    /// The notes of a turn that did not come to its end: it hears them again.
    pub(crate) fn unheard(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().expect("a turn's benchmarks").notes)
    }

    fn keep(&self, key: &str, folder: &Path) {
        let mut found = scan(folder);
        let mut turn = self.0.lock().expect("a turn's benchmarks");
        turn.more(&mut found, scan::FILES);
        turn.found
            .extend(found.into_iter().map(|file| (key.to_owned(), file)));
    }

    /// Take what another machine's runner sent: `[path, base64]`.
    pub(crate) fn sent(&self, files: &[(String, String)]) {
        let mut found: Vec<_> = (files.iter())
            .filter_map(|(path, data)| {
                Some(Found {
                    path: path.clone(),
                    text: STANDARD.decode(data).ok()?,
                    modified: None,
                })
            })
            .collect();
        let mut turn = self.0.lock().expect("a turn's benchmarks");
        turn.more(&mut found, FILES);
        turn.found
            .extend(found.into_iter().map(|file| (String::new(), file)));
    }
}

impl Turn {
    fn more(&mut self, found: &mut Vec<Found>, most: usize) {
        if found.len() > most {
            found.truncate(most);
            let why = format!("one folder is read for {most} files");
            self.over.push(("the files after those".into(), why));
        }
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

/// Compaction can drop the instructions, and a session from before
/// `sc benchmark save` knows only the folder.
async fn remind(db: &PgPool, run: Uuid, session: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT r.native_compacted OR r.created_at<coalesce(
            (SELECT installed_on FROM _sqlx_migrations WHERE version=187),'-infinity') FROM runs me
         JOIN runs r ON r.conversation_id=me.conversation_id OR r.parent_run=me.id
         WHERE me.id=$1 AND r.id<>me.id AND coalesce(r.session_id,r.live_session)=$2
         ORDER BY r.created_at DESC,r.id DESC LIMIT 1",
    )
    .bind(run)
    .bind(session)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .unwrap_or(true)
}

/// Set up a turn of `role`, in `session` if it goes on in one. `saves`: it
/// has `sc benchmark save`. Only one that began before that command has a
/// folder in `workspaces`.
pub(crate) async fn open(
    db: &PgPool,
    bench: &Bench,
    (run, role): (Uuid, &str),
    session: Option<Uuid>,
    workspaces: &[&Path],
    saves: bool,
    lasting: bool,
) -> Open {
    let older = crate::outputs::older(db, run).await;
    let folders: Vec<PathBuf> = (workspaces.iter().filter(|_| older))
        .filter_map(|w| folder(w))
        .collect();
    let mut line = String::new();
    let tell = match session {
        _ if !saves => false,
        None => true,
        Some(session) => remind(db, run, session).await,
    };
    if tell {
        line = TOLD.into();
    }
    // What this seat did not hear last time is said once.
    let notes = crate::receipt::due(db, run, role, session.is_none()).await;
    for note in &notes {
        line += &format!("{note}\n");
    }
    let mut turn = bench.0.lock().expect("a turn's benchmarks");
    let before = std::mem::take(&mut *turn);
    *turn = Turn {
        line,
        notes,
        older,
        folders: folders.clone(),
        ..before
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

impl Source {
    async fn of(db: &PgPool, run: Uuid, role: &str) -> sqlx::Result<Option<Self>> {
        // An Ask with no worktree of its own reads the project's folder.
        let row = sqlx::query_as::<_, (Uuid, Uuid, Option<i32>, String, String)>(
            "SELECT c.project_id,c.id,n.number,coalesce(nullif(r.worktree,''),p.path),
                c.owner_login
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN projects p ON p.id=c.project_id
             LEFT JOIN feature_numbers n ON n.feature_id=r.feature_id WHERE r.id=$1",
        )
        .bind(run)
        .fetch_optional(db)
        .await?;
        let Some((project, chat, feature, worktree, by)) = row else {
            return Ok(None);
        };
        Ok(Some(Self {
            project,
            run: Some(run),
            chat: Some(chat),
            feature,
            role: role.to_owned(),
            by,
            commit: head(Path::new(&worktree)).await,
            dated: false,
        }))
    }
}

/// `sc benchmark save`: one result, recorded when it answers.
pub(crate) struct Save {
    pub app: App,
    /// The chat turn or the whole build it was measured in.
    pub run: Uuid,
    pub role: String,
}

impl crate::marks::Act for Save {
    fn word(&self) -> &'static str {
        "benchmark"
    }
    fn help(&self) -> String {
        "sc benchmark save FILE [--name NAME] [--feature NUMBER] [--spec NUMBER]   record what you measured: one Markdown file of up to 16 KB, with headings\n\
         It is named after the thing measured: the file's name, or NAME. The newest result of a name is the current one. Without --feature it goes with the card of this work."
            .into()
    }
    fn repeats(&self) -> bool {
        true
    }
    fn act(&self, mut args: crate::marks::Args) -> crate::marks::Acting<'_> {
        Box::pin(async move {
            let unclear = |why| crate::marks::unclear(why, "benchmark");
            let word = args.text("save and the file").map_err(unclear)?;
            if word != "save" {
                return Err(unclear(format!("sc benchmark has no “{word}”.")));
            }
            let named = args.option("name").map_err(unclear)?;
            let feature = args.count("feature").map_err(unclear)?;
            let spec = args.count("spec").map_err(unclear)?;
            let path = args.text("the file").map_err(unclear)?;
            args.end().map_err(unclear)?;
            let Some(file) = args.1 else {
                return Err(unclear("Name the file right after save.".into()));
            };
            let own = path.rsplit('/').next().unwrap_or_default();
            let (own, kind) = own.rsplit_once('.').unwrap_or((own, "md"));
            if !["md", "markdown"].contains(&kind.to_ascii_lowercase().as_str()) {
                return Err(format!(
                    "{own}.{kind} is not recorded: it is not a Markdown file."
                ));
            }
            let name = named.unwrap_or_else(|| own.to_owned());
            let failed = |e: String| {
                eprintln!("Could not record a benchmark of {}: {e}", self.run);
                format!("{name} is not recorded: the app could not save it now. Try once more.")
            };
            let mut text = Vec::new();
            file.take(LIMIT as u64 + 1)
                .read_to_end(&mut text)
                .map_err(|e| failed(e.to_string()))?;
            let place = (feature, spec, name.as_str());
            self.save(place, &text)
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(|why| format!("{name} is not recorded: {why}."))
        })
    }
}

impl Save {
    async fn save(&self, place: Place<'_>, text: &[u8]) -> sqlx::Result<Result<String, String>> {
        let db = &self.app.db;
        let Some(source) = Source::of(db, self.run, &self.role).await? else {
            return Ok(Err("this work is gone".into()));
        };
        let said = match land(db, &source, place, text, None).await? {
            Outcome::Added => "recorded",
            Outcome::Same => "reads so already",
            Outcome::Older => "has a newer result already",
            Outcome::Refused(why) => return Ok(Err(why)),
        };
        sqlx::query("SELECT benchmark_prune($1)")
            .bind(source.project)
            .execute(db)
            .await?;
        let (number, name, feature) = sqlx::query_as::<_, (i32, String, Option<i32>)>(
            "SELECT b.number,b.name,n.number FROM benchmarks b
             LEFT JOIN LATERAL (SELECT feature_id FROM benchmark_runs WHERE benchmark_id=b.id
                ORDER BY measured_at DESC,seq DESC LIMIT 1) r ON true
             LEFT JOIN feature_numbers n ON n.feature_id=r.feature_id
             WHERE b.project_id=$1 AND lower(b.name)=lower($2)",
        )
        .bind(source.project)
        .bind(place.2)
        .fetch_one(db)
        .await?;
        let on = feature.map_or(String::new(), |n| format!(" (Feature #{n})"));
        Ok(Ok(format!("Benchmark #{number} {said}: {name}{on}.")))
    }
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
    let (found, mut refused) = {
        let mut turn = bench.0.lock().expect("a turn's benchmarks");
        (
            std::mem::take(&mut turn.found),
            std::mem::take(&mut turn.over),
        )
    };
    if found.is_empty() {
        return;
    }
    let taken = async {
        let Some(source) = Source::of(db, run, role).await? else {
            return Ok(());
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
                refused.push((shown_path(&file.path), why));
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
            .bind(source.project)
            .execute(db)
            .await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if !refused.is_empty() {
        let note = format!(
            "Not recorded as benchmarks: {}. An agent saves one with sc benchmark save FILE --feature NUMBER; a check leaves it as benchmarks/feature-<number>/[spec-<number>/]<name>.md.",
            crate::receipt::refused(&refused)
        );
        crate::receipt::later(db, run, Some(role), &note).await;
    }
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

/// The feature, the spec and the name of a result.
type Place<'a> = (Option<i32>, Option<i32>, &'a str);

/// What a path says of that.
fn place(path: &str) -> Result<Place<'_>, &'static str> {
    let mut folders: Vec<&str> = path.split('/').collect();
    let file = folders.pop().unwrap_or_default();
    let name = file
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        .map(|(name, _)| name.trim())
        .ok_or("it is not a Markdown file")?;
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
    match place(&file.path) {
        Ok(place) => land(db, source, place, &file.text, file.modified).await,
        Err(why) => Ok(Outcome::Refused(why.to_owned())),
    }
}

async fn land(
    db: &PgPool,
    source: &Source,
    (feature, spec, name): Place<'_>,
    text: &[u8],
    modified: Option<std::time::SystemTime>,
) -> sqlx::Result<Outcome> {
    let refused = |why: &str| Ok(Outcome::Refused(why.to_owned()));
    if name.is_empty() || name.len() > 240 || name.contains(char::is_control) {
        return refused("its name is empty or too long");
    }
    if text.len() > LIMIT {
        return refused("it is over 16 KB");
    }
    let Ok(body) = std::str::from_utf8(text) else {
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
        return refused("no feature is named for it");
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
    let seconds = modified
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
