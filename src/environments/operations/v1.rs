//! Server DevOps onboards v1 projects through host operations. A model names
//! a folder or a project handle; the host resolves and checks the folder,
//! picks the program and its arguments, and writes every receipt.
use super::*;
use crate::runner::process;
use std::{
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime},
};

const EXPORT_TIMEOUT: Duration = Duration::from_secs(600);
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_FOLDERS: usize = 64;
const MAX_EXPORT: u64 = 16 * 1024 * 1024;

/// The server account's home, resolved.
pub(super) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .and_then(|h| h.canonicalize().ok())
}

/// A path as the owner reads it: `~/…` inside the home.
pub(super) fn shown(path: &Path) -> String {
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Use {
    /// A folder to look in. It may contain Subfloor's state, which is skipped.
    Search,
    /// A project folder: it may neither be nor contain a protected place.
    Project,
}

const OFF_LIMITS: &str = "Choose a folder in the server account's home, outside hidden folders, Subfloor's state and credential stores.";

/// Places no operation reads or adds: Subfloor's state and vault key, and
/// the provider homes this server was started with. Every hidden folder in
/// the home (SSH, GnuPG, cloud and provider configuration, ~/.local) is
/// refused by `place` as well.
fn protected(app: &App) -> Vec<PathBuf> {
    let mut list = vec![app.cfg.state.clone()];
    if let Some(key) = &app.cfg.vault_key_file {
        list.push(key.clone());
    }
    for key in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "OPENCODE_CONFIG_DIR",
        "GNUPGHOME",
        "PASSWORD_STORE_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ] {
        if let Some(value) = std::env::var_os(key).map(PathBuf::from)
            && value.is_absolute()
        {
            list.push(value.canonicalize().unwrap_or(value));
        }
    }
    list
}

/// Resolve a folder named by the model. The host canonicalizes it, so a
/// symbolic link is judged by where it leads.
pub(super) fn place(app: &App, raw: &str, purpose: Use) -> Api<PathBuf> {
    let home = home().ok_or_else(|| bad("This server account has no home folder."))?;
    check(raw, &home, &protected(app), purpose)
}

fn check(raw: &str, home: &Path, protected: &[PathBuf], purpose: Use) -> Api<PathBuf> {
    let home = home.to_path_buf();
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return Err(bad("Name a folder, such as ~/Repos."));
    }
    let path = if raw == "~" {
        home.clone()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    };
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(bad("Use a full folder path, such as ~/Repos/app."));
    }
    let path = path
        .canonicalize()
        .map_err(|_| bad(&format!("{} isn't a folder on this server.", shown(&path))))?;
    if !path.is_dir() {
        return Err(bad(&format!("{} isn't a folder.", shown(&path))));
    }
    let inside = path.strip_prefix(&home).map_err(|_| bad(OFF_LIMITS))?;
    if inside
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    {
        return Err(bad(OFF_LIMITS));
    }
    if purpose == Use::Project && path == home {
        return Err(bad("Choose the project's own folder, not the home folder."));
    }
    for place in protected {
        if path.starts_with(place) || (purpose == Use::Project && place.starts_with(&path)) {
            return Err(bad(OFF_LIMITS));
        }
    }
    Ok(path)
}

fn git(dir: &Path) -> tokio::process::Command {
    let mut cmd = process::command(Path::new("/usr/bin/git"), dir);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "gc.auto=0",
            "-c",
            "protocol.allow=never",
        ]);
    cmd
}

pub(super) async fn query(dir: &Path, args: &[&str], limit: usize) -> Option<String> {
    let mut cmd = git(dir);
    cmd.args(args);
    tokio::time::timeout(GIT_TIMEOUT, process::output(&mut cmd, limit))
        .await
        .ok()?
        .ok()
}

struct Folder {
    path: PathBuf,
    v1: bool,
    /// None: not the root of a Git checkout.
    git: Option<Git>,
}

struct Git {
    /// The main checkout when this is a linked worktree.
    worktree_of: Option<PathBuf>,
    /// None when Git could not list the changes.
    changes: Option<usize>,
}

async fn inspect(path: PathBuf) -> Folder {
    let v1 = std::fs::symlink_metadata(path.join(".super-coder")).is_ok_and(|m| m.is_dir());
    let mut git = None;
    if std::fs::symlink_metadata(path.join(".git")).is_ok()
        && let Some(out) = query(
            &path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ],
            16384,
        )
        .await
        && let [top, dir, common] = out.lines().collect::<Vec<_>>()[..]
        && Path::new(top) == path
    {
        let common = Path::new(common)
            .canonicalize()
            .unwrap_or_else(|_| common.into());
        let dir = Path::new(dir).canonicalize().unwrap_or_else(|_| dir.into());
        let worktree_of = (dir != common)
            .then(|| common.parent().map(Path::to_path_buf))
            .flatten();
        let changes = query(
            &path,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--no-renames",
                "--untracked-files=normal",
                "--ignore-submodules=all",
            ],
            4 * 1024 * 1024,
        )
        .await
        .map(|s| s.split('\0').filter(|e| !e.is_empty()).count());
        git = Some(Git {
            worktree_of,
            changes,
        });
    }
    Folder { path, v1, git }
}

impl Folder {
    fn describe(&self, projects: &[(String, Known)]) -> String {
        let mut parts = Vec::new();
        match &self.git {
            None => parts.push("not a Git checkout".to_owned()),
            Some(g) => {
                parts.push(match &g.worktree_of {
                    Some(main) => format!("worktree of {}", shown(main)),
                    None => "repository".into(),
                });
                parts.push(match g.changes {
                    Some(0) => "clean".into(),
                    Some(1) => "1 uncommitted change".into(),
                    Some(n) => format!("{n} uncommitted changes"),
                    None => "changes unknown".into(),
                });
            }
        }
        parts.push(if self.v1 { "v1 data" } else { "no v1 data" }.into());
        if let Some((handle, p)) = projects
            .iter()
            .find(|(_, p)| Path::new(&p.path) == self.path)
        {
            parts.push(format!("already project {handle} {}", json!(p.name)));
        }
        format!("- {}: {}", shown(&self.path), parts.join(", "))
    }
}

pub(super) async fn find(app: &App, root: &Path, projects: &[(String, Known)]) -> String {
    let guarded = protected(app);
    let mut children: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| {
                    !e.file_name().to_string_lossy().starts_with('.')
                        && e.file_type().is_ok_and(|t| t.is_dir())
                })
                .map(|e| e.path())
                .filter(|p| !guarded.iter().any(|g| p.starts_with(g) || g.starts_with(p)))
                .collect()
        })
        .unwrap_or_default();
    children.sort();
    let more = children.len().saturating_sub(MAX_FOLDERS);
    children.truncate(MAX_FOLDERS);
    let mut lines = Vec::new();
    for path in std::iter::once(root.to_path_buf()).chain(children) {
        let folder = inspect(path).await;
        if folder.v1 || folder.git.is_some() {
            lines.push(folder.describe(projects));
        }
    }
    let mut receipt = match lines.len() {
        0 => format!("Looked in {}: no Git checkouts or v1 data.", shown(root)),
        1 => format!("Looked in {}: 1 folder.", shown(root)),
        n => format!("Looked in {}: {n} folders.", shown(root)),
    };
    for line in lines {
        receipt.push('\n');
        receipt.push_str(&line);
    }
    if more > 0 {
        receipt.push_str(&format!(
            "\n{more} more folders weren't checked. Look in a narrower folder."
        ));
    }
    receipt
}

/// The bundled exporter from this server's own install.
fn exporter() -> Api<PathBuf> {
    let root = crate::server_update::install::detect()
        .map(|i| i.root.clone())
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            exe.ancestors()
                .skip(1)
                .take(3)
                .find(|dir| dir.join("scripts/subfloor-v1-export").is_file())
                .map(Path::to_path_buf)
        })
        .ok_or_else(|| conflict("This server's install has no v1 exporter."))?;
    let script = root.join("scripts/subfloor-v1-export");
    if !std::fs::symlink_metadata(&script).is_ok_and(|m| m.is_file()) {
        return Err(conflict("This server's install has no v1 exporter."));
    }
    Ok(script)
}

fn python() -> Api<&'static Path> {
    ["/usr/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .ok_or_else(|| {
            conflict("Python 3 isn't installed on this server. The v1 exporter needs it.")
        })
}

fn exports(app: &App, project: Uuid) -> PathBuf {
    app.cfg.state.join("v1-exports").join(project.to_string())
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

pub(super) struct Export {
    pub bytes: Vec<u8>,
    pub made: SystemTime,
}

/// The newest export the host wrote for this project.
pub(super) fn latest(app: &App, project: Uuid) -> Option<Export> {
    let base = exports(app, project);
    let name = std::fs::read_to_string(base.join("latest")).ok()?;
    let name = Uuid::parse_str(name.trim()).ok()?;
    let file = base.join(name.to_string()).join("knowledge.json");
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_EXPORT {
        return None;
    }
    Some(Export {
        bytes: std::fs::read(&file).ok()?,
        made: meta.modified().ok()?,
    })
}

pub(super) fn counts(bytes: &[u8]) -> String {
    let data: Value = serde_json::from_slice(bytes).unwrap_or_default();
    [
        "streams",
        "features",
        "documents",
        "decisions",
        "flags",
        "tasks",
    ]
    .iter()
    .map(|k| format!("{} {k}", data[k].as_array().map_or(0, Vec::len)))
    .collect::<Vec<_>>()
    .join(", ")
}

/// The exporter's "Changed to fit Next" list, as a count. Empty when none.
pub(super) fn changed(bytes: &[u8]) -> String {
    let data: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let list = data["conversions"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return String::new();
    }
    let records = list
        .iter()
        .map(|c| (c["kind"].to_string(), c["id"].to_string()))
        .collect::<std::collections::HashSet<_>>()
        .len();
    format!(
        " Changed to fit Next: {} {} in {records} {}; content is kept and the import preview lists them.",
        list.len(),
        if list.len() == 1 { "change" } else { "changes" },
        if records == 1 { "record" } else { "records" }
    )
}

/// Likely secrets in an export: where and what kind, never the value.
pub(super) fn scan(bytes: &[u8]) -> Vec<String> {
    let data: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let mut found = Vec::new();
    fn walk(value: &Value, at: &str, found: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                for kind in kinds(text) {
                    found.push(format!("{at}: {kind}"));
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    let label = match item.get("id").and_then(Value::as_i64) {
                        Some(id) => format!("{} {id}", singular(at)),
                        None => format!("{} {}", singular(at), i + 1),
                    };
                    walk(item, &label, found);
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields {
                    let label = if at.is_empty() || item.is_array() {
                        key.clone()
                    } else {
                        format!("{at} {key}")
                    };
                    walk(item, &label, found);
                }
            }
            _ => {}
        }
    }
    walk(&data, "", &mut found);
    found
}

fn singular(list: &str) -> String {
    list.strip_suffix('s').unwrap_or(list).to_owned()
}

fn token_kind(word: &str) -> Option<&'static str> {
    let rest = |prefix: &str| word.strip_prefix(prefix).map(str::len).unwrap_or(0);
    let alnum = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric());
    let url_safe = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if (word.starts_with("AKIA") || word.starts_with("ASIA"))
        && word.len() == 20
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Some("AWS access key");
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if rest(prefix) >= 36 && alnum(&word[prefix.len()..]) {
            return Some("GitHub token");
        }
    }
    if rest("github_pat_") >= 22 && url_safe(&word[11..]) {
        return Some("GitHub token");
    }
    if rest("sk-") >= 20 && url_safe(&word[3..]) && word[3..].bytes().any(|b| b.is_ascii_digit()) {
        return Some("API key");
    }
    if ["xoxa-", "xoxb-", "xoxp-", "xoxr-", "xoxs-", "xoxo-"]
        .iter()
        .any(|p| rest(p) >= 10)
    {
        return Some("Slack token");
    }
    if rest("AIza") == 35 && url_safe(&word[4..]) {
        return Some("Google API key");
    }
    let parts: Vec<_> = word.split('.').collect();
    if word.starts_with("eyJ")
        && parts.len() == 3
        && parts.iter().all(|p| p.len() >= 10 && url_safe(p))
    {
        return Some("JSON web token");
    }
    None
}

/// Kinds of likely secrets in one text, each kind once.
pub(super) fn kinds(text: &str) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    let mut add = |kind: &'static str| {
        if !kinds.contains(&kind) {
            kinds.push(kind)
        }
    };
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        add("private key");
    }
    let separators = |c: char| c.is_whitespace() || "\"'`,;()[]{}<>|=:".contains(c);
    for word in text
        .split(separators)
        .map(|w| w.trim_matches(|c: char| ".!?".contains(c)))
        .filter(|w| w.len() >= 16)
    {
        if let Some(kind) = token_kind(word) {
            add(kind);
        }
    }
    let lower = text.to_ascii_lowercase();
    for key in [
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "token",
        "access_key",
    ] {
        let mut at = 0;
        while let Some(i) = lower[at..].find(key) {
            let after = &text[at + i + key.len()..];
            at += i + key.len();
            let after = after.trim_start_matches(['"', '\'', ' ']);
            let Some(value) = after.strip_prefix(['=', ':']) else {
                continue;
            };
            let value = value
                .trim_start_matches([' ', '"', '\''])
                .split(|c: char| c.is_whitespace() || "\"'`,;".contains(c))
                .next()
                .unwrap_or_default();
            if value.len() >= 12
                && value.bytes().any(|b| b.is_ascii_digit())
                && value.bytes().any(|b| b.is_ascii_alphabetic())
                && !value.starts_with(['<', '$', '{', '*'])
            {
                add("password or token assignment");
            }
        }
    }
    if crate::vault::scrub::contains_secret(text) {
        add("a value stored in the vault");
    }
    kinds
}

pub(super) fn findings(list: &[String]) -> String {
    let shown: Vec<_> = list.iter().take(12).map(|f| format!("- {f}")).collect();
    let mut text = format!(
        "The secret check flagged {} {}. Values are not shown.\n{}",
        list.len(),
        if list.len() == 1 { "place" } else { "places" },
        shown.join("\n")
    );
    if list.len() > 12 {
        text.push_str(&format!("\n- and {} more", list.len() - 12));
    }
    text
}

async fn cancelled(app: &App, run: Uuid) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT cancel_requested OR status<>'running' FROM runs WHERE id=$1",
    )
    .bind(run)
    .fetch_one(&app.db)
    .await
    .unwrap_or(true)
}

impl Session<'_> {
    pub(super) async fn progress(&self, text: &str) {
        let _ = sqlx::query(
            "UPDATE runs SET progress=$2 WHERE id=$1 AND status='running' AND NOT cancel_requested",
        )
        .bind(self.run)
        .bind(text)
        .execute(&self.app.db)
        .await;
        self.app.private_changed(LOCAL);
    }

    /// Save a receipt for a step that changed nothing in the database.
    pub(super) async fn note(&mut self, receipt: &str) -> Api<()> {
        let tx = self.begin(None).await?;
        self.commit(tx, receipt).await
    }

    /// Handle a server operation, or hand the action back.
    pub(super) async fn server(
        &mut self,
        action: Action,
        projects: &[(String, Known)],
    ) -> Result<Api<()>, Box<Action>> {
        let pick = |handle: &str| {
            projects
                .iter()
                .find(|(h, _)| h == handle)
                .map(|(_, k)| k.clone())
                .ok_or_else(|| bad("Choose a project from the current server picture."))
        };
        Ok(match action {
            Action::FindV1 { folder } => self.find_v1(&folder, projects).await,
            Action::AddProject { folder } => self.add_project(&folder, projects).await.map(drop),
            Action::ExportV1 { project } => match pick(&project) {
                Ok(k) => self.export_v1(&k).await.map(drop),
                Err(e) => Err(e),
            },
            Action::CheckExport { project } => match pick(&project) {
                Ok(k) => self.check_export(&k).await,
                Err(e) => Err(e),
            },
            Action::PreviewImport { project } => match pick(&project) {
                Ok(k) => self.preview_import(&k).await,
                Err(e) => Err(e),
            },
            Action::ImportV1 {
                project,
                accept_flagged,
            } => match pick(&project) {
                Ok(k) => self.import_v1(&k, accept_flagged).await,
                Err(e) => Err(e),
            },
            Action::UndoImport { project } => match pick(&project) {
                Ok(k) => self.undo_import(&k).await,
                Err(e) => Err(e),
            },
            Action::OnboardV1 { folder } => self.onboard_v1(&folder, projects).await,
            other => return Err(Box::new(other)),
        })
    }

    async fn find_v1(&mut self, folder: &str, projects: &[(String, Known)]) -> Api<()> {
        let root = place(self.app, folder, Use::Search)?;
        drop(self.begin(None).await?);
        self.progress(&format!("Looking in {}", shown(&root))).await;
        let receipt = find(self.app, &root, projects).await;
        self.note(&receipt).await
    }

    async fn add_project(&mut self, folder: &str, projects: &[(String, Known)]) -> Api<Known> {
        let root = place(self.app, folder, Use::Project)?;
        if let Some((handle, p)) = projects.iter().find(|(_, p)| Path::new(&p.path) == root) {
            return Err(conflict(&format!(
                "{} is already project {handle} {}.",
                shown(&root),
                json!(p.name)
            )));
        }
        let mut tx = self.begin(None).await?;
        let value = crate::api::add_existing(&mut tx, &root).await?;
        let known = Known {
            id: value["id"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .ok_or_else(stale)?,
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            path: value["path"].as_str().unwrap_or_default().to_owned(),
        };
        self.commit(
            tx,
            &format!(
                "Added project {} from {}: solo, on Local.",
                json!(known.name),
                shown(&root)
            ),
        )
        .await?;
        Ok(known)
    }

    /// Run the bundled exporter on the project's folder. Returns the secret
    /// check's findings; the receipt has the counts.
    async fn export_v1(&mut self, k: &Known) -> Api<Vec<String>> {
        let folder = place(self.app, &k.path, Use::Project)?;
        let (script, python) = (exporter()?, python()?);
        drop(self.begin(None).await?);
        self.progress(&format!("Exporting {}", json!(k.name))).await;
        let base = exports(self.app, k.id);
        let id = Uuid::new_v4();
        let dir = base.join(id.to_string());
        private_dir(&self.app.cfg.state.join("v1-exports"))
            .and_then(|_| private_dir(&base))
            .and_then(|_| private_dir(&dir))
            .map_err(|_| {
                conflict("Couldn't create a private export folder in Subfloor's state.")
            })?;
        let result = self.run_exporter(python, &script, &folder, &dir).await;
        if let Err(e) = result {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        let file = dir.join("knowledge.json");
        let bytes = std::fs::read(&file)
            .ok()
            .filter(|b| b.len() as u64 <= MAX_EXPORT)
            .ok_or_else(|| conflict("The exporter finished without a readable knowledge file."))?;
        let marker = base.join(".latest");
        std::fs::write(&marker, id.to_string())
            .and_then(|_| std::fs::rename(&marker, base.join("latest")))
            .map_err(|_| conflict("Couldn't record the new export."))?;
        // Keep one export and its v1 backup per project: the newest.
        if let Ok(entries) = std::fs::read_dir(&base) {
            for entry in entries.filter_map(Result::ok) {
                if entry.file_name() != dir.file_name().unwrap_or_default()
                    && Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok()
                {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        let found = scan(&bytes);
        let check = if found.is_empty() {
            "The secret check found nothing.".to_owned()
        } else {
            findings(&found)
        };
        self.note(&format!(
            "Exported {}'s v1 knowledge: {}.{}\n{check}",
            json!(k.name),
            counts(&bytes),
            changed(&bytes)
        ))
        .await?;
        Ok(found)
    }

    async fn run_exporter(
        &self,
        python: &Path,
        script: &Path,
        folder: &Path,
        dir: &Path,
    ) -> Api<()> {
        // A cleared environment: the exporter finds v1's private state from
        // the home, as v1 did. Only the chosen folder is an input.
        let mut cmd = process::harness_command(python, dir);
        cmd.arg("-I")
            .arg("-B")
            .arg(script)
            .arg(dir.join("backup.db"))
            .arg("--from")
            .arg(folder)
            .arg("--output")
            .arg(dir.join("knowledge.json"));
        if let Some(home) = home() {
            cmd.env("HOME", home);
        }
        if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
            cmd.env("XDG_STATE_HOME", state);
        }
        let run = process::execute(&mut cmd, &[], |out| process::capture(out, 65536));
        tokio::pin!(run);
        // Ten minutes at most, and never past the request's own end.
        let limit = self.deadline.map_or(EXPORT_TIMEOUT, |end| {
            end.saturating_duration_since(tokio::time::Instant::now())
                .min(EXPORT_TIMEOUT)
        });
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        let (status, _, err) = loop {
            tokio::select! {
                result = &mut run => break result.map_err(|_| conflict("The v1 exporter couldn't start."))?,
                _ = &mut deadline => return Err(conflict(if limit < EXPORT_TIMEOUT {
                    "The v1 export reached this request's time limit and was stopped. Ask DevOps to export it again."
                } else {
                    "The v1 export took longer than 10 minutes and was stopped."
                })),
                _ = tick.tick() => {
                    if *self.stop.borrow() || cancelled(self.app, self.run).await {
                        return Err(conflict("Stopped the v1 export."));
                    }
                }
            }
        };
        if !status.success() {
            let said = err.display();
            let said = said.trim();
            return Err(conflict(&if said.is_empty() {
                "The v1 exporter failed without a message.".to_owned()
            } else {
                format!("The v1 exporter stopped:\n{said}")
            }));
        }
        Ok(())
    }

    async fn check_export(&mut self, k: &Known) -> Api<()> {
        let export = latest(self.app, k.id).ok_or_else(|| no_export(k))?;
        let found = scan(&export.bytes);
        let receipt = if found.is_empty() {
            format!(
                "Checked {}'s latest export: the secret check found nothing.",
                json!(k.name)
            )
        } else {
            format!(
                "Checked {}'s latest export.\n{}",
                json!(k.name),
                findings(&found)
            )
        };
        self.note(&receipt).await
    }

    async fn preview_import(&mut self, k: &Known) -> Api<()> {
        let export = latest(self.app, k.id).ok_or_else(|| no_export(k))?;
        let mut tx = self.begin(None).await?;
        let (preview, _) =
            crate::legacy::exchange(&mut tx, k.id, export.bytes, false, None).await?;
        let receipt = if preview["state"] == "preview" {
            format!(
                "Previewed {}'s import: {}. Decisions would arrive proposed. Nothing was saved.",
                json!(k.name),
                imported(&preview)
            )
        } else {
            format!("{} already has this import.", json!(k.name))
        };
        self.commit(tx, &receipt).await
    }

    async fn import_v1(&mut self, k: &Known, accept_flagged: bool) -> Api<()> {
        let export = latest(self.app, k.id).ok_or_else(|| no_export(k))?;
        let found = scan(&export.bytes);
        if !found.is_empty() {
            let started = sqlx::query_scalar::<_, f64>(
                "SELECT extract(epoch FROM created_at)::float8 FROM runs WHERE id=$1",
            )
            .bind(self.run)
            .fetch_one(&self.app.db)
            .await?;
            let made = export
                .made
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(f64::MAX, |d| d.as_secs_f64());
            // The owner decides on flagged content after seeing the flags:
            // never within the request that produced them.
            if !(accept_flagged && made < started) {
                return Err(conflict(&format!(
                    "Didn't import {}: the secret check flagged its export. The owner decides: remove them in v1 and export again, or ask to import anyway.\n{}",
                    json!(k.name),
                    findings(&found)
                )));
            }
        }
        let mut tx = self.begin(None).await?;
        let (preview, _) =
            crate::legacy::exchange(&mut tx, k.id, export.bytes.clone(), false, None).await?;
        if preview["state"] != "preview" {
            return self
                .commit(tx, &format!("{} already has this import.", json!(k.name)))
                .await;
        }
        let token = preview["token"].as_str().ok_or_else(stale)?.to_owned();
        let (receipt, _) =
            crate::legacy::exchange(&mut tx, k.id, export.bytes, false, Some(&token)).await?;
        let flagged = if found.is_empty() {
            ""
        } else {
            " The owner chose to import it despite the secret check."
        };
        self.commit(
            tx,
            &format!(
                "Imported {}'s v1 knowledge: {}. Decisions wait as proposed for the owner to accept. Undo stays available on the project's import screen until it changes.{flagged}",
                json!(k.name),
                imported(&receipt)
            ),
        )
        .await
    }

    async fn undo_import(&mut self, k: &Known) -> Api<()> {
        let mut tx = self.begin(None).await?;
        let current = crate::legacy::latest(&mut tx, k.id)
            .await?
            .filter(|r| r["state"] == "imported");
        let Some(current) = current else {
            return self
                .commit(tx, &format!("{} has no v1 import to undo.", json!(k.name)))
                .await;
        };
        let id = current["id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or_else(stale)?;
        let (_, changed) = crate::legacy::undo_import(&mut tx, k.id, id).await?;
        self.commit(tx, &format!("Undid {}'s v1 import.", json!(k.name)))
            .await?;
        if changed {
            self.app.markdown.revoke(k.id, LOCAL);
        }
        Ok(())
    }

    /// Add, export, check and import one v1 folder. Each part saves its own
    /// receipt; the first failure or flag stops it.
    async fn onboard_v1(&mut self, folder: &str, projects: &[(String, Known)]) -> Api<()> {
        let root = place(self.app, folder, Use::Project)?;
        let k = match projects.iter().find(|(_, p)| Path::new(&p.path) == root) {
            Some((_, k)) => k.clone(),
            None => self.add_project(folder, projects).await?,
        };
        let mut tx = self.begin(None).await?;
        let current = crate::legacy::latest(&mut tx, k.id).await?;
        drop(tx);
        if current.is_some_and(|r| r["state"] == "imported") {
            return self
                .note(&format!(
                    "{} already has a v1 import. Skipped it.",
                    json!(k.name)
                ))
                .await;
        }
        let found = self.export_v1(&k).await?;
        if !found.is_empty() {
            return Err(conflict(&format!(
                "Stopped before importing {}. The owner decides on what the secret check flagged.",
                json!(k.name)
            )));
        }
        self.import_v1(&k, false).await
    }
}

fn no_export(k: &Known) -> crate::ApiError {
    conflict(&format!(
        "{} has no export from this server yet. Export it first.",
        json!(k.name)
    ))
}

fn imported(summary: &Value) -> String {
    let c = &summary["counts"];
    let n = |key: &str| c[key].as_u64().unwrap_or_default();
    let changed = match n("changed") {
        0 => String::new(),
        1 => ", 1 record changed to fit Next".into(),
        k => format!(", {k} records changed to fit Next"),
    };
    format!(
        "{} streams, {} features, {} documents, {} decisions, {} flags ({} open), {} tasks{changed}",
        n("streams"),
        n("features"),
        n("documents"),
        n("decisions"),
        n("flags"),
        n("open_flags"),
        n("tasks")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secret_check_names_kinds_and_places_never_values() {
        let key = format!("sk-{}", "a1".repeat(12));
        // Assembled here so the source holds no text that reads as a real key.
        let pem = format!(
            "-----BEGIN OPENSSH {0} KEY-----\nabc\n-----END OPENSSH {0} KEY-----",
            "PRIVATE"
        );
        let export = json!({"format":"subfloor-v1-knowledge","decisions":[
            {"id":12,"text":format!("Use the key {key} for staging."),"rationale":"Fine."},
            {"id":13,"text":"Rotate the API key each quarter.","rationale":"password: <your password>"}],
            "documents":[{"id":7,"body":pem}],
            "flags":[{"id":3,"description":"db_password=Hunter2Hunter2x then restart"},
                     {"id":4,"description":format!("ghp_{}", "x".repeat(36))}]});
        let found = scan(export.to_string().as_bytes());
        assert_eq!(
            found,
            vec![
                "decision 12 text: API key",
                "document 7 body: private key",
                "flag 3 description: password or token assignment",
                "flag 4 description: GitHub token",
            ]
        );
        let text = findings(&found);
        assert!(!text.contains(&key) && !text.contains("Hunter2") && text.contains("4 places"));
        for clean in [
            "token: see the vault entry",
            "The password must be at least 12 characters.",
            "secret=${{ secrets.DEPLOY }}",
            "sk-learn is a library",
            "AKIA is the prefix of an AWS key",
        ] {
            assert!(kinds(clean).is_empty(), "{clean}");
        }
        assert_eq!(
            kinds(&format!("AKIA{}", "ABCDEFGHIJKLMNOP")),
            ["AWS access key"]
        );
    }

    #[test]
    fn folders_stay_in_the_home_outside_protected_places() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let home = base.join("home");
        let state = home.join("subfloor-state");
        let codex = home.join("codex-home");
        for dir in [
            "home/Repos/app/src",
            "home/.ssh",
            "home/.config/gh",
            "home/subfloor-state/v1-exports",
            "home/codex-home",
            "outside/secret",
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(base.join("outside"), home.join("Repos/escape")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("Repos/keys")).unwrap();
        std::os::unix::fs::symlink(&state, home.join("Repos/state-link")).unwrap();
        let guarded = [state.clone(), codex.clone()];
        let ok = |raw: &str, purpose| check(raw, &home, &guarded, purpose);
        let refused = |raw: &str, purpose| ok(raw, purpose).unwrap_err().1;
        assert_eq!(
            ok(home.join("Repos/app").to_str().unwrap(), Use::Project)
                .ok()
                .unwrap(),
            home.join("Repos/app")
        );
        assert_eq!(
            ok(home.join("Repos").to_str().unwrap(), Use::Search)
                .ok()
                .unwrap(),
            home.join("Repos")
        );
        // The home itself can be searched; it contains the state, which find skips.
        assert_eq!(ok(home.to_str().unwrap(), Use::Search).ok().unwrap(), home);
        assert!(refused(home.to_str().unwrap(), Use::Project).contains("own folder"));
        for (raw, purpose) in [
            (state.to_str().unwrap().to_owned(), Use::Search),
            (
                state.join("v1-exports").to_str().unwrap().to_owned(),
                Use::Project,
            ),
            (codex.to_str().unwrap().to_owned(), Use::Search),
            (home.join(".ssh").to_str().unwrap().to_owned(), Use::Search),
            (
                home.join(".config/gh").to_str().unwrap().to_owned(),
                Use::Project,
            ),
            (
                base.join("outside/secret").to_str().unwrap().to_owned(),
                Use::Project,
            ),
            ("/".to_owned(), Use::Search),
            (
                home.join("Repos/escape").to_str().unwrap().to_owned(),
                Use::Search,
            ),
            (
                home.join("Repos/keys").to_str().unwrap().to_owned(),
                Use::Search,
            ),
            (
                home.join("Repos/state-link").to_str().unwrap().to_owned(),
                Use::Project,
            ),
        ] {
            assert_eq!(refused(&raw, purpose), OFF_LIMITS, "{raw}");
        }
        for raw in [
            "Repos/app",
            "",
            "~user/Repos",
            &format!("{}/Repos/../Repos/app", home.display()),
        ] {
            assert!(
                refused(raw, Use::Project).contains("full folder path") || raw.is_empty(),
                "{raw}"
            );
        }
        assert!(
            refused(home.join("Repos/missing").to_str().unwrap(), Use::Search)
                .contains("isn't a folder")
        );
    }

    #[test]
    fn changes_to_fit_are_counted_by_record() {
        assert_eq!(changed(json!({"tasks":[]}).to_string().as_bytes()), "");
        let export = json!({"conversions":[
            {"kind":"task","id":1,"field":"title","change":"shortened"},
            {"kind":"task","id":1,"field":"body","change":"moved"},
            {"kind":"flag","id":4,"field":"body","change":"moved"}]});
        assert_eq!(
            changed(export.to_string().as_bytes()),
            " Changed to fit Next: 3 changes in 2 records; content is kept and the import preview lists them."
        );
        let summary = json!({"counts":{"streams":1,"changed":2}});
        assert!(imported(&summary).ends_with(", 0 tasks, 2 records changed to fit Next"));
    }

    #[test]
    fn counts_read_each_list() {
        let export = json!({"streams":[{}],"features":[{},{}],"decisions":[],"tasks":[{}]});
        assert_eq!(
            counts(export.to_string().as_bytes()),
            "1 streams, 2 features, 0 documents, 0 decisions, 0 flags, 1 tasks"
        );
    }
}
