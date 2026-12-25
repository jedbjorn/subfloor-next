#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod downloads;
#[cfg(target_os = "linux")]
#[path = "../../src/login.rs"]
mod login;
mod owner;
mod servers;
mod tray_icon;

use servers::{Connections, BUNDLED};
use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use reqwest::{redirect::Policy, Client, StatusCode};
use serde::Deserialize;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    webview::{NewWindowResponse, PageLoadEvent},
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};

const DEFAULT_SERVER: &str = "http://127.0.0.1:39170/";
const TRIAL_TRAY_ID: &str = "subfloor-trial";

fn browser_url(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && !matches!(url.host_str(), Some("tauri.localhost" | "ipc.localhost"))
}

// Legacy workspace bookmarks may redirect the main webview to documentation.
// Open only the published reading pages in the system browser.
fn documentation_url(url: &Url) -> bool {
    documentation_page(url, include_str!("../../docs/site-url.txt").trim())
}

fn documentation_page(url: &Url, base: &str) -> bool {
    let page = url.as_str().split('#').next().unwrap_or_default();
    let path = page.strip_prefix(base);
    if base.contains("/blob/main/") {
        matches!(
            path,
            Some(
                "docs/admin.md"
                    | "docs/delivery.md"
                    | "docs/jobs.md"
                    | "docs/models.md"
                    | "docs/tailscale.md"
                    | "docs/workspace.md"
                    | "docs/README.md"
            )
        )
    } else {
        matches!(
            path,
            Some(
                "help/admin.html"
                    | "help/delivery.html"
                    | "help/jobs.html"
                    | "help/models.html"
                    | "help/tailscale.html"
                    | "help/workspace.html"
                    | "guide/index.html"
                    | "index.html"
                    | ""
            )
        )
    }
}

fn server_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    let local = matches!(host, "localhost" | "[::1]")
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    (browser_url(&url)
        && (local || url.scheme() == "https")
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn offline_page(url: &Url) -> bool {
    matches!(
        url.as_str().strip_prefix(BUNDLED),
        Some("/" | "/index.html" | "/access.html")
    )
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[derive(Deserialize)]
struct Status {
    running: u64,
    action_needed: u64,
}

enum StatusProbe {
    Available(Status),
    Forbidden,
    Unavailable,
}

struct TrayStatus {
    label: MenuItem<Wry>,
    icon: TrayIcon<Wry>,
    idle: Image<'static>,
    showing_alert: bool,
}

impl TrayStatus {
    fn update(&mut self, text: impl AsRef<str>, action_needed: u64) {
        // AppIndicator replaces its temporary PNG on each set_icon call.
        let alert = action_needed > 0;
        if alert != self.showing_alert {
            let image = if alert {
                tray_icon::with_alert(&self.idle)
            } else {
                self.idle.clone()
            };
            if self.icon.set_icon(Some(image)).is_ok() {
                self.showing_alert = alert;
            }
        }
        let _ = self.label.set_text(text);
    }
}

fn status_client() -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(4))
        .build()
}

async fn read_status(client: &Client, url: &Url) -> StatusProbe {
    let request = owner::authorize(client.get(url.clone()), url);
    let Ok(mut response) = request.send().await else {
        return StatusProbe::Unavailable;
    };
    match response.status() {
        StatusCode::FORBIDDEN => return StatusProbe::Forbidden,
        StatusCode::OK => {}
        _ => return StatusProbe::Unavailable,
    }
    let mut body = Vec::new();
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(_) => return StatusProbe::Unavailable,
        };
        if body.len() + chunk.len() > 4096 {
            return StatusProbe::Unavailable;
        }
        body.extend_from_slice(&chunk);
    }
    // A server that only says it is up needs its link: its own page tells how.
    if body == br#"{"ready":true}"# {
        return StatusProbe::Available(Status {
            running: 0,
            action_needed: 0,
        });
    }
    serde_json::from_slice(&body)
        .map(StatusProbe::Available)
        .unwrap_or(StatusProbe::Unavailable)
}

async fn monitor(
    client: Client,
    connections: Connections,
    window: WebviewWindow,
    mut tray: Option<TrayStatus>,
    available: Arc<AtomicBool>,
) {
    let reload = &connections.reload;
    let mut server = connections.active();
    // Wait for the local page to finish before navigating away from it.
    reload.notified().await;
    let mut connect = true;
    let mut local_page = Some("index.html");
    // A Mac has no server of its own: a first start that reaches none asks for one.
    let mut offer = cfg!(target_os = "macos") && connections.unchosen();
    loop {
        let selected = connections.active();
        if selected != server {
            available.store(false, Ordering::Relaxed);
            server = selected;
            connect = true;
            local_page = Some("index.html");
            if let Some(tray) = &mut tray {
                tray.update("Connecting…", 0);
            }
            let _ = window.navigate(Url::parse(&format!("{BUNDLED}/index.html")).unwrap());
        }
        let status_url = server.join("api/status").unwrap();
        let status = read_status(&client, &status_url).await;
        if connections.active() != server {
            continue;
        }
        available.store(
            matches!(status, StatusProbe::Available(_)),
            Ordering::Relaxed,
        );
        if std::mem::take(&mut offer) && matches!(status, StatusProbe::Unavailable) {
            connections.choose.notify_one();
        }
        let delay = match status {
            StatusProbe::Available(status) => {
                if let Some(tray) = &mut tray {
                    tray.update(
                        format!(
                            "Running {} · Action needed {}",
                            status.running, status.action_needed
                        ),
                        status.action_needed,
                    );
                }
                if connect
                    && window
                        .navigate(owner::entry(&client, &server).await)
                        .is_ok()
                {
                    connect = false;
                    local_page = None;
                }
                Duration::from_secs(15)
            }
            failure => {
                let (message, page) = if matches!(failure, StatusProbe::Forbidden) {
                    ("Project access needed", "access.html")
                } else {
                    ("Daemon unavailable", "index.html")
                };
                if let Some(tray) = &mut tray {
                    tray.update(message, 0);
                }
                // Once the workspace is open, a failed check must not replace it.
                if local_page.is_some_and(|current| current != page)
                    && window
                        .navigate(Url::parse(&format!("{BUNDLED}/{page}")).unwrap())
                        .is_ok()
                {
                    local_page = Some(page);
                }
                Duration::from_secs(5)
            }
        };
        // Preserve the open page and unsent drafts across transient outages.
        if tray.is_none() && !connect {
            reload.notified().await;
            connect = true;
        } else if tokio::time::timeout(delay, reload.notified()).await.is_ok() {
            connect = true;
        }
    }
}

fn setup(
    app: &mut tauri::App,
    title: &'static str,
    tray_id: &'static str,
) -> Result<(), Box<dyn std::error::Error>> {
    let connections = Connections::load(app.path().app_config_dir()?)?;
    let client = status_client()?;
    let on_load = connections.reload.clone();
    let navigation = connections.clone();
    let popup = connections.clone();
    let pages = client.clone();
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title(title)
        .inner_size(1280.0, 820.0)
        .min_inner_size(720.0, 480.0);
    // On Linux and macOS the only authorized saves have their own WebKit
    // destination handler. Never let Wry fall back to writing anywhere else.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let window = window.on_download(|_, _| false);
    // Tauri's file-drop handler takes drags away from the page on macOS:
    // dropping files on a message and dragging roadmap cards need them.
    #[cfg(target_os = "macos")]
    let window = window.disable_drag_drop_handler();
    let window = window
        .on_navigation(move |url| {
            if documentation_url(url) {
                let _ = open::that_detached(url.as_str());
                return false;
            }
            !navigation.request_picker(url) && (offline_page(url) || navigation.workspace(url))
        })
        .on_new_window(move |url, _| {
            if !popup.request_picker(&url) && browser_url(&url) {
                let (client, server) = (pages.clone(), popup.active());
                tauri::async_runtime::spawn(async move {
                    let url = owner::page(&client, &server, &url).await;
                    let _ = open::that_detached(url.as_str());
                });
            }
            NewWindowResponse::Deny
        })
        .on_page_load(move |_, page| {
            if page.event() == PageLoadEvent::Finished && offline_page(page.url()) {
                on_load.notify_one();
            }
        })
        .build()?;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    downloads::install(&window, connections.clone())?;

    tauri::async_runtime::spawn(connections.clone().serve_picker(app.handle().clone()));
    let available = Arc::new(AtomicBool::new(false));
    let status = match build_tray(app, connections.clone(), title, tray_id, available.clone()) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("Tray unavailable ({error}). Closing the window will exit Subfloor.");
            None
        }
    };
    tauri::async_runtime::spawn(monitor(client, connections, window, status, available));
    Ok(())
}

fn build_tray(
    app: &tauri::App,
    connections: Connections,
    title: &str,
    tray_id: &str,
    available: Arc<AtomicBool>,
) -> Result<TrayStatus, Box<dyn std::error::Error>> {
    let status = MenuItem::new(app, "Connecting…", false, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", format!("Show {title}"), true, None::<&str>)?;
    let check_in = MenuItem::with_id(app, "check-in", "Check in", true, None::<&str>)?;
    let refresh = MenuItem::with_id(
        app,
        "refresh",
        format!("Reload {title}"),
        true,
        None::<&str>,
    )?;
    let servers = MenuItem::with_id(app, "servers", "Switch server…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", format!("Quit {title}"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&status, &show, &check_in, &servers, &refresh, &quit])?;
    let idle = tray_icon::idle(
        app.default_window_icon().ok_or("Missing tray icon")?,
        tray_id == TRIAL_TRAY_ID,
    );
    let icon = TrayIconBuilder::with_id(tray_id)
        .icon(idle.clone())
        .tooltip(title)
        .menu(&menu)
        // A menu bar icon opens its menu; a panel icon shows the window.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "check-in" => {
                if app.get_webview_window("servers").is_some() {
                    connections.choose.notify_one();
                    return;
                }
                show_main(app);
                // A failed probe leaves a draft on screen. Only signal a
                // workspace on the selected server while it is available.
                if let Some(window) = app.get_webview_window("main") {
                    if available.load(Ordering::Relaxed)
                        && window.url().is_ok_and(|url| connections.workspace(&url))
                    {
                        let _ = window.eval("window.dispatchEvent(new Event('subfloor:check-in'))");
                    }
                }
            }
            "servers" => connections.choose.notify_one(),
            "refresh" => {
                show_main(app);
                connections.reload.notify_one();
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if !cfg!(target_os = "macos") {
                    show_main(tray.app_handle());
                }
            }
        })
        .build(app)?;

    Ok(TrayStatus {
        label: status,
        icon,
        idle,
        showing_alert: false,
    })
}

// Only the trial launcher supplies this flag. Inherited server settings must
// never make a regular launch claim a trial's window, storage or tray.
fn trial_port() -> Option<u16> {
    use std::{
        env,
        path::{Path, PathBuf},
    };
    let port: u16 = env::var("SF_PORT").ok()?.parse().ok()?;
    let server = server_url(&env::var("SUBFLOOR_URL").ok()?)?;
    if port < 1024 || port == 39170 || server.as_str() != format!("http://127.0.0.1:{port}/") {
        return None;
    }
    let root = PathBuf::from(env::var_os("SF_STATE")?).join("desktop");
    for (variable, dir) in [
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
    ] {
        if !root.is_absolute() || Path::new(&env::var_os(variable)?) != root.join(dir) {
            return None;
        }
    }
    Some(port)
}

/// The launcher's file name without `.desktop` (scripts/install-launcher).
/// Linux desktops find a window's icon and name by it.
#[cfg(target_os = "linux")]
const LAUNCHER: &str = "dev.subfloor.next.local";

fn main() {
    // GTK reads it once, when the first window opens.
    #[cfg(target_os = "linux")]
    webkit2gtk::glib::set_prgname(Some(LAUNCHER));
    let instance =
        tauri_plugin_single_instance::Builder::new().callback(|app, _, _| show_main(app));
    let (title, tray_id, instance) = if std::env::args_os().nth(1).is_some_and(|s| s == "--trial") {
        let Some(port) = trial_port() else {
            eprintln!("Use ./scripts/subfloor trial desktop to start the separate trial client.");
            std::process::exit(2);
        };
        (
            "Subfloor Next Trial",
            TRIAL_TRAY_ID,
            instance.dbus_id(format!("dev.subfloor.desktop.trial.p{port}")),
        )
    } else {
        ("Subfloor", "subfloor", instance)
    };
    tauri::Builder::default()
        // The web UI only talks to subfloord. Don't supply Tauri's IPC key
        // or JavaScript transport to the webview, even on the local page.
        .invoke_system("")
        .plugin(instance.build())
        .setup(move |app| setup(app, title, tray_id))
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if app.tray_by_id(tray_id).is_none() {
                    app.exit(0);
                    return;
                }
                // Hiding a full screen window leaves its empty space on screen:
                // leave full screen first, and hide once macOS has animated that.
                #[cfg(target_os = "macos")]
                if window.is_fullscreen().unwrap_or_default()
                    && window.set_fullscreen(false).is_ok()
                {
                    api.prevent_close();
                    let window = window.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let _ = window.hide();
                    });
                    return;
                }
                if window.hide().is_ok() {
                    api.prevent_close();
                } else {
                    app.exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Could not start Subfloor")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_main(_app);
            }
        });
}

#[cfg(test)]
mod tests;
