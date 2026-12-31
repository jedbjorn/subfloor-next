//! The native chooser is a separate bundled window. The remote workspace can
//! ask to open it, but cannot select a destination or see the saved addresses.
use super::{browser_url, server_url, DEFAULT_SERVER};
use std::{
    env, fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
};
use tauri::{
    webview::NewWindowResponse, AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder,
};
use tokio::sync::Notify;

pub const BUNDLED: &str = if cfg!(windows) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};
const PICKER: &str = "/servers/index.html";

#[derive(Clone)]
pub struct Connections {
    active: Arc<RwLock<Url>>,
    file: PathBuf,
    pub choose: Arc<Notify>,
    pub reload: Arc<Notify>,
    /// The chooser's window shows before Tauri lists it.
    opening: Arc<AtomicBool>,
}

impl Connections {
    pub fn load(directory: PathBuf) -> Result<Self, &'static str> {
        let file = directory.join("server");
        let active = match env::var("SUBFLOOR_URL") {
            Err(env::VarError::NotPresent) => fs::read_to_string(&file)
                .ok()
                .as_deref()
                .and_then(server_url)
                .unwrap_or_else(|| Url::parse(DEFAULT_SERVER).unwrap()),
            value => value.ok().as_deref().and_then(server_url).ok_or(
                "SUBFLOOR_URL must be a loopback HTTP or trusted HTTPS origin without credentials",
            )?,
        };
        Ok(Self {
            active: Arc::new(RwLock::new(active)),
            file,
            choose: Arc::new(Notify::new()),
            reload: Arc::new(Notify::new()),
            opening: Arc::default(),
        })
    }

    pub fn active(&self) -> Url {
        self.active.read().unwrap().clone()
    }

    /// Nothing has named a server yet.
    pub fn unchosen(&self) -> bool {
        env::var_os("SUBFLOOR_URL").is_none() && !self.file.exists()
    }

    pub fn workspace(&self, url: &Url) -> bool {
        browser_url(url) && url.origin() == self.active().origin()
    }

    pub fn request_picker(&self, url: &Url) -> bool {
        if url.path() == PICKER && (self.workspace(url) || bundled_picker(url)) {
            self.choose.notify_one();
            return true;
        }
        false
    }

    /// The chooser is open, or opens now.
    pub fn choosing(&self, app: &AppHandle) -> bool {
        self.opening.load(Ordering::SeqCst) || app.get_webview_window("servers").is_some()
    }

    fn select(&self, url: Url) {
        if let Err(error) = fs::create_dir_all(self.file.parent().unwrap())
            .and_then(|_| fs::write(&self.file, url.as_str()))
        {
            eprintln!("Could not remember the selected server: {error}");
        }
        *self.active.write().unwrap() = url;
        self.reload.notify_one();
    }

    pub async fn serve_picker(self, app: AppHandle) {
        loop {
            self.choose.notified().await;
            if let Some(window) = app.get_webview_window("servers") {
                let _ = window.show();
                let _ = window.set_focus();
                continue;
            }
            self.opening.store(true, Ordering::SeqCst);
            let connections = self.clone();
            let handle = app.clone();
            // Before a Mac has a server, the default address is not one to list.
            let origin = if cfg!(target_os = "macos") && self.unchosen() {
                "\"\"".to_owned()
            } else {
                serde_json::to_string(self.active().as_str()).unwrap()
            };
            let native_login = cfg!(any(target_os = "linux", target_os = "macos"));
            let window =
                WebviewWindowBuilder::new(&app, "servers", WebviewUrl::App(PICKER[1..].into()))
                    .title("Subfloor · Servers")
                    .inner_size(580.0, 540.0)
                    .min_inner_size(340.0, 380.0)
                    .initialization_script(format!("window.__SUBFLOOR_ORIGIN__={origin}; window.__TAILSCALE_LOGIN__={native_login}"))
                    .on_new_window(|_, _| NewWindowResponse::Deny)
                    .on_navigation(move |url| {
                        #[cfg(target_os = "linux")]
                        if url.as_str().strip_prefix(BUNDLED) == Some("/servers/tailscale") {
                            let cli = super::login::program("SF_TAILSCALE", "/usr/bin/tailscale");
                            if !cli.is_file() || super::login::terminal(&cli, &["up"], None).is_err() {
                                if let Some(window) = handle.get_webview_window("servers") {
                                    let _ = window.eval("document.querySelector('#sign-in-note').textContent='Install Tailscale if needed, then run tailscale up locally.'");
                                }
                            }
                            return false;
                        }
                        #[cfg(target_os = "macos")]
                        if url.as_str().strip_prefix(BUNDLED) == Some("/servers/tailscale") {
                            let opened = std::process::Command::new("/usr/bin/open")
                                .args(["-a", "Tailscale"])
                                .status()
                                .is_ok_and(|status| status.success());
                            if !opened {
                                if let Some(window) = handle.get_webview_window("servers") {
                                    let _ = window.eval("document.querySelector('#sign-in-note').textContent='Install the Tailscale app from tailscale.com/download, then sign in there.'");
                                }
                            }
                            return false;
                        }
                        if let Some(server) = picker_selection(url) {
                            connections.select(server);
                            let handle = handle.clone();
                            tauri::async_runtime::spawn(async move {
                                if let Some(window) = handle.get_webview_window("servers") {
                                    let _ = window.destroy();
                                }
                                super::show_main(&handle);
                            });
                        }
                        bundled_picker(url)
                    })
                    .build();
            self.opening.store(false, Ordering::SeqCst);
            if let Err(error) = window {
                eprintln!("Cannot open the server chooser: {error}");
            }
        }
    }
}

fn bundled_picker(url: &Url) -> bool {
    url.as_str().strip_prefix(BUNDLED) == Some(PICKER)
}

// Never handle this path on the remote workspace's webview.
pub(super) fn picker_selection(url: &Url) -> Option<Url> {
    let path = url.as_str().strip_prefix(BUNDLED)?;
    if !path.starts_with("/connect?") || url.fragment().is_some() {
        return None;
    }
    let mut params = url.query_pairs();
    let (key, destination) = params.next()?;
    if key != "server" || params.next().is_some() {
        return None;
    }
    server_url(&destination)
}
