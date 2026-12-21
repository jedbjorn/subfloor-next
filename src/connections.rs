//! The local operator pairs an existing Tailscale identity with the private
//! Serve socket. No incoming forwarded headers can configure that pairing.
use crate::{
    Api, App, Config,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, denied,
    login::{program, terminal},
    runner::process,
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
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};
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
}

impl Access {
    pub fn load(cfg: &Config) -> Result<Self> {
        let file = cfg.state.join("serve.json");
        if cfg.tailnet_host.is_none() && file.try_exists()? {
            let saved: Self = serde_json::from_slice(&fs::read(file)?)?;
            ensure!(
                saved.host.as_deref().is_none_or(valid_host) && valid_login(&saved.owner),
                "Check the Tailscale settings in serve.json"
            );
            return Ok(saved);
        }
        Ok(Self {
            host: cfg.tailnet_host.clone(),
            owner: cfg.owner.clone(),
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

// Only report the current operator's configured model IDs. Reading settings
// never starts OpenCode, contacts the provider or implies successful auth.
pub(crate) async fn opencode(app: &App, login: &str) -> Value {
    if app.cfg.opencode.is_none() {
        return Value::Null;
    }
    if let Ok(profile) = profile_path(&app.db, &app.cfg, login).await
        && let Ok(models) = crate::runner::opencode::models(&app.cfg, profile.as_deref())
    {
        return json!({"status":"configured","models":models});
    }
    json!({"status":"unavailable","models":[]})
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
    let _permit = if matches!(kind, "codex" | "claude") {
        let Ok(permit) = app.harness.try_read() else {
            return "unavailable";
        };
        if !crate::harness_updates::ready(app, kind).await {
            return "unavailable";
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
        _ => return "unavailable",
    };
    let Ok(mut cmd) = process::provider(binary, Path::new("/"), config, profile) else {
        return "unavailable";
    };
    // These CLIs may print account IDs, access scopes or partial tokens.
    // The exit code is the entire contract. Don't collect either output pipe.
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match timeout(Duration::from_secs(8), cmd.status()).await {
        Ok(Ok(s)) if s.success() => "connected",
        Ok(Ok(_)) => "disconnected",
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => "missing",
        _ => "unavailable",
    }
}

#[derive(Default, Debug, Serialize)]
struct Device {
    state: String,
    host: Option<String>,
    login: Option<String>,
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
    if info["Self"]["Tags"].as_array().is_none_or(Vec::is_empty)
        && let Some(id) = info["Self"]["UserID"].as_u64()
    {
        device.login = info["User"][id.to_string()]["LoginName"]
            .as_str()
            .filter(|s| valid_login(s))
            .map(String::from);
    }
    device
}

async fn tailscale(args: &[&str]) -> Result<Value> {
    let binary = program("SF_TAILSCALE", "/usr/bin/tailscale");
    let mut cmd = process::command(&binary, Path::new("/"));
    let data = timeout(
        Duration::from_secs(5),
        process::output(cmd.args(args), 4 * 1024 * 1024),
    )
    .await??;
    serde_json::from_str(&data).context("Failed to read Tailscale status")
}

async fn device() -> Device {
    match tailscale(&["status", "--json"]).await {
        Ok(info) => identity(&info),
        Err(_) => Device {
            state: if program("SF_TAILSCALE", "/usr/bin/tailscale").is_file() {
                "unavailable"
            } else {
                "missing"
            }
            .into(),
            ..Default::default()
        },
    }
}

fn shell_arg(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn binding(status: &Value, host: &str, path: &str) -> &'static str {
    let listener = format!("{host}:443");
    if status["AllowFunnel"][&listener] == true {
        return "public";
    }
    let route = &status["Web"][&listener]["Handlers"]["/"];
    if route["Proxy"] == path {
        return "connected";
    }
    if !route.is_null() || !status["TCP"]["443"].is_null() {
        return "in_use";
    }
    "missing"
}

async fn server(app: &App) -> Value {
    let local = device().await;
    let access = app.access();
    let path = format!("unix:{}", app.cfg.state.join("serve.sock").display());
    let bound = match access.host.as_ref().or(local.host.as_ref()) {
        Some(host) if local.state == "connected" => {
            match tailscale(&["serve", "status", "--json"]).await {
                Ok(info) => binding(&info, host, &path),
                Err(_) => "unknown",
            }
        }
        _ => "unknown",
    };
    json!({"device":local,"access":access,"managed":app.cfg.tailnet_host.is_some(),
        "binding":bound,"command":format!("tailscale serve --bg {}",shell_arg(&path))})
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
        .map_err(|_| bad("Check Tailscale on the server."))?;
    if info["BackendState"] != "Running" {
        return Err(bad("Connect the server to Tailscale first."));
    }
    Ok(Json(
        json!({"devices":crate::runner::dev::tagged_devices(&info)}),
    ))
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
    let (codex, claude, github, serve) = tokio::join!(
        provider_status(&app, "codex", home.as_deref()),
        provider_status(&app, "claude", home.as_deref()),
        async {
            if local {
                Some(provider_status(&app, "github", None).await)
            } else {
                None
            }
        },
        async {
            if local {
                Some(server(&app).await)
            } else {
                None
            }
        },
    );
    let opencode = opencode(&app, &login).await;
    Ok(Json(
        json!({"local":local,"codex":codex,"claude":claude,"opencode":opencode,"github":github,"serve":serve}),
    ))
}

#[derive(Deserialize)]
struct Pair {
    enable: bool,
    host: String,
    #[serde(default)]
    login: String,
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
        if access.host.is_some() {
            return Err(conflict("Disable the current pairing first."));
        }
        let current = device().await;
        if current.host.as_deref() != Some(&req.host)
            || current.login.as_deref() != Some(&req.login)
        {
            return Err(conflict(
                "Check the signed-in Tailscale device and reload Connections.",
            ));
        }
        let collision = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM members WHERE lower(login)=lower($1))
           OR EXISTS(SELECT FROM project_invitations WHERE lower(login)=lower($1))",
        )
        .bind(&req.login)
        .fetch_one(&app.db)
        .await?;
        if collision {
            return Err(conflict(
                "This Tailscale login already has a separate invitation or membership.",
            ));
        }
        Access {
            owner: req.login,
            host: Some(req.host),
        }
        .set(&app, None)
    } else {
        if access.host.as_deref() != Some(&req.host) {
            return Err(conflict("The current pairing changed."));
        }
        Access {
            owner: app.cfg.owner.clone(),
            host: None,
        }
        .set(&app, Some(&req.host))
    }
    .map_err(|_| {
        conflict("Unable to save remote access. Refresh and check private state permissions.")
    })?;
    app.access_changed();
    crate::maintenance::events::pairing_changed(&app).await?;
    Ok(Json(json!({"enabled":req.enable})))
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
    let permit = if req.service == "codex" {
        let guard = app
            .harness
            .clone()
            .try_read_owned()
            .map_err(|_| conflict("A CLI update is running. Try again when it finishes."))?;
        if !crate::harness_updates::ready(&app, "codex").await {
            return Err(conflict("Check the Codex installation before signing in."));
        }
        Some(guard)
    } else {
        None
    };
    terminal(executable, args, permit)
        .map_err(|_| bad("Could not launch a local terminal. Run the command on this server."))?;
    Ok(Json(json!({"opened":true})))
}
