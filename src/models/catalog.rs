//! The models each harness offers the acting login, read from the harness
//! itself without starting a model turn. Claude Code lists them in its
//! stream-json `initialize` control response, Codex in app-server
//! `model/list`. Lists are cached per login and provider, so opening a form
//! never runs a CLI unless the list is old, the CLI changed or the operator
//! asked for a refresh.
use super::{claude_effort, model_id, reserve};
use crate::{
    Api, App,
    auth::Operator,
    bad,
    changes::{About, What},
    runner::process,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Extension, State},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

/// A successful list stays current this long, in seconds.
pub(super) const TTL: i64 = 6 * 3600;
/// A failed or signed-out reading is retried after this many seconds.
const RETRY: i64 = 60;

const SIGNED_OUT: &str = "Sign in under Connections to list models.";
const MISSING: &str = "The CLI is not installed on this server.";
const BUSY: &str = "A CLI update is running. Refresh when it finishes.";
const CHECK: &str = "Check the CLI installation under Connections.";
const FAILED: &str = "The CLI did not return a model list.";
const NO_PROFILE: &str = "This login needs an accepted project membership.";
const BUILT_IN: &str = "Showing built-in names; the CLI did not provide a list.";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Model {
    /// The value the harness accepts. For a default entry, the model it
    /// currently resolves to, when the harness says so.
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    efforts: Option<Vec<String>>,
    /// The concrete model an alias stands for, when the harness says so.
    /// Kept for research records only; never sent to the pickers.
    #[serde(skip)]
    resolved: Option<String>,
    /// The harness says it takes no pictures. Never sent to the pickers.
    #[serde(skip)]
    text_only: bool,
}

impl Model {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn efforts(&self) -> Option<&[String]> {
        self.efforts.as_deref()
    }

    pub(crate) fn resolved(&self) -> Option<&str> {
        self.resolved.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Listing {
    status: &'static str,
    fetched_at: Option<i64>,
    reason: Option<&'static str>,
    default: Option<Model>,
    models: Vec<Model>,
}

impl Listing {
    /// Whether the harness answered with models this login can run.
    pub(crate) fn usable(&self) -> bool {
        matches!(self.status, "live" | "cached" | "fallback")
    }

    pub(crate) fn models(&self) -> &[Model] {
        &self.models
    }

    /// Whether a listed model, or the default one, takes pictures.
    pub(super) fn sees(&self, model: Option<&str>) -> Option<bool> {
        let found = match model {
            Some(id) => self.models.iter().find(|m| m.id == id),
            None => self.default.as_ref(),
        };
        found.map(|m| !m.text_only)
    }

    /// The CLI named no models: these are names every release accepts.
    pub(super) fn built_in(&self) -> bool {
        self.status == "fallback"
    }

    pub(super) fn disconnected(&self) -> bool {
        matches!(self.reason, Some(SIGNED_OUT | MISSING))
    }

    pub(super) fn refresh_issue(&self) -> Option<&'static str> {
        self.reason.filter(|_| !self.disconnected())
    }
}

#[derive(Debug, PartialEq)]
enum Read {
    Listed {
        default: Option<Model>,
        models: Vec<Model>,
    },
    BuiltIn,
    SignedOut,
    Missing,
    Busy,
    NotReady,
    NoProfile,
    Failed,
}

/// Executable path, size and modification time. An update replaces the
/// binary or the launcher's target, which retires the cached list.
type Stamp = (PathBuf, u64, i64);

struct Entry {
    listing: Listing,
    attempted: i64,
    stamp: Option<Stamp>,
}

static CACHE: LazyLock<Mutex<HashMap<(String, &'static str), Entry>>> =
    LazyLock::new(Mutex::default);
type Probe = tokio::sync::Mutex<()>;
type Probes = HashMap<(String, &'static str), Weak<Probe>>;
static PROBES: LazyLock<Mutex<Probes>> = LazyLock::new(Mutex::default);

/// Coalesce reads of one sign-in without making another profile wait.
pub(crate) fn probe_slot(login: &str, provider: &'static str) -> Arc<Probe> {
    let mut probes = PROBES.lock().unwrap();
    probes.retain(|_, slot| slot.strong_count() > 0);
    let entry = probes.entry((login.to_owned(), provider)).or_default();
    entry.upgrade().unwrap_or_else(|| {
        let slot = Arc::new(Probe::new(()));
        *entry = Arc::downgrade(&slot);
        slot
    })
}

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Short display text from a CLI. Anything long, multi-line or with markup
/// characters is dropped rather than cleaned up.
pub(super) fn text(value: &Value, max: usize) -> Option<&str> {
    let s = value.as_str()?.trim();
    (!s.is_empty()
        && s.chars().count() <= max
        && s.chars()
            .all(|c| c.is_alphanumeric() || " .,:;()/+&'’-·–—_[]%!?#".contains(c)))
    .then_some(s)
}

fn fresh(entry: &Entry, now: i64, stamp: &Option<Stamp>) -> bool {
    if entry.stamp.is_some() && stamp.is_some() && entry.stamp != *stamp {
        return false;
    }
    match entry.listing.status {
        "live" | "fallback" => entry
            .listing
            .fetched_at
            .is_some_and(|at| (0..TTL).contains(&(now - at))),
        _ => (0..RETRY).contains(&(now - entry.attempted)),
    }
}

fn unavailable(reason: &'static str) -> Listing {
    Listing {
        status: "unavailable",
        fetched_at: None,
        reason: Some(reason),
        default: None,
        models: Vec::new(),
    }
}

fn built_in() -> Vec<Model> {
    [
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
        ("fable", "Fable"),
    ]
    .into_iter()
    .map(|(id, label)| Model {
        id: id.into(),
        label: label.into(),
        description: None,
        efforts: None,
        resolved: None,
        text_only: false,
    })
    .collect()
}

// A transient failure keeps the last good list, marked as cached. Signing
// out or losing the installation clears it: those models cannot run.
fn settle(read: Read, previous: Option<&Listing>, now: i64) -> Listing {
    let keep = |reason| match previous {
        Some(p) if matches!(p.status, "live" | "cached") && !p.models.is_empty() => Listing {
            status: "cached",
            reason: Some(reason),
            ..p.clone()
        },
        _ => unavailable(reason),
    };
    match read {
        Read::Listed { default, models } => Listing {
            status: "live",
            fetched_at: Some(now),
            reason: None,
            default,
            models,
        },
        Read::BuiltIn => Listing {
            status: "fallback",
            fetched_at: Some(now),
            reason: Some(BUILT_IN),
            default: None,
            models: built_in(),
        },
        Read::SignedOut => unavailable(SIGNED_OUT),
        Read::Missing => unavailable(MISSING),
        Read::NoProfile => unavailable(NO_PROFILE),
        Read::Busy => keep(BUSY),
        Read::NotReady => keep(CHECK),
        Read::Failed => keep(FAILED),
    }
}

fn efforts(list: &Value, keep: fn(&str) -> bool) -> Option<Vec<String>> {
    list.as_array().map(|levels| {
        levels
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| keep(s))
            .take(10)
            .map(String::from)
            .collect()
    })
}

/// The `initialize` control response of Claude Code 2.1. Only each model's
/// value, display name, description and effort levels are kept, and whether
/// a sign-in exists. Account fields are never read.
fn parse_claude(frame: &Value) -> Read {
    let reply = &frame["response"];
    if frame["type"] != "control_response" || reply["request_id"] != REQUEST_ID {
        return Read::Failed;
    }
    // An older CLI may refuse initialize. It answered, but listed nothing.
    if reply["subtype"] != "success" {
        return Read::BuiltIn;
    }
    let data = &reply["response"];
    if data["account"]["tokenSource"] == "none" {
        return Read::SignedOut;
    }
    let mut seen = HashSet::new();
    let (mut default, mut models) = (None, Vec::new());
    for m in data["models"].as_array().into_iter().flatten().take(64) {
        let Some(id) = m["value"].as_str().filter(|s| model_id(s)) else {
            continue;
        };
        let model = Model {
            id: id.into(),
            label: text(&m["displayName"], 64).unwrap_or(id).into(),
            description: text(&m["description"], 160).map(String::from),
            efforts: if m["supportsEffort"] == false {
                Some(Vec::new())
            } else {
                efforts(&m["supportedEffortLevels"], claude_effort)
            },
            resolved: m["resolvedModel"]
                .as_str()
                .filter(|s| model_id(s))
                .map(String::from),
            text_only: false,
        };
        if id == "default" {
            let resolved = m["resolvedModel"].as_str().filter(|s| model_id(s));
            default.get_or_insert(Model {
                id: resolved.unwrap_or_default().into(),
                ..model
            });
        } else if seen.insert(id) {
            models.push(model);
        }
    }
    if models.is_empty() && default.is_none() {
        return Read::BuiltIn;
    }
    Read::Listed { default, models }
}

/// Rows already filtered by the Codex probe. The entry marked default
/// becomes the listing's default as well.
fn codex_rows(rows: &Value) -> Vec<Model> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["id"].as_str().filter(|s| model_id(s))?;
            Some(Model {
                id: id.into(),
                label: text(&row["label"], 64).unwrap_or(id).into(),
                description: text(&row["description"], 160).map(String::from),
                efforts: efforts(&row["efforts"], super::effort_level).filter(|e| !e.is_empty()),
                resolved: None,
                text_only: row["text_only"] == true,
            })
        })
        .collect()
}

fn codex_listed(rows: &Value) -> Read {
    let models = codex_rows(rows);
    if models.is_empty() {
        return Read::Failed;
    }
    let default = rows
        .as_array()
        .into_iter()
        .flatten()
        .position(|row| row["default"] == true)
        .and_then(|i| models.get(i).cloned());
    Read::Listed { default, models }
}

const REQUEST_ID: &str = "subfloor-models";

// Same cleared environment and restricted flags as a tool-less Claude Code
// consultation. The CLI answers initialize without a model request. Input
// closes before any user message, so no turn or session starts.
async fn initialize(cli: &Path, home: Option<&Path>) -> Result<Value> {
    control(cli, home, None).await
}

const USAGE_ID: &str = "subfloor-usage";

/// The plan's usage windows, as Claude Code itself reads them for `/usage`:
/// after `initialize`, `get_usage` on the same connection. No message is sent,
/// so no turn starts. A CLI that does not know the request refuses it.
pub(super) async fn usage(cli: &Path, home: Option<&Path>) -> Result<Value> {
    let ask = json!({"type":"control_request","request_id":USAGE_ID,
        "request":{"subtype":"get_usage","skip_behaviors":true}});
    let reply = control(cli, home, Some(ask)).await?;
    ensure!(
        reply["response"]["subtype"] == "success",
        "Claude Code gave no usage"
    );
    Ok(reply["response"]["response"].clone())
}

/// The answer to `initialize`, or to the one request that follows it.
async fn control(cli: &Path, home: Option<&Path>, mut then: Option<Value>) -> Result<Value> {
    let cwd = process::scratch()?;
    let runtime = process::scratch()?;
    let mut cmd = process::provider(cli, cwd.path(), "CLAUDE_CONFIG_DIR", home)?;
    cmd.env("XDG_RUNTIME_DIR", runtime.path())
        .env("TMPDIR", runtime.path())
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .args(["--print", "--verbose", "--output-format", "stream-json"])
        .args(["--input-format", "stream-json", "--replay-user-messages"])
        .args(["--restricted", "--safe-mode"])
        .args([
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--no-chrome",
        ])
        .args([
            "--settings",
            r#"{"disableAllHooks":true,"autoMemoryEnabled":false}"#,
        ])
        .args(["--tools", "", "--permission-mode", "dontAsk"])
        .args(["--permission-prompts", "none"])
        .args(["--no-session-persistence", "--max-turns", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let group = process::ProcessGroup(child.id().context("missing listing PID")? as i32);
    let mut input = child.stdin.take().context("no listing input")?;
    let output = child.stdout.take().context("no listing output")?;
    let mut lines = BufReader::new(output.take(1024 * 1024)).lines();
    let request = json!({"type":"control_request","request_id":REQUEST_ID,
        "request":{"subtype":"initialize"}});
    input.write_all(format!("{request}\n").as_bytes()).await?;
    let mut reply = None;
    while let Some(line) = lines.next_line().await? {
        let Ok(frame) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if frame["type"] != "control_response" {
            continue;
        }
        let Some(next) = then.take() else {
            reply = Some(frame);
            break;
        };
        ensure!(
            !matches!(parse_claude(&frame), Read::SignedOut),
            "Claude Code is signed out"
        );
        input.write_all(format!("{next}\n").as_bytes()).await?;
    }
    drop(input);
    drop(group);
    let _ = child.wait().await;
    reply.context("Claude Code closed without answering")
}

fn executable(cli: &Path) -> Option<PathBuf> {
    if cli.is_absolute() {
        return cli.canonicalize().ok();
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(cli))
        .find(|path| path.is_file())
        .and_then(|path| path.canonicalize().ok())
}

fn stamp(cli: &Path) -> Option<Stamp> {
    let path = executable(cli)?;
    let meta = path.metadata().ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((path, meta.len(), modified))
}

pub(super) fn codex_installed(app: &App) -> bool {
    executable(&app.cfg.codex).is_some()
}

async fn read_claude(app: &App, home: Option<&Path>) -> Read {
    let Ok(_cli) = app.harness.try_read() else {
        return Read::Busy;
    };
    if !crate::harness_updates::ready(app, "claude").await {
        return Read::NotReady;
    }
    match timeout(Duration::from_secs(10), initialize(&app.cfg.claude, home)).await {
        Ok(Ok(frame)) => parse_claude(&frame),
        Ok(Err(e))
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Read::Missing
        }
        _ => Read::Failed,
    }
}

async fn read_codex(app: &App, login: &str, home: Option<&Path>) -> Read {
    if app.harness.try_read().is_err() {
        return Read::Busy;
    }
    if !crate::harness_updates::ready(app, "codex").await {
        return Read::NotReady;
    }
    let Ok((cache, mut tx)) = reserve::inspect(app, login, home).await else {
        return Read::Failed;
    };
    if cache["signed_in"] == false {
        let _ = tx.commit().await;
        return Read::SignedOut;
    }
    let read = codex_listed(&cache["models"]);
    // Persist a non-empty list. Presets that follow a release still move
    // only on the explicit Refresh in Status.
    if matches!(read, Read::Listed { .. }) {
        let stored = sqlx::query(
            "UPDATE operators SET codex_cache=jsonb_set(coalesce(codex_cache,'{}'::jsonb),'{models}',$2),
                codex_checked_at=now() WHERE login=$1",
        )
        .bind(login)
        .bind(&cache["models"])
        .execute(&mut *tx)
        .await;
        if stored.is_err() {
            return Read::Failed;
        }
    }
    if tx.commit().await.is_err() {
        return Read::Failed;
    }
    read
}

// The Codex list survives a restart in the operator's private cache. A
// list saved before labels were recorded shows IDs until it expires.
async fn saved_codex(app: &App, login: &str) -> Option<Listing> {
    let (rows, at) = sqlx::query_as::<_, (Option<Value>, Option<i64>)>(
        "SELECT codex_cache->'models',extract(epoch FROM codex_checked_at)::bigint
         FROM operators WHERE login=$1",
    )
    .bind(login)
    .fetch_optional(&app.db)
    .await
    .ok()??;
    let (rows, at) = (rows?, at?);
    match codex_listed(&rows) {
        Read::Listed { default, models } => Some(Listing {
            status: "live",
            fetched_at: Some(at),
            reason: None,
            default,
            models,
        }),
        _ => None,
    }
}

/// The last list read, however old. Starts nothing.
pub(super) fn known(login: &str, provider: &'static str) -> Option<Listing> {
    let cache = CACHE.lock().unwrap();
    cache
        .get(&(login.to_owned(), provider))
        .map(|e| e.listing.clone())
}

/// Share the explicit refresh's list with the pickers without a second probe.
pub(super) fn remember_codex(app: &App, login: &str, cache: &Value) -> Listing {
    let read = if cache["signed_in"] == false {
        Read::SignedOut
    } else {
        codex_listed(&cache["models"])
    };
    let listing = settle(read, known(login, "codex").as_ref(), now());
    remember(
        (login.to_owned(), "codex"),
        listing.clone(),
        stamp(&app.cfg.codex),
    );
    listing
}

pub(super) async fn listing(
    app: &App,
    login: &str,
    provider: &'static str,
    force: bool,
) -> Listing {
    let cli = if provider == "claude" {
        &app.cfg.claude
    } else {
        &app.cfg.codex
    };
    let key = (login.to_owned(), provider);
    let cached = |stamp: &Option<Stamp>| {
        let cache = CACHE.lock().unwrap();
        cache
            .get(&key)
            .filter(|e| fresh(e, now(), stamp))
            .map(|e| e.listing.clone())
    };
    let mut stamp = stamp(cli);
    if !force && let Some(listing) = cached(&stamp) {
        return listing;
    }
    let _single = probe_slot(login, provider).lock_owned().await;
    // Another request may have read the CLI while this one waited.
    if !force && let Some(listing) = cached(&stamp) {
        return listing;
    }
    let previous = CACHE.lock().unwrap().get(&key).map(|e| e.listing.clone());
    if provider == "codex"
        && !force
        && previous.is_none()
        && let Some(saved) = saved_codex(app, login).await
        && saved
            .fetched_at
            .is_some_and(|at| (0..TTL).contains(&(now() - at)))
    {
        remember(key, saved.clone(), stamp);
        return saved;
    }
    let read = if stamp.is_none() {
        Read::Missing
    } else {
        match crate::connections::profile(app, login).await {
            Err(_) => Read::NoProfile,
            Ok(home) if provider == "claude" => read_claude(app, home.as_deref()).await,
            Ok(home) => read_codex(app, login, home.as_deref()).await,
        }
    };
    if stamp.is_some() {
        stamp = self::stamp(cli);
    }
    let listing = settle(read, previous.as_ref(), now());
    remember(key, listing.clone(), stamp);
    listing
}

fn remember(key: (String, &'static str), listing: Listing, stamp: Option<Stamp>) {
    CACHE.lock().unwrap().insert(
        key,
        Entry {
            listing,
            attempted: now(),
            stamp,
        },
    );
}

pub(super) async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
) -> Api {
    let (claude, codex, mut opencode, levels) = tokio::join!(
        listing(&app, &login, "claude", false),
        listing(&app, &login, "codex", false),
        crate::connections::opencode(&app, &login),
        crate::runner::opencode::levels(&app.cfg, &login)
    );
    if opencode.is_object() {
        opencode["efforts"] = json!(levels);
    }
    // OpenCode's list is the vault's, as Settings → Connections shows it,
    // with the effort levels OpenCode itself reports for each model.
    Ok(Json(
        json!({"now":now(),"claude":claude,"codex":codex,"opencode":opencode}),
    ))
}

#[derive(Deserialize)]
pub(super) struct Refresh {
    provider: String,
}

pub(super) async fn refresh(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(req): Json<Refresh>,
) -> Api {
    let provider = match req.provider.as_str() {
        "claude" => "claude",
        "codex" => "codex",
        _ => return Err(bad("Choose Codex or Claude Code.")),
    };
    let listing = listing(&app, &login, provider, true).await;
    if provider == "codex" && listing.status == "live" {
        app.private_changed_in(&login, What::about(About::Settings));
    }
    super::defaults::refresh(&app, &login);
    Ok(Json(json!({"now":now(),provider:listing})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let text = match name {
            "claude" => include_str!("fixtures/claude-initialize.json"),
            "claude-signed-out" => include_str!("fixtures/claude-initialize-signed-out.json"),
            "codex" => include_str!("fixtures/codex-model-list.json"),
            _ => unreachable!(),
        };
        serde_json::from_str(text).unwrap()
    }

    fn reply(models: Value) -> Value {
        json!({"type":"control_response","response":{"subtype":"success","request_id":REQUEST_ID,
            "response":{"account":{"email":"discard@example.test"},"models":models}}})
    }

    #[test]
    fn request_fixture_matches_the_request_sent() {
        let sent = json!({"type":"control_request","request_id":REQUEST_ID,
            "request":{"subtype":"initialize"}});
        let recorded: Value =
            serde_json::from_str(include_str!("fixtures/claude-initialize-request.json")).unwrap();
        assert_eq!(sent, recorded);
    }

    #[test]
    fn claude_initialize_lists_its_models_and_default() {
        let Read::Listed { default, models } = parse_claude(&fixture("claude")) else {
            panic!("not listed");
        };
        let default = default.unwrap();
        assert_eq!(default.id, "claude-opus-5-5");
        assert_eq!(default.label, "Default (recommended)");
        let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["opus", "fable", "sonnet", "haiku"]);
        assert_eq!(models[0].label, "Opus");
        assert_eq!(
            models[0].description.as_deref(),
            Some("Opus 5.5 · For complex work and everyday tasks")
        );
        assert_eq!(
            models[0].efforts.as_deref().unwrap(),
            ["low", "medium", "high", "xhigh", "max"]
        );
        let out = serde_json::to_string(&models).unwrap();
        assert!(!out.contains("redacted") && !out.contains("resolvedModel"));
    }

    #[test]
    fn claude_signed_out_and_older_replies() {
        assert_eq!(parse_claude(&fixture("claude-signed-out")), Read::SignedOut);
        let refused = json!({"type":"control_response","response":{"subtype":"error",
            "request_id":REQUEST_ID,"error":"Unsupported"}});
        assert_eq!(parse_claude(&refused), Read::BuiltIn);
        assert_eq!(parse_claude(&reply(Value::Null)), Read::BuiltIn);
        assert_eq!(
            parse_claude(&reply(json!([{"value":"bad id"}]))),
            Read::BuiltIn
        );
        let mut other = reply(json!([]));
        other["response"]["request_id"] = "other".into();
        assert_eq!(parse_claude(&other), Read::Failed);
        assert_eq!(parse_claude(&json!({"type":"system"})), Read::Failed);
    }

    #[test]
    fn claude_display_text_is_short_and_plain() {
        let read = parse_claude(&reply(json!([
            {"value":"sonnet","displayName":"Son\nnet","description":"<script>",
             "supportedEffortLevels":["low","ultra",3]},
            {"value":"sonnet","displayName":"Duplicate"},
            {"value":"--model=x","displayName":"Option"},
            {"value":"mini","displayName":"x".repeat(65),"supportsEffort":false,
             "supportedEffortLevels":["low"]},
        ])));
        let Read::Listed { default, models } = read else {
            panic!()
        };
        assert!(default.is_none());
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].label, "sonnet");
        assert_eq!(models[0].description, None);
        assert_eq!(models[0].efforts.as_deref().unwrap(), ["low"]);
        assert_eq!(models[1].label, "mini");
        assert_eq!(models[1].efforts.as_deref().unwrap(), [] as [&str; 0]);
    }

    #[test]
    fn codex_model_list_keeps_labels_and_marks_the_default() {
        let frame = fixture("codex");
        let rows: Vec<Value> = frame["result"]["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let mut row = json!({"id":m["model"],"efforts":m["supportedReasoningEfforts"]
                    .as_array().unwrap().iter().map(|e| e["reasoningEffort"].clone()).collect::<Vec<_>>()});
                row["label"] = m["displayName"].clone();
                row["description"] = m["description"].clone();
                if m["isDefault"] == true {
                    row["default"] = true.into();
                }
                row
            })
            .collect();
        let Read::Listed { default, models } = codex_listed(&json!(rows)) else {
            panic!()
        };
        let default = default.unwrap();
        assert_eq!(
            (default.id.as_str(), default.label.as_str()),
            ("gpt-6.3-astra", "GPT-6.3-Astra")
        );
        assert_eq!(models.len(), 9);
        assert_eq!(models[3].label, "GPT-6.1 Terra");
        // Codex reports levels such as max and ultra that leads do not accept.
        assert_eq!(
            models[0].efforts.as_deref().unwrap(),
            ["low", "medium", "high", "xhigh"]
        );
        assert_eq!(codex_listed(&json!([])), Read::Failed);
    }

    fn entry(status: &'static str, fetched: Option<i64>, attempted: i64) -> Entry {
        Entry {
            listing: Listing {
                status,
                fetched_at: fetched,
                reason: None,
                default: None,
                models: built_in(),
            },
            attempted,
            stamp: Some(("/cli".into(), 1, 1)),
        }
    }

    #[test]
    fn lists_expire_after_the_ttl_or_a_cli_change() {
        let same = Some(("/cli".into(), 1, 1));
        let live = entry("live", Some(1000), 1000);
        assert!(fresh(&live, 1000 + TTL - 1, &same));
        assert!(!fresh(&live, 1000 + TTL, &same));
        assert!(!fresh(&live, 999, &same), "clock moved back");
        assert!(!fresh(&live, 1001, &Some(("/cli".into(), 2, 1))));
        assert!(fresh(&live, 1001, &None), "unknown stamp keeps the list");
        let failed = entry("unavailable", None, 5000);
        assert!(fresh(&failed, 5000 + RETRY - 1, &same));
        assert!(!fresh(&failed, 5000 + RETRY, &same));
        let cached = entry("cached", Some(10), 5000);
        assert!(fresh(&cached, 5010, &same));
        assert!(!fresh(&cached, 5000 + RETRY, &same));
    }

    #[test]
    fn failures_keep_the_last_list_but_sign_out_clears_it() {
        let live = settle(
            Read::Listed {
                default: None,
                models: built_in(),
            },
            None,
            100,
        );
        assert_eq!((live.status, live.fetched_at), ("live", Some(100)));
        for (read, reason) in [
            (Read::Failed, FAILED),
            (Read::Busy, BUSY),
            (Read::NotReady, CHECK),
        ] {
            let kept = settle(read, Some(&live), 900);
            assert_eq!(kept.status, "cached");
            assert_eq!(kept.fetched_at, Some(100));
            assert_eq!(kept.reason, Some(reason));
            assert_eq!(kept.models, live.models);
            let again = settle(Read::Failed, Some(&kept), 950);
            assert_eq!((again.status, again.fetched_at), ("cached", Some(100)));
        }
        assert_eq!(settle(Read::Failed, None, 1), unavailable(FAILED));
        assert_eq!(
            settle(Read::SignedOut, Some(&live), 1),
            unavailable(SIGNED_OUT)
        );
        assert_eq!(settle(Read::Missing, Some(&live), 1), unavailable(MISSING));
        assert_eq!(settle(Read::NoProfile, None, 1), unavailable(NO_PROFILE));
        let fallback = settle(Read::BuiltIn, None, 7);
        assert_eq!(fallback.status, "fallback");
        assert_eq!(fallback.reason, Some(BUILT_IN));
        let ids: Vec<_> = fallback.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["opus", "sonnet", "haiku", "fable"]);
        assert_eq!(
            settle(Read::Failed, Some(&fallback), 9),
            unavailable(FAILED)
        );
    }

    #[tokio::test]
    async fn initialize_sends_one_control_request_and_no_message() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = process::scratch().unwrap();
        let cli = dir.path().join("mock");
        fs::write(&cli, r#"#!/bin/sh
set -eu
case " $* " in *" --no-session-persistence "*) ;; *) exit 1 ;; esac
case " $* " in *" --tools  --permission-mode dontAsk "*) ;; *) exit 1 ;; esac
[ -n "${CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:-}" ] && [ -z "${SF_STATE:-}" ]
read -r request
case "$request" in *'"subtype":"initialize"'*) ;; *) exit 1 ;; esac
echo '{"type":"system","subtype":"ui_invalidate"}'
echo '{"type":"control_response","response":{"subtype":"success","request_id":"subfloor-models","response":{"models":[{"value":"opus","displayName":"Opus"}]}}}'
if read -r more; then exit 1; fi
"#).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let frame = initialize(&cli, None).await.unwrap();
        let Read::Listed { models, .. } = parse_claude(&frame) else {
            panic!()
        };
        assert_eq!(models[0].label, "Opus");
        fs::write(&cli, "#!/bin/sh\nexit 0\n").unwrap();
        assert!(initialize(&cli, None).await.is_err());
        let missing = initialize(&dir.path().join("absent"), None)
            .await
            .unwrap_err();
        assert!(missing.downcast_ref::<std::io::Error>().is_some());
    }

    #[test]
    fn display_text() {
        assert_eq!(text(&json!(" GPT-6.1 Terra "), 64), Some("GPT-6.1 Terra"));
        assert_eq!(text(&json!("Opus 5.5 · Fast"), 64), Some("Opus 5.5 · Fast"));
        for bad in [
            json!(""),
            json!("a\tb"),
            json!("<b>"),
            json!("a{b}"),
            json!(3),
            json!("é".repeat(65)),
        ] {
            assert_eq!(text(&bad, 64), None, "{bad}");
        }
    }
}
