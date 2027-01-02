//! The local operator pairs an existing Tailscale identity with the Serve
//! proxy port. No incoming forwarded headers can configure that pairing.
use crate::{
    Api, App, Config,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, denied,
    login::{program, terminal},
    runner::{client, process},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, sync::Semaphore, time::timeout};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/connections", get(status))
        .route("/api/connections/open", post(open))
        .route("/api/connections/serve", post(pair))
        .route("/api/connections/profile", post(account))
        .route("/api/connections/devices", get(devices))
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Access {
    pub owner: String,
    pub host: Option<String>,
    /// The Serve HTTPS port when another app already uses 443. Absent means 443.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Visits from devices tagged `tag:sf-operator` are the owner. With no
    /// owner login the owner is `local`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub operators: bool,
}

/// The tag a machine needs before it may give operator devices access.
pub const SERVER_TAG: &str = "tag:sf-server";

impl Access {
    /// The paired address as a browser sends it in Host: the bare name on 443.
    pub fn address(&self) -> Option<String> {
        Some(address(self.host.as_deref()?, self.port.unwrap_or(443)))
    }

    pub fn load(cfg: &Config) -> Result<Self> {
        let file = cfg.state.join("serve.json");
        if cfg.tailnet_host.is_none() && file.try_exists()? {
            let saved: Self = serde_json::from_slice(&fs::read(file)?)?;
            ensure!(
                saved.host.as_deref().is_none_or(valid_host)
                    && saved.port != Some(0)
                    && (valid_login(&saved.owner) || (saved.operators && saved.owner == LOCAL)),
                "Check the Tailscale settings in serve.json"
            );
            return Ok(saved);
        }
        Ok(Self {
            host: cfg.tailnet_host.clone(),
            owner: cfg.owner.clone(),
            port: None,
            operators: false,
        })
    }

    fn set(self, app: &App, previous: Option<&str>) -> Result<()> {
        let mut access = app.access.write().expect("access settings");
        ensure!(access.host.as_deref() == previous, "Remote access changed");
        let file = app.cfg.state.join("serve.json");
        if self.host.is_some() {
            let mut temp = tempfile::NamedTempFile::new_in(&app.cfg.state)?;
            temp.write_all(&serde_json::to_vec(&self)?)?;
            temp.as_file().sync_all()?;
            temp.persist(file)?;
        } else if file.try_exists()? {
            fs::remove_file(file)?;
        }
        *access = self;
        app.markdown.disconnect();
        Ok(())
    }
}

fn address(host: &str, port: u16) -> String {
    if port == 443 {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

pub(crate) fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.ends_with(".ts.net")
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

pub(crate) fn valid_login(login: &str) -> bool {
    login.len() <= 255
        && !login.chars().any(|c| c.is_control() || c.is_whitespace())
        && login
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'))
}

// Never use a login as a path or inherit an operator's CLI override for another person.
// Resolving a manual profile must not initialize any CLI homes.
pub(crate) async fn profile_path<'e>(
    db: impl sqlx::PgExecutor<'e>,
    cfg: &Config,
    login: &str,
) -> sqlx::Result<Option<PathBuf>> {
    if login == LOCAL {
        return Ok(None);
    }
    let id = sqlx::query_scalar::<_, Uuid>(
        "SELECT profile_id FROM operators WHERE login=$1
            AND EXISTS (SELECT FROM members WHERE login=$1)",
    )
    .bind(login)
    .fetch_one(db)
    .await?;
    Ok(Some(cfg.state.join("profiles").join(id.to_string())))
}

pub async fn profile(app: &App, login: &str) -> Result<Option<PathBuf>> {
    let Some(home) = profile_path(&app.db, &app.cfg, login).await? else {
        return Ok(None);
    };
    for name in ["", ".codex", ".claude"] {
        let path = home.join(name);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)?;
        ensure!(
            path.canonicalize()? == path && path.is_dir(),
            "Profile unavailable"
        );
    }
    Ok(Some(home))
}

// Only report provider ids and model IDs from vault metadata. Reading
// settings never starts OpenCode, contacts the provider, opens a key or
// implies successful auth. A member sees their own keys' providers.
pub(crate) async fn opencode(app: &App, login: &str) -> Value {
    use crate::runner::opencode::{Executable, MISSING, UNTRUSTED, locate};
    let blocked = match locate(&app.cfg) {
        Executable::Off => return Value::Null,
        Executable::Missing => Some(MISSING),
        Executable::Untrusted => Some(UNTRUSTED),
        Executable::Found(_) => None,
    };
    if let Some(message) = blocked {
        return json!({"status":"unavailable","models":[],"providers":[],"message":message});
    }
    let legacy = login == LOCAL && crate::vault::import::legacy_found(&app.cfg.state);
    match crate::runner::opencode::models(&app.cfg, login, None).await {
        Ok((providers, models)) => json!({
            "status": if models.is_empty() { "unavailable" } else { "configured" },
            "models": models, "providers": providers, "legacy": legacy,
        }),
        Err(_) => json!({"status":"unavailable","models":[],"providers":[],"legacy":legacy}),
    }
}

#[derive(Deserialize)]
struct ProfileRequest {
    login: String,
}

async fn account(
    State(app): State<App>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(req): Json<ProfileRequest>,
) -> Api {
    if !local || req.login == LOCAL {
        return Err(denied());
    }
    let path = profile(&app, &req.login)
        .await
        .map_err(|_| bad("This login needs an accepted project membership."))?;
    Ok(Json(json!({"home": path})))
}

pub async fn provider_status(app: &App, kind: &str, profile: Option<&Path>) -> &'static str {
    provider_probe(app, kind, profile).await.0
}

/// Status plus, for Claude only, when the sign-in ends (unix seconds).
pub async fn provider_probe(
    app: &App,
    kind: &str,
    profile: Option<&Path>,
) -> (&'static str, Option<i64>) {
    let found = probe(app, kind, profile).await;
    // A check that could not be made says nothing about the sign-in.
    if matches!(kind, "codex" | "claude") && found.0 != "unavailable" {
        let key = (kind.to_owned(), profile.map(Path::to_owned));
        let before = SIGNED_IN.lock().unwrap().insert(key, found.0);
        if before.map_or(found.0 != "connected", |b| b != found.0) {
            app.changed_in(crate::changes::What::about(crate::changes::About::Settings));
        }
    }
    found
}

/// The last answer about each CLI's sign-in, by provider and profile.
type SignIns = HashMap<(String, Option<PathBuf>), &'static str>;
static SIGNED_IN: LazyLock<Mutex<SignIns>> = LazyLock::new(Mutex::default);

/// What the last check of this sign-in found. Starts nothing.
pub(crate) fn last_status(kind: &str, profile: Option<&Path>) -> Option<&'static str> {
    let key = (kind.to_owned(), profile.map(Path::to_owned));
    SIGNED_IN.lock().unwrap().get(&key).copied()
}

async fn probe(app: &App, kind: &str, profile: Option<&Path>) -> (&'static str, Option<i64>) {
    let _permit = if matches!(kind, "codex" | "claude") {
        let Ok(permit) = app.harness.try_read() else {
            return ("unavailable", None);
        };
        if !crate::harness_updates::ready(app, kind).await {
            return ("unavailable", None);
        }
        Some(permit)
    } else {
        None
    };
    let gh = program("SF_GH", "/usr/bin/gh");
    let (binary, config, args): (&Path, &str, &[&str]) = match kind {
        "codex" => (&app.cfg.codex, "CODEX_HOME", &["login", "status"]),
        "claude" => (&app.cfg.claude, "CLAUDE_CONFIG_DIR", &["auth", "status"]),
        "github" => (
            &gh,
            "GH_CONFIG_DIR",
            &["auth", "status", "--hostname", "github.com"],
        ),
        _ => return ("unavailable", None),
    };
    let Ok(mut cmd) = process::provider(binary, Path::new("/"), config, profile) else {
        return ("unavailable", None);
    };
    // These CLIs may print account IDs, access scopes or partial tokens.
    // For Claude, read a bounded copy of stdout and keep only the expiry time;
    // everything else is dropped. Otherwise the exit code is the entire contract.
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    if kind != "claude" {
        cmd.stdout(Stdio::null());
        let status = match timeout(Duration::from_secs(8), cmd.status()).await {
            Ok(Ok(s)) if s.success() => "connected",
            Ok(Ok(_)) => "disconnected",
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => "missing",
            _ => "unavailable",
        };
        return (status, None);
    }
    let run = async {
        let mut child = cmd.stdout(Stdio::piped()).spawn()?;
        // A grandchild may inherit stdout. Kill the whole group when the child
        // exits, and on timeout or drop, so the read always reaches EOF.
        let group = process::ProcessGroup(
            child
                .id()
                .ok_or_else(|| std::io::Error::other("missing PID"))? as i32,
        );
        let pipe = child.stdout.take();
        let read = async move {
            let mut out = Vec::new();
            if let Some(pipe) = pipe {
                pipe.take(64 * 1024).read_to_end(&mut out).await?;
            }
            Ok::<_, std::io::Error>(out)
        };
        let wait = async move {
            let status = child.wait().await?;
            drop(group);
            Ok::<_, std::io::Error>(status)
        };
        let (out, status) = tokio::try_join!(read, wait)?;
        Ok::<_, std::io::Error>((status, out))
    };
    match timeout(Duration::from_secs(8), run).await {
        Ok(Ok((s, out))) if s.success() => ("connected", claude_expiry(&out)),
        Ok(Ok(_)) => ("disconnected", None),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => ("missing", None),
        _ => ("unavailable", None),
    }
}

/// `loginExpiresAt` from `claude auth status` as unix seconds. Anything
/// missing, malformed or implausible stays unknown.
fn claude_expiry(stdout: &[u8]) -> Option<i64> {
    let value = serde_json::from_slice::<Value>(stdout).ok()?;
    let at = &value["loginExpiresAt"];
    let secs = match at {
        Value::String(text) => rfc3339(text)?,
        Value::Number(n) => {
            let n = n.as_i64()?;
            if n >= 100_000_000_000 { n / 1000 } else { n }
        }
        _ => return None,
    };
    // 2020-01-01 .. 2200-01-01
    (1_577_836_800..7_258_118_400)
        .contains(&secs)
        .then_some(secs)
}

pub(crate) fn rfc3339(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0')))
    };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') {
        return None;
    }
    if b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, m, d) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (h, mi, s) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = match m {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=12).contains(&m) || !(1..=month_days).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut i = 19;
    if b[i] == b'.' {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return None;
        }
    }
    let offset = match b.get(i..)? {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), ..] if b.len() == i + 6 && b[i + 3] == b':' => {
            let (oh, om) = (digits(i + 1, 2)?, digits(i + 4, 2)?);
            if oh > 23 || om > 59 {
                return None;
            }
            let secs = oh * 3600 + om * 60;
            if *sign == b'-' { -secs } else { secs }
        }
        _ => return None,
    };
    // Days since 1970-01-01 (proleptic Gregorian).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + s.min(59) - offset)
}

#[derive(Default, Debug, Serialize)]
struct Device {
    state: String,
    host: Option<String>,
    login: Option<String>,
    /// Owned by tags, not a user: only the server's terminal can name the owner.
    tagged: bool,
    /// Carries tag:sf-server, so it may give operator devices access.
    server: bool,
    /// Tailnet users with a device of their own, for a tagged server's owner to pick from.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    logins: Vec<String>,
}

/// The distinct logins of users who own at least one untagged device. Tagged
/// devices belong to a pseudo user without a login, so they never count.
fn logins(info: &Value) -> Vec<String> {
    let peers = info["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values());
    let mut found: Vec<String> = std::iter::once(&info["Self"])
        .chain(peers)
        .filter(|device| !device["Tags"].as_array().is_some_and(|t| !t.is_empty()))
        .filter_map(|device| device["UserID"].as_u64())
        .filter_map(|id| info["User"][id.to_string()]["LoginName"].as_str())
        .filter(|login| valid_login(login))
        .map(String::from)
        .collect();
    found.sort();
    found.dedup();
    found
}

fn identity(info: &Value) -> Device {
    let state = match info["BackendState"].as_str() {
        Some("Running") => "connected",
        Some("NeedsLogin") => "disconnected",
        Some("NeedsMachineAuth") => "pending",
        Some("Stopped") => "stopped",
        _ => "unavailable",
    }
    .to_owned();
    let mut device = Device {
        state,
        ..Default::default()
    };
    if device.state != "connected" {
        return device;
    }
    device.host = info["Self"]["DNSName"]
        .as_str()
        .map(|s| s.trim_end_matches('.'))
        .filter(|host| valid_host(host))
        .map(String::from);
    let tags = info["Self"]["Tags"].as_array();
    device.tagged = tags.is_some_and(|tags| !tags.is_empty());
    device.server = tags.is_some_and(|tags| tags.iter().any(|t| t == SERVER_TAG));
    if !device.tagged
        && let Some(id) = info["Self"]["UserID"].as_u64()
    {
        device.login = info["User"][id.to_string()]["LoginName"]
            .as_str()
            .filter(|s| valid_login(s))
            .map(String::from);
    }
    if device.tagged {
        device.logins = logins(info);
    }
    device
}

pub(crate) async fn tailscale(args: &[&str]) -> Result<Value> {
    let mut cmd = client::tailscale();
    let data = timeout(
        Duration::from_secs(5),
        process::output(cmd.args(args), 4 * 1024 * 1024),
    )
    .await??;
    serde_json::from_str(&data).context("Failed to read Tailscale status")
}

async fn device() -> Device {
    device_status().await.0
}

/// This device and, when Tailscale answered, its full status.
async fn device_status() -> (Device, Option<Value>) {
    match tailscale(&["status", "--json"]).await {
        Ok(info) => (identity(&info), Some(info)),
        Err(_) => (
            Device {
                state: if program("SF_TAILSCALE", "/usr/bin/tailscale").is_file() {
                    "unavailable"
                } else {
                    "missing"
                }
                .into(),
                ..Default::default()
            },
            None,
        ),
    }
}

/// Devices the tailnet reports with tag:sf-operator, this one included.
fn operator_devices(info: &Value) -> Vec<Value> {
    let me = std::iter::once((&info["Self"], true));
    let peers = info["Peer"].as_object().into_iter().flat_map(|peers| {
        peers
            .values()
            .map(|peer| (peer, peer["Online"].as_bool().unwrap_or(false)))
    });
    let mut devices: Vec<Value> = me
        .chain(peers)
        .filter(|(node, _)| {
            node["Tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|t| t == crate::auth::OPERATOR_TAG))
        })
        .filter_map(|(node, online)| {
            let name = node["DNSName"]
                .as_str()
                .and_then(|dns| dns.split('.').next())
                .filter(|name| !name.is_empty())
                .or_else(|| node["HostName"].as_str())?;
            Some(json!({"name":name,"online":online}))
        })
        .collect();
    devices.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    devices
}

fn shell_arg(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Where the search for a free HTTPS port starts when 443 is in use: this
/// app's own number, beside its local ports. Only use counts, never a number.
const FIRST_PORT: u16 = 39443;

static PROXY_PORT: OnceLock<u16> = OnceLock::new();

/// The loopback port Serve proxies to, set once at startup.
pub fn set_proxy_port(port: u16) {
    let _ = PROXY_PORT.set(port);
}

/// The Serve proxy port, once the server listens on it. Outbound guards
/// refuse it like the main port.
pub fn proxy_port() -> Option<u16> {
    PROXY_PORT.get().copied()
}

/// What this server's own Serve routes point at: its proxy port, and the
/// private Unix socket earlier versions routed to.
pub(crate) struct Ours {
    pub target: String,
    pub legacy: String,
}

impl Ours {
    fn of(app: &App) -> Option<Self> {
        Some(Self {
            target: format!("http://127.0.0.1:{}", proxy_port()?),
            legacy: format!("unix:{}", app.cfg.state.join("serve.sock").display()),
        })
    }

    fn owns(&self, status: &Value, host: &str, port: u16) -> bool {
        matches!(binding(status, host, self, port), "connected" | "legacy")
    }
}

fn binding(status: &Value, host: &str, ours: &Ours, port: u16) -> &'static str {
    let listener = format!("{host}:{port}");
    if status["AllowFunnel"][&listener] == true {
        return "public";
    }
    let route = &status["Web"][&listener]["Handlers"]["/"];
    if route["Proxy"] == ours.target.as_str() {
        return "connected";
    }
    // An earlier version's route: rerouting replaces it, --off removes it.
    if route["Proxy"] == ours.legacy.as_str() {
        return "legacy";
    }
    let tcp = port.to_string();
    let foreground = status["Foreground"]
        .as_object()
        .is_some_and(|sessions| sessions.values().any(|c| !c["TCP"][&tcp].is_null()));
    if !route.is_null() || !status["TCP"][&tcp].is_null() || foreground {
        return "in_use";
    }
    "missing"
}

/// TCP ports something on this machine listens on beyond loopback. Serve
/// would take their tailnet traffic without an error, so they count as used.
fn exposed() -> Vec<u16> {
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|file| fs::read_to_string(file).ok())
        .flat_map(|table| listeners(&table))
        .collect()
}

fn listeners(table: &str) -> Vec<u16> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let (local, state) = (fields.next()?, fields.nth(1)?);
            let (ip, port) = local.split_once(':')?;
            let loopback = match ip.len() {
                8 => ip.ends_with("7F"),
                32 => {
                    ip == "00000000000000000000000001000000"
                        || (ip.starts_with("0000000000000000FFFF0000") && ip.ends_with("7F"))
                }
                _ => false,
            };
            (state == "0A" && !loopback)
                .then(|| u16::from_str_radix(port, 16).ok())
                .flatten()
        })
        .collect()
}

/// Ports Serve already uses for anything other than this server's own
/// routes, plus `exposed` ports.
fn used(status: &Value, host: &str, ours: &Ours, exposed: &[u16]) -> Vec<u16> {
    let mut ports: Vec<u16> = std::iter::once(&status["TCP"])
        .chain(
            status["Foreground"]
                .as_object()
                .into_iter()
                .flat_map(|f| f.values().map(|c| &c["TCP"])),
        )
        .filter_map(Value::as_object)
        .flat_map(|tcp| tcp.keys().filter_map(|p| p.parse().ok()))
        .chain(exposed.iter().copied())
        .filter(|p| !ours.owns(status, host, *p))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Ports this server's own routes hold, current or from an earlier version.
fn owned(status: &Value, host: &str, ours: &Ours) -> Vec<u16> {
    let mut ports: Vec<u16> = status["Web"]
        .as_object()
        .into_iter()
        .flat_map(|web| web.keys())
        .filter_map(|listener| listener.strip_prefix(host)?.strip_prefix(':')?.parse().ok())
        .filter(|p| ours.owns(status, host, *p))
        .collect();
    ports.sort_unstable();
    ports
}

/// This server's existing route first, then 443, then the first free port
/// counting up from FIRST_PORT, so the same machine always gets the same answer.
fn choose(status: &Value, host: &str, ours: &Ours, exposed: &[u16]) -> Option<u16> {
    let own = owned(status, host, ours)
        .into_iter()
        .min_by_key(|p| *p != 443);
    let taken = used(status, host, ours, exposed);
    own.or_else(|| {
        std::iter::once(443)
            .chain(FIRST_PORT..=u16::MAX)
            .find(|p| !taken.contains(p))
    })
}

fn command(target: &str, port: u16) -> String {
    let https = if port == 443 {
        String::new()
    } else {
        format!("--https={port} ")
    };
    format!("tailscale serve --bg {https}{}", shell_arg(target))
}

async fn server(app: &App) -> Value {
    let (local, info) = device_status().await;
    let operators = info.as_ref().map_or_else(Vec::new, operator_devices);
    let access = app.access();
    let ours = Ours::of(app);
    let host = access.host.as_ref().or(local.host.as_ref());
    // Paired: its own port. Unpaired: the port pairing would use now.
    let (mut port, mut bound, mut taken) = (Some(access.port.unwrap_or(443)), "unknown", vec![]);
    let mut legacy = vec![];
    if let Some(host) = host
        && let Some(ours) = &ours
        && local.state == "connected"
        && let Ok(info) = tailscale(&["serve", "status", "--json"]).await
    {
        let open = exposed();
        if access.host.is_none() {
            port = choose(&info, host, ours, &open);
        }
        bound = port.map_or("in_use", |p| binding(&info, host, ours, p));
        taken = used(&info, host, ours, &open);
        // Routes of this server other than the current one, for --off to remove.
        legacy = owned(&info, host, ours)
            .into_iter()
            .filter(|p| Some(*p) != port || bound == "legacy")
            .collect();
    }
    let target = ours.as_ref().map(|o| o.target.clone());
    json!({"device":local,"access":access,"managed":app.cfg.tailnet_host.is_some(),"operators":operators,
        "binding":bound,"route":target,"port":port,"used":taken,"legacy":legacy,
        "address":host.zip(port).map(|(h, p)| address(h, p)),
        "command":target.map(|t| command(&t, port.unwrap_or(443)))})
}

static CHECKS: Semaphore = Semaphore::const_new(2);

async fn devices(Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let _permit = CHECKS
        .try_acquire()
        .map_err(|_| conflict("Connection checks are busy. Try again shortly."))?;
    let info = tailscale(&["status", "--json"])
        .await
        .map_err(|_| bad(crate::runner::boxes::STATUS_FAILED))?;
    if info["BackendState"] != "Running" {
        return Err(bad(crate::runner::boxes::NOT_CONNECTED));
    }
    Ok(Json(
        json!({"devices":crate::runner::dev::tagged_devices(&info)}),
    ))
}

/// The sign-in facts `GET /api/connections` reports for one caller. GitHub is
/// the server owner's CLI and only known on a local connection.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Accounts {
    pub codex: &'static str,
    pub claude: &'static str,
    pub claude_expires: Option<i64>,
    pub github: Option<&'static str>,
}

impl Accounts {
    // A failed check (update running, timeout) is retried sooner.
    fn fresh_for(&self) -> Duration {
        if [self.codex, self.claude, self.github.unwrap_or("")].contains(&"unavailable") {
            Duration::from_secs(30)
        } else {
            ACCOUNTS_TTL
        }
    }
}

/// How long a polled read may reuse the last sign-in check. Opening
/// Connections always checks again and refreshes this copy.
const ACCOUNTS_TTL: Duration = Duration::from_secs(300);

type Slot = Arc<tokio::sync::Mutex<Option<(Accounts, Instant)>>>;
static ACCOUNTS: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Mutex::default);

fn slot(login: &str) -> Slot {
    ACCOUNTS
        .lock()
        .expect("account cache")
        .entry(login.to_owned())
        .or_default()
        .clone()
}

async fn check_accounts(app: &App, home: Option<&Path>, local: bool) -> Accounts {
    let (codex, (claude, claude_expires), github) = tokio::join!(
        provider_status(app, "codex", home),
        provider_probe(app, "claude", home),
        async {
            if local {
                Some(provider_status(app, "github", None).await)
            } else {
                None
            }
        },
    );
    Accounts {
        codex,
        claude,
        claude_expires,
        github,
    }
}

/// Sign-in facts for polled readers such as notifications: the last check if
/// it is recent, otherwise one check shared by concurrent callers. Expiry
/// times are returned as checked so callers count down from the current time.
pub(crate) async fn accounts(app: &App, login: &str, local: bool) -> Option<Accounts> {
    let slot = slot(login);
    let mut cached = slot.lock().await;
    if let Some((accounts, at)) = *cached
        && at.elapsed() < accounts.fresh_for()
        && (!local || accounts.github.is_some())
    {
        return Some(accounts);
    }
    let home = profile(app, login).await.ok()?;
    let accounts = check_accounts(app, home.as_deref(), local).await;
    *cached = Some((accounts, Instant::now()));
    Some(accounts)
}

async fn status(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
) -> Api {
    let _permit = CHECKS
        .try_acquire()
        .map_err(|_| conflict("Connection checks are busy. Try again shortly."))?;
    let home = profile(&app, &login).await.map_err(|_| denied())?;
    let (accounts, serve) = tokio::join!(check_accounts(&app, home.as_deref(), local), async {
        if local {
            Some(server(&app).await)
        } else {
            None
        }
    },);
    *slot(&login).lock().await = Some((accounts, Instant::now()));
    let Accounts {
        codex,
        claude,
        claude_expires,
        github,
    } = accounts;
    for (provider, state) in [("codex", codex), ("claude", claude)] {
        crate::models::defaults::connected(&app, &login, provider, state == "connected");
    }
    let opencode = opencode(&app, &login).await;
    Ok(Json(
        json!({"local":local,"codex":codex,"claude":claude,"claude_expires":claude_expires,"opencode":opencode,"key_pages":crate::vault::key_pages::ai(),"github":github,"serve":serve}),
    ))
}

#[derive(Deserialize)]
struct Pair {
    enable: bool,
    host: String,
    #[serde(default)]
    login: String,
    /// The Serve HTTPS port; absent means 443.
    #[serde(default)]
    port: Option<u16>,
    /// Give devices tagged tag:sf-operator owner access. `login` may then be empty.
    #[serde(default)]
    operators: bool,
}
async fn pair(
    State(app): State<App>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(req): Json<Pair>,
) -> Api {
    if !local || app.cfg.tailnet_host.is_some() {
        return Err(denied());
    }
    let access = app.access();
    if req.enable {
        let named = !req.login.is_empty();
        let port = req.port.unwrap_or(443);
        if port == 0 {
            return Err(bad("Use an HTTPS port from 1 to 65535."));
        }
        if let Some(ours) = Ours::of(&app)
            && let Ok(info) = tailscale(&["serve", "status", "--json"]).await
            && used(&info, &req.host, &ours, &exposed()).contains(&port)
        {
            return Err(conflict("That HTTPS port already serves something else."));
        }
        // The same address may move to another port or change who has access.
        let paired = access.host.clone();
        if let Some(paired) = &paired
            && *paired != req.host
        {
            return Err(conflict("Disable the current pairing first."));
        }
        let current = device().await;
        let owner_now = if named { req.login.as_str() } else { LOCAL };
        // Only a grant that is new needs this device's say: a move or a removal never does.
        let (new_owner, new_operators) = match &paired {
            Some(_) => (
                named && access.owner != owner_now,
                req.operators && !access.operators,
            ),
            None => (named, req.operators),
        };
        if !named && !req.operators {
            return Err(if paired.is_some() {
                conflict("Keep at least one way in, or turn remote access off.")
            } else {
                conflict("Check the signed-in Tailscale device and reload Connections.")
            });
        }
        // A tagged device has no user login, so the local owner names one.
        let owner = !new_owner
            || match current.login.as_deref() {
                Some(login) => login == req.login,
                None => current.tagged && valid_login(&req.login),
            };
        if current.host.as_deref() != Some(&req.host) || !owner {
            return Err(conflict(
                "Check the signed-in Tailscale device and reload Connections.",
            ));
        }
        // Only a tag:sf-server machine may give operator-tagged devices access.
        if new_operators && !current.server {
            return Err(conflict(
                "Add tag:sf-server to this device in Tailscale, then try again.",
            ));
        }
        let collision = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM members WHERE lower(login)=lower($1))
           OR EXISTS(SELECT FROM project_invitations WHERE lower(login)=lower($1))",
        )
        .bind(&req.login)
        .fetch_one(&app.db)
        .await?;
        if new_owner && collision {
            return Err(conflict(
                "This Tailscale login already has a separate invitation or membership.",
            ));
        }
        let access = Access {
            owner: owner_now.to_owned(),
            host: Some(req.host),
            port: (port != 443).then_some(port),
            operators: req.operators,
        };
        save(&app, access, paired.as_deref(), true).await
    } else {
        if access.host.as_deref() != Some(&req.host) {
            return Err(conflict("The current pairing changed."));
        }
        let access = Access {
            owner: app.cfg.owner.clone(),
            host: None,
            port: None,
            operators: false,
        };
        save(&app, access, Some(&req.host), false).await
    }
}

async fn save(app: &App, access: Access, previous: Option<&str>, enabled: bool) -> Api {
    access
        .set(app, previous)
        .map_err(|_| conflict("Could not save remote access. Refresh and try again."))?;
    app.access_changed();
    crate::maintenance::events::pairing_changed(app).await?;
    Ok(Json(json!({"enabled":enabled})))
}

#[derive(Deserialize)]
struct SignIn {
    service: String,
}

async fn open(
    State(app): State<App>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(req): Json<SignIn>,
) -> Api {
    if !local {
        return Err(denied());
    }
    let ts = program("SF_TAILSCALE", "/usr/bin/tailscale");
    let gh = program("SF_GH", "/usr/bin/gh");
    let (executable, args): (&Path, &[&str]) = match req.service.as_str() {
        "tailscale" => {
            if !matches!(device().await.state.as_str(), "disconnected" | "stopped") {
                return Err(conflict("Refresh Tailscale status before signing in."));
            }
            (&ts, &["up"])
        }
        "codex" => (&app.cfg.codex, &["login"]),
        "claude" => (&app.cfg.claude, &["auth", "login"]),
        "github" => (
            &gh,
            &[
                "auth",
                "login",
                "--hostname",
                "github.com",
                "--web",
                "--skip-ssh-key",
            ],
        ),
        _ => return Err(bad("Use the provider's own authentication tools.")),
    };
    let permit = if matches!(req.service.as_str(), "codex" | "claude") {
        let kind = req.service.as_str();
        let guard = app
            .harness
            .clone()
            .try_read_owned()
            .map_err(|_| conflict("A CLI update is running. Try again when it finishes."))?;
        if !crate::harness_updates::ready(&app, kind).await {
            return Err(conflict(if kind == "codex" {
                "Check the Codex installation before signing in."
            } else {
                "Check the Claude Code installation before signing in."
            }));
        }
        Some(guard)
    } else {
        None
    };
    terminal(executable, args, permit)
        .map_err(|_| bad("Could not launch a local terminal. Run the command on this server."))?;
    Ok(Json(json!({"opened":true})))
}

#[cfg(test)]
mod tests {
    use super::{Ours, binding, choose, claude_expiry, listeners, logins, owned, used};
    use serde_json::json;

    const SOCK: &str = "http://127.0.0.1:39172";
    const OLD: &str = "unix:/state/serve.sock";
    const HOST: &str = "box.example.ts.net";

    fn ours() -> Ours {
        Ours {
            target: SOCK.into(),
            legacy: OLD.into(),
        }
    }

    fn web(routes: &[(u16, &str)]) -> serde_json::Value {
        let tcp: serde_json::Map<_, _> = routes
            .iter()
            .map(|(p, _)| (p.to_string(), json!({"HTTPS":true})))
            .collect();
        let web: serde_json::Map<_, _> = routes
            .iter()
            .map(|(p, to)| {
                (
                    format!("{HOST}:{p}"),
                    json!({"Handlers":{"/":{"Proxy":to}}}),
                )
            })
            .collect();
        json!({"TCP":tcp,"Web":web})
    }

    #[test]
    fn serve_port_is_443_when_free_then_the_next_free_one_upward() {
        let other = "http://127.0.0.1:3000";
        assert_eq!(choose(&json!({}), HOST, &ours(), &[]), Some(443));
        assert_eq!(
            choose(&web(&[(8804, other)]), HOST, &ours(), &[]),
            Some(443)
        );
        // 443 in use: the first free port from 39443. A port is skipped only
        // because something uses it.
        assert_eq!(
            choose(&web(&[(443, other)]), HOST, &ours(), &[]),
            Some(39443)
        );
        assert_eq!(choose(&json!({}), HOST, &ours(), &[443]), Some(39443));
        let taken = web(&[(443, other), (39443, other), (8804, other)]);
        assert_eq!(choose(&taken, HOST, &ours(), &[]), Some(39444));
        assert_eq!(choose(&taken, HOST, &ours(), &[39444, 39445]), Some(39446));
        assert_eq!(used(&taken, HOST, &ours(), &[22]), [22, 443, 8804, 39443]);
        // Its own route is found again on any port and is never "used".
        let own = web(&[(443, other), (9000, SOCK)]);
        assert_eq!(choose(&own, HOST, &ours(), &[]), Some(9000));
        assert_eq!(used(&own, HOST, &ours(), &[]), [443]);
        // A foreground `tailscale serve` session holds its port too.
        let foreground = json!({"TCP":{"443":{"HTTPS":true}},"Foreground":{"s":{"TCP":{"39443":{"HTTPS":true}}}}});
        assert_eq!(choose(&foreground, HOST, &ours(), &[]), Some(39444));
        // An earlier version's socket route is still this server's own: it is
        // found again, never "used", and reported apart from the current target.
        let old = web(&[(443, other), (39500, OLD)]);
        assert_eq!(choose(&old, HOST, &ours(), &[]), Some(39500));
        assert_eq!(binding(&old, HOST, &ours(), 39500), "legacy");
        assert_eq!(used(&old, HOST, &ours(), &[]), [443]);
        let both = web(&[(39443, SOCK), (39500, OLD)]);
        assert_eq!(owned(&both, HOST, &ours()), [39443, 39500]);
        assert_eq!(binding(&both, HOST, &ours(), 39443), "connected");
    }

    #[test]
    fn only_listeners_beyond_loopback_count() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue
   0: 0100007F:9922 00000000:0000 0A 00000000:00000000 00:00000000 00000000
   1: 00000000:20FB 00000000:0000 0A 00000000:00000000 00:00000000 00000000
   2: 4D8B5364:01BB 00000000:0000 0A 00000000:00000000 00:00000000 00000000
   3: 00000000:0050 0100007F:9922 01 00000000:00000000 00:00000000 00000000";
        assert_eq!(listeners(tcp), [8443, 443]);
        let tcp6 =
            "  sl  local_address                         remote_address                        st
   0: 00000000000000000000000001000000:1F90 00000000000000000000000000000000:0000 0A
   1: 0000000000000000FFFF00000100007F:1F91 00000000000000000000000000000000:0000 0A
   2: 00000000000000000000000000000000:22B8 00000000000000000000000000000000:0000 0A";
        assert_eq!(listeners(tcp6), [8888]);
    }

    fn at(text: &str) -> Option<i64> {
        claude_expiry(format!(r#"{{"loggedIn":true,"loginExpiresAt":{text}}}"#).as_bytes())
    }

    #[test]
    fn reads_only_a_plausible_expiry() {
        assert_eq!(at(r#""2026-12-30T05:48:47.427Z""#), Some(1_798_609_727));
        assert_eq!(at(r#""2026-12-30T07:48:47+02:00""#), Some(1_798_609_727));
        assert_eq!(at(r#""2028-02-29T00:00:00Z""#), Some(1_835_395_200));
        assert_eq!(at(r#""2026-04-30T00:00:00Z""#), Some(1_777_507_200));
        assert_eq!(at("1798609727"), Some(1_798_609_727));
        assert_eq!(at("1798609727427"), Some(1_798_609_727));
        assert_eq!(claude_expiry(br#"{"loggedIn":true}"#), None);
        assert_eq!(claude_expiry(b"not json"), None);
        assert_eq!(claude_expiry(b""), None);
        for bad in [
            r#""soon""#,
            r#""2026-13-30T05:48:47Z""#,
            r#""2026-02-31T05:48:47Z""#,
            r#""2027-02-29T05:48:47Z""#,
            r#""2100-02-29T05:48:47Z""#,
            r#""2026-04-31T05:48:47Z""#,
            r#""2026-12-30 05:48:47Z""#,
            r#""2026-12-30T05:48:47""#,
            r#""2026-12-30T05:48:47+0200""#,
            r#""9999-01-01T00:00:00Z""#,
            r#""1999-01-01T00:00:00Z""#,
            "-5",
            "0",
            "1e300",
            "null",
            "true",
            r#"{"a":1}"#,
            "99999999999999999999",
        ] {
            assert_eq!(at(bad), None, "{bad}");
        }
    }

    #[test]
    fn lists_only_users_with_an_untagged_device() {
        let info = serde_json::json!({
            "Self": {"UserID": 1, "Tags": ["tag:server"]},
            "Peer": {
                "a": {"UserID": 2},
                "b": {"UserID": 2, "Tags": []},
                "c": {"UserID": 3},
                "d": {"UserID": 4, "Tags": ["tag:server"]},
                "e": {"UserID": 5},
                "f": {"UserID": 9}
            },
            "User": {
                "1": {"LoginName": "tagged-devices"},
                "2": {"LoginName": "tester@example.com"},
                "3": {"LoginName": "second@example.com"},
                "4": {"LoginName": "tagged-only@example.com"},
                "5": {"LoginName": "not a login@example.com"}
            }
        });
        assert_eq!(logins(&info), ["second@example.com", "tester@example.com"]);
        assert!(logins(&serde_json::json!({"Self": {"UserID": 1}})).is_empty());
    }
}
