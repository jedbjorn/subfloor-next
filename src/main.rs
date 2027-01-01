mod acceptance;
mod admin;
mod analytics;
mod api;
mod attention;
mod attribution;
mod auth;
mod background;
mod benchmarks;
mod checkin;
mod commands;
mod compaction;
mod components;
mod conductor;
mod connections;
mod database;
mod decisions;
mod delivery;
mod diagnostics;
mod doc_context;
pub mod docs;
mod environments;
mod evidence;
mod exposure;
mod files;
mod flags;
mod full;
mod github;
mod handoff;
mod harness_updates;
mod held;
mod helpers;
mod history;
mod instance;
mod jobs;
mod labels;
mod launch;
mod limits;
mod login;
mod made_up;
mod maintenance;
mod markdown;
mod marks;
mod messages;
mod models;
mod operator_browser;
mod ops;
mod outputs;
mod planner_records;
mod planning;
mod position;
mod programs;
mod progress;
mod project_guidance;
mod questions;
mod receipt;
mod records;
mod relay;
mod releases;
mod report;
mod research;
mod resume;
mod rules;
mod runner;
mod scheduler;
mod server_defaults;
mod server_update;
mod sharing;
mod skills;
mod standstill;
mod starters;
mod steering;
mod team;
mod teammates;
#[cfg(test)]
mod test_db;
mod test_files;
mod vault;
mod worktrees;

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Extension, State, WebSocketUpgrade, ws::Message},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use clap::Parser;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{broadcast, watch},
};
use tower_http::services::{ServeDir, ServeFile};

#[derive(Parser, Debug)]
#[command(version, about = "Subfloor Next • shared project runtime")]
struct Config {
    #[arg(long, env = "SF_PORT", default_value_t = 39170)]
    port: u16,
    #[arg(long, env = "SF_STATE")]
    state: PathBuf,
    #[arg(long, env = "SF_WEB", default_value = concat!("web/dist/",env!("CARGO_PKG_VERSION")))]
    web: PathBuf,
    #[arg(long, env = "SF_CODEX", default_value = "codex")]
    codex: PathBuf,
    #[arg(long, env = "SF_CLAUDE", default_value = "claude")]
    claude: PathBuf,
    /// OpenCode's absolute executable path, or `off`. Unset: found on PATH
    /// or in `~/.opencode/bin`. Settled at startup: the executable in use, if any.
    #[arg(long, env = "SF_OPENCODE")]
    opencode: Option<PathBuf>,
    /// `SF_OPENCODE=off`: OpenCode stays hidden and `opencode` is unset.
    #[arg(skip)]
    opencode_off: bool,
    #[arg(long, env = "SF_MODEL")]
    model: Option<String>,
    #[arg(long, env = "SF_EFFORT")]
    effort: Option<String>,
    /// What a role without a saved preset runs on: `roles`, its row in
    /// src/models/defaults.rs, or `host`, Codex with SF_MODEL and SF_EFFORT.
    #[arg(long, env = "SF_DEFAULT_LEADS", value_parser = ["roles", "host"], default_value = "roles")]
    default_leads: String,
    /// Seconds without a sign of progress after which a chat says so. The
    /// work goes on: no clock ends it.
    #[arg(long, env = "SF_TIMEOUT", default_value_t = 7200)]
    timeout: u64,
    /// Optional Tailscale Serve HTTPS host. Only the Serve proxy port accepts proxy identity.
    #[arg(long, env = "SF_TAILNET_HOST")]
    tailnet_host: Option<String>,
    /// Tailscale login to map to the host operator.
    #[arg(long, env = "SF_OWNER", default_value = "local")]
    owner: String,
    /// Token vault key file. Defaults to vault.key in SF_STATE. Back it up separately.
    #[arg(long, env = "SF_VAULT_KEY_FILE")]
    vault_key_file: Option<PathBuf>,
}

// Workers receive every change. Only the authenticated operator's sockets
// need notifications about their private work. Never put identifiers on the wire.
#[derive(Clone)]
enum Change {
    Shared,
    Access,
    Private(Arc<str>),
    Attention(Option<Arc<str>>),
    Activity(Arc<str>),
}

impl Config {
    fn role_defaults(&self) -> bool {
        self.default_leads == "roles"
    }
}

#[derive(Clone)]
struct App {
    cfg: Arc<Config>,
    db: PgPool,
    events: broadcast::Sender<Change>,
    input: Arc<steering::Signals>,
    permissions: watch::Sender<()>,
    markdown: Arc<markdown::Views>,
    access: Arc<std::sync::RwLock<connections::Access>>,
    harness: Arc<tokio::sync::RwLock<()>>,
}
impl App {
    fn access(&self) -> connections::Access {
        self.access.read().expect("access settings").clone()
    }
    fn changed(&self) {
        let _ = self.events.send(Change::Shared);
    }
    fn private_changed(&self, login: &str) {
        let _ = self.events.send(Change::Private(login.into()));
    }
    fn attention_changed(&self, login: Option<&str>) {
        let _ = self.events.send(Change::Attention(login.map(Arc::from)));
    }
    fn activity(&self, login: &str) {
        let _ = self.events.send(Change::Activity(login.into()));
    }
    fn access_changed(&self) {
        self.permissions.send_replace(());
        let _ = self.events.send(Change::Access);
    }
}

#[cfg_attr(test, derive(Debug))]
struct ApiError(StatusCode, String);
type Api<T = Json<Value>> = std::result::Result<T, ApiError>;
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        if matches!(e, sqlx::Error::RowNotFound) {
            return missing();
        }
        if e.as_database_error()
            .is_some_and(|db| db.is_unique_violation())
        {
            return conflict("This already exists or another turn is in progress.");
        }
        eprintln!("Database operation failed: {e}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Database operation failed".to_owned(),
        )
    }
}
fn bad(msg: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}
fn conflict(msg: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, msg.into())
}
fn denied() -> ApiError {
    ApiError(StatusCode::FORBIDDEN, "Permission denied".into())
}
fn missing() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Not found".into())
}

async fn events(
    State(app): State<App>,
    Extension(auth::Operator(login)): Extension<auth::Operator>,
    Extension(auth::LocalConnection(local)): Extension<auth::LocalConnection>,
    device: Option<Extension<auth::OperatorDevice>>,
    ws: WebSocketUpgrade,
) -> Response {
    let mut updates = app.events.subscribe();
    let mut permissions = app.permissions.subscribe();
    let origin = app.access();
    ws.on_upgrade(move |mut socket| async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        let mut activity = false;
        let mut refresh_attention = false;
        permissions.mark_changed();
        loop {
            if !local && permissions.has_changed().unwrap_or(true) {
                permissions.borrow_and_update();
                if origin != app.access()
                    || (login != auth::LOCAL && !auth::permitted(&app, &login).await.unwrap_or(false))
                {
                    let _ = socket.send(Message::Text("access-changed".into())).await;
                    break;
                }
            }
            let frame = tokio::select! {
                update = updates.recv() => match update {
                    Ok(Change::Private(owner) | Change::Attention(Some(owner)) | Change::Activity(owner))
                        if *owner != login => continue,
                    Ok(Change::Attention(_)) if refresh_attention => Message::Text("refresh-attention".into()),
                    Ok(Change::Activity(_)) if activity => Message::Text("activity".into()),
                    // Even a still-permitted login can lose the current project.
                    Ok(Change::Access) | Err(broadcast::error::RecvError::Lagged(_)) if activity =>
                        Message::Text("revalidate".into()),
                    Err(broadcast::error::RecvError::Closed) => break,
                    _ => Message::Text("refresh".into()),
                },
                _ = tick.tick() => {
                    // An operator device whose tag was removed is disconnected.
                    if let Some(Extension(auth::OperatorDevice(ip))) = device
                        && !auth::operator_device(&app.access(), ip).await
                    {
                        let _ = socket.send(Message::Text("access-changed".into())).await;
                        break;
                    }
                    Message::Ping(Default::default())
                }
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(Message::Text(text))) if text == "activity" => {
                        activity = true;
                        continue;
                    }
                    Some(Ok(Message::Text(text))) if text == "refresh-attention" => {
                        refresh_attention = true;
                        continue;
                    }
                    _ => continue,
                },
            };
            if socket.send(frame).await.is_err() {
                break;
            }
        }
    })
}

fn documentation_routes() -> Router<App> {
    let mut routes = Router::new();
    for &(page, _) in docs::PAGES {
        routes =
            routes.route(
                &format!("/help/{page}.html"),
                get(move || async move {
                    Redirect::temporary(&docs::url(&format!("help/{page}.html")))
                }),
            );
    }
    for (path, target) in [
        ("/help", "help/workspace.html"),
        ("/help/", "help/workspace.html"),
        ("/guide", "guide/index.html"),
        ("/guide/", "guide/index.html"),
        ("/guide/index.html", "guide/index.html"),
    ] {
        routes = routes.route(
            path,
            get(move || async move { Redirect::temporary(&docs::url(target)) }),
        );
    }
    routes
}

fn router(app: App, proxy: bool) -> Router {
    let files =
        ServeDir::new(&app.cfg.web).fallback(ServeFile::new(app.cfg.web.join("index.html")));
    Router::new()
        .merge(documentation_routes())
        .merge(acceptance::routes())
        .merge(commands::routes())
        .merge(admin::routes())
        .merge(analytics::routes())
        .merge(attention::routes())
        .merge(compaction::routes())
        .merge(position::routes())
        .merge(background::routes())
        .merge(releases::routes())
        .merge(components::routes())
        .merge(benchmarks::routes())
        .merge(connections::routes())
        .merge(diagnostics::routes())
        .merge(environments::routes())
        .merge(evidence::routes())
        .merge(exposure::routes())
        .merge(files::routes())
        .merge(decisions::routes())
        .merge(github::routes())
        .merge(harness_updates::routes())
        .merge(maintenance::routes())
        .merge(markdown::routes())
        .merge(messages::routes())
        .merge(models::routes())
        .merge(ops::routes())
        .merge(outputs::routes())
        .merge(limits::routes())
        .merge(planning::routes())
        .merge(questions::routes())
        .merge(research::routes())
        .merge(rules::routes())
        .merge(scheduler::routes())
        .merge(server_defaults::routes())
        .merge(server_update::routes())
        .merge(skills::routes())
        .merge(sharing::routes())
        .merge(team::routes())
        .merge(test_files::routes())
        .merge(vault::routes())
        .route("/api/conversations/{cid}/turns", get(api::older))
        .route("/api/status", get(api::status))
        .route("/api/local/link", post(auth::local::link))
        .route("/api/check-in", get(checkin::list))
        .route("/api/standstills/{id}/answer", post(standstill::answer))
        .route("/api/held", get(held::list))
        .route("/api/runs/{id}/held/{batch}", post(held::submit))
        .route("/api/state", get(api::state))
        .route("/api/events", get(events))
        .route("/api/projects", post(api::add_project))
        .route("/api/projects/{id}", post(api::edit_project))
        .route("/api/project-badges", get(api::project_badges))
        .route("/api/projects/{id}/repository", get(api::repository::show))
        .route(
            "/api/projects/{id}/delivery-defaults",
            post(api::defaults::save),
        )
        .route("/api/defaults/delivery", post(api::defaults::save_global))
        .route("/api/projects/{id}/runs", post(api::submit))
        .route("/api/projects/{id}/timing", get(progress::report))
        .route("/api/runs/{id}/cancel", post(api::cancel))
        .route("/api/runs/{id}/set-aside", post(checkin::set_aside))
        .route(
            "/api/runs/{id}/escalation",
            post(delivery::escalation::answer),
        )
        .route("/api/runs/{id}/card", post(delivery::card::answer))
        .route("/api/runs/{id}/launch-seen", post(launch::seen))
        .route("/api/runs/{id}/route", post(delivery::limits::set_route))
        .route("/api/runs/{id}/limit", post(delivery::limits::answer))
        .route("/api/runs/{id}/history", post(api::board::file))
        .route("/api/runs/{id}/hold", post(delivery::manage::set_hold))
        .route("/api/runs/{id}/skip", post(delivery::manage::set_skip))
        .route("/api/runs/{id}/activity", get(api::activity))
        .route("/api/runs/{id}/steer", post(steering::send))
        .route("/api/runs/{id}/patch", get(api::patch))
        .route("/api/runs/{id}/leftovers/{leftover}", get(api::leftover))
        .route("/api/runs/{id}/bundle", get(runner::bundle::download))
        .route("/api/runs/{id}/report", get(report::open))
        .route("/api/projects/{id}/decisions", post(api::decide))
        .route("/api/preferences", post(api::preferences))
        // An address that is not there is not found, whatever the method.
        .route("/api/{*rest}", axum::routing::any(|| async { missing() }))
        .fallback_service(files)
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024))
        .layer(middleware::from_fn_with_state(
            (app.clone(), proxy),
            auth::identify,
        ))
        .with_state(app)
}

fn local_listener(address: &str, port: u16) -> std::io::Result<std::net::TcpListener> {
    let listener = std::net::TcpListener::bind((address, port))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// The loopback port Tailscale Serve proxies to. Chosen once, counting up
/// from two above the local port, then kept in SF_STATE/proxy-port. A paired
/// server's route points there, so it never moves silently.
async fn proxy_listener(cfg: &Config) -> Result<TcpListener> {
    let file = cfg.state.join("proxy-port");
    // The private socket of earlier versions; its route is replaced on pairing.
    let _ = std::fs::remove_file(cfg.state.join("serve.sock"));
    let stored = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok())
        .filter(|p| *p != 0 && *p != cfg.port);
    if let Some(port) = stored {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
            return Ok(listener);
        }
        ensure!(
            cfg.tailnet_host.is_none() && !cfg.state.join("serve.json").try_exists()?,
            "Another program took the Serve proxy port {port}: stop it, then start Subfloor again."
        );
    }
    for port in cfg.port.saturating_add(2)..=u16::MAX {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
            let mut temp = tempfile::NamedTempFile::new_in(&cfg.state)?;
            std::io::Write::write_all(&mut temp, format!("{port}\n").as_bytes())?;
            temp.persist(&file)?;
            return Ok(listener);
        }
    }
    anyhow::bail!("No free loopback port for Tailscale Serve.")
}

fn main() -> Result<()> {
    // The OpenCode sandbox entrypoint runs before any runtime or settings.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(runner::opencode::forward::ARG) {
        std::process::exit(runner::opencode::forward::main(&args[1..]));
    }
    // scripts/subfloor update checks and downloads releases through this.
    if args.first().map(String::as_str) == Some("release") {
        std::process::exit(server_update::release::main(&args[1..]));
    }
    // Several turns run at once, and a step that consults a helper nests a
    // second harness run inside its own; 8 MiB leaves room for both.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_stack_size(8 << 20)
        .enable_all()
        .build()?
        .block_on(daemon())
}

/// What has had its time. Each says itself what went wrong, and none keeps
/// back the others or the server.
async fn clean_up(app: &App) {
    fn said(what: &str, done: Result<(), impl std::fmt::Display>) {
        if let Err(e) = done {
            eprintln!("Could not clear old {what}: {e}");
        }
    }
    said("outputs", outputs::expire(app).await);
    evidence::expire(app).await;
    said("diagnostics", diagnostics::expire(app).await);
    said("document views", app.markdown.maintain(&app.db).await);
    said("job logs", background::expire(app).await);
    said("releases", releases::expire(app).await);
    said("long texts", full::expire(app).await);
    said("chat files", files::expire(app).await);
}

async fn daemon() -> Result<()> {
    let mut cfg = Config::parse();
    // Before anything can replace the executable on disk.
    server_update::install::detect();
    runner::opencode::settle(&mut cfg);
    runner::configure_quiet(cfg.timeout);
    ensure!(
        cfg.owner.trim() == cfg.owner && !cfg.owner.is_empty(),
        "set a valid operator"
    );
    if cfg.tailnet_host.is_some() {
        ensure!(
            cfg.owner.contains('@'),
            "set SF_OWNER to your Tailscale login before enabling Serve"
        )
    }
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&cfg.state)?;
    cfg.state = cfg.state.canonicalize()?;
    runner::process::configure_disk(&cfg.state);
    use std::os::unix::fs::PermissionsExt;
    ensure!(
        cfg.state.metadata()?.permissions().mode() & 0o077 == 0,
        "SF_STATE must be a private directory (mode 0700)"
    );
    // One server per computer, claimed before any port or the database.
    let _claim = instance::claim(&cfg.state)?;
    std::fs::create_dir_all(cfg.state.join("worktrees"))?;
    let url = std::env::var("SF_DATABASE_URL")
        .context("use scripts/subfloor to start a local database, or set SF_DATABASE_URL")?;
    // Several turns poll and publish at once: up to 24 connections, within
    // what the database allows beside its reserved and maintenance slots.
    let allowed: i64 = {
        use sqlx::Connection;
        let mut probe = sqlx::PgConnection::connect(&url)
            .await
            .context("PostgreSQL connection failed")?;
        let max: String = sqlx::query_scalar("SHOW max_connections")
            .fetch_one(&mut probe)
            .await?;
        let reserved: String = sqlx::query_scalar("SHOW superuser_reserved_connections")
            .fetch_one(&mut probe)
            .await?;
        probe.close().await?;
        max.parse::<i64>().unwrap_or(16) - reserved.parse::<i64>().unwrap_or(3) - 4
    };
    let pool = database::pool()
        .max_connections(allowed.clamp(6, 40) as u32)
        .acquire_timeout(Duration::from_secs(5));
    // The database just answered: a slow second connection means a busy
    // computer, not a failed start. A refusal still ends it.
    let db = loop {
        match pool.clone().connect(&url).await {
            Err(sqlx::Error::PoolTimedOut) => eprintln!("PostgreSQL is slow to answer; waiting."),
            connected => break connected.context("PostgreSQL connection failed")?,
        }
    };
    // Under the claim, the lock keeps a second server off the same data.
    let mut lock = db.acquire().await?.detach();
    ensure!(
        sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock(1820103370)")
            .fetch_one(&mut lock)
            .await?,
        "another Subfloor daemon controls this database"
    );
    auth::local::install(&cfg.state, cfg.port)?;
    runner::dev::approved::prepare(&cfg.state)?;
    auth::peer::configure(&cfg.state);
    // Held until the process ends: while running turns wind down, no agent
    // can take a port the owner's browser and commands still try.
    let _held = [
        Some(local_listener("127.0.0.1", cfg.port)?),
        // Browsers try ::1 for the local name as well.
        match local_listener("::1", cfg.port) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(e).context(format!("Another program uses [::1]:{}", cfg.port));
            }
            found => found.ok(),
        },
    ];
    let listen = |held: &std::net::TcpListener| TcpListener::from_std(held.try_clone()?);
    let localhost = listen(_held[0].as_ref().context("local port")?)?;
    let localhost6 = _held[1].as_ref().map(listen).transpose()?;
    let serve = proxy_listener(&cfg).await?;
    connections::set_proxy_port(serve.local_addr()?.port());
    sqlx::migrate!().run(&db).await?;
    components::seed(&db, &cfg.state).await?;
    // Sandboxes bind this copy, so rebuilding the checkout under a running
    // server leaves OpenCode and research working until the next restart.
    if let Err(e) = runner::opencode::pin(&cfg.state) {
        eprintln!("Sandboxes use the executable on disk: {e:#}");
    }
    if let Err(e) = markdown::recover(&cfg.state) {
        eprintln!("Markdown storage unavailable: {}", e.kind());
    }
    let vault = vault::init(
        db.clone(),
        cfg.vault_key_file
            .clone()
            .unwrap_or_else(|| cfg.state.join("vault.key")),
    )
    .await?;
    vault::scrub::install(&vault).await;
    vault::detect::install(&cfg.state);
    // Key proxy for OpenCode runs: a 0600 unix socket, no host TCP port.
    vault::proxy::start(&cfg.state, cfg.port).await?;
    // Research egress for sandboxed native web tools: also a 0600 socket.
    research::egress::start(&cfg.state).await?;
    sqlx::query("INSERT INTO operators(login) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(auth::LOCAL)
        .execute(&db)
        .await?;
    let app = App {
        db,
        access: Arc::new(std::sync::RwLock::new(connections::Access::load(&cfg)?)),
        cfg: Arc::new(cfg),
        events: broadcast::channel(16).0,
        input: Arc::default(),
        permissions: watch::channel(()).0,
        markdown: Arc::default(),
        harness: Arc::default(),
    };
    github::boundary::private::install(app.access.clone());
    exposure::tidy(&app.db).await?;
    // Exposure scanning: scan points hand text over without waiting.
    vault::detect::start(app.clone());
    jobs::recover(&app).await?;
    research::recover(&app).await?;
    environments::broker::recover(&app).await?;
    diagnostics::expire(&app).await?;
    background::recover(&app).await?;
    releases::recover(&app).await?;
    resume::alive(&app.db, false).await?;
    harness_updates::recover(&app).await?;
    maintenance::events::recover(&app).await?;
    maintenance::notify::recover(&app).await?;
    server_update::recover(&app).await;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let (shutdown, mut stop) = watch::channel(false);
    {
        // Nobody is the local owner here: every request needs the paired
        // Serve identity. Never proxy to the owner port.
        let port = serve.local_addr()?.port();
        let routes = router(app.clone(), true);
        tokio::spawn(async move {
            let routes = routes.into_make_service_with_connect_info::<auth::peer::Serve>();
            if let Err(e) = axum::serve(serve, routes).await {
                eprintln!("Serve proxy port stopped: {e}")
            }
        });
        if app.access().host.is_some() {
            eprintln!("Tailscale Serve proxy port ready at 127.0.0.1:{port}");
        }
    }
    // The first page and turn then know which models can run.
    models::defaults::refresh(&app, auth::LOCAL);
    let worker = tokio::spawn(scheduler::worker(app.clone(), stop.clone()));
    let checks = tokio::spawn(background::worker(app.clone(), stop.clone()));
    let releases = tokio::spawn(releases::worker(app.clone(), stop.clone()));
    tokio::spawn(research::worker(app.clone(), stop.clone()));
    tokio::spawn(files::retention::worker(app.clone(), stop.clone()));
    tokio::spawn(server_update::worker(app.clone(), stop.clone()));
    tokio::spawn(github::watch::worker(app.clone(), stop.clone()));
    tokio::spawn(github::found::worker(app.clone(), stop.clone()));
    tokio::spawn(github::merge::worker(app.clone(), stop.clone()));
    tokio::spawn(github::draft::worker(app.clone(), stop.clone()));
    tokio::spawn(worktrees::worker(app.clone(), stop.clone()));
    tokio::spawn(conductor::parallel::worker(app.clone(), stop.clone()));
    tokio::spawn(messages::worker(app.clone(), stop.clone()));
    tokio::spawn(questions::worker(app.clone(), stop.clone()));
    tokio::spawn(decisions::worker::worker(app.clone(), stop.clone()));
    // After jobs::recover: leases of runs the restart ended are released
    // with the cleanup check, and interrupted host work resumes.
    tokio::spawn(environments::boxes::driver(app.clone(), stop.clone()));
    let maintenance = async {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            // The one thing that ends the server: without this session its lock
            // on the data is gone, and another server may be at work on it.
            resume::beat(&mut lock).await?;
            clean_up(&app).await;
        }
        #[allow(unreachable_code)]
        Ok::<(), sqlx::Error>(())
    };
    if let Some(listener) = localhost6 {
        let routes = router(app.clone(), false);
        let mut stop = stop.clone();
        tokio::spawn(async move {
            let ended = async move {
                let _ = stop.changed().await;
            };
            if let Err(e) = axum::serve(listener, routes)
                .with_graceful_shutdown(ended)
                .await
            {
                eprintln!("Local port on ::1 stopped: {e}")
            }
        });
    }
    println!("Subfloor • http://127.0.0.1:{}", app.cfg.port);
    let server =
        axum::serve(localhost, router(app.clone(), false)).with_graceful_shutdown(async move {
            let _ = stop.changed().await;
        });
    tokio::select! {
        result=server=>result?,
        _=terminate.recv()=>{},
        _=tokio::signal::ctrl_c()=>{},
        Err(error)=maintenance=>eprintln!("Lost database connection: {error}"),
    }
    // What runs now goes on after the next start (src/resume.rs).
    resume::stop();
    let _ = shutdown.send(true);
    research::egress::shutdown();
    app.markdown.clear();
    let _ = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(worker, checks, releases)
    })
    .await;
    // Not a crash. After a lost database this cannot be said, nor is it so.
    let _ = resume::alive(&app.db, true).await;
    Ok(())
}
