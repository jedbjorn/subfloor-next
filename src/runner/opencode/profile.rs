//! OpenCode's account comes from the vault: the provider ids, model lists and
//! real upstream base URLs from vault metadata, the key never. Each turn gets
//! a run token from the key proxy instead. Never parse native CLI config,
//! interpolate an operator's login into a path, or launch a CLI for status.
use crate::{
    App, Config,
    vault::{
        accounts::{self, Account},
        proxy,
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const NO_ACCOUNT: &str = "Add a key with its models in Settings → Vault to use OpenCode.";
const UNAVAILABLE: &str = "The vault is unavailable. Check Settings → Vault.";
/// Lease lifetime beyond the turn timeout.
const MARGIN: Duration = Duration::from_secs(60);

pub(crate) fn valid_model(id: &str) -> bool {
    let Some((provider, model)) = id.split_once('/') else {
        return false;
    };
    id.len() <= 128
        && provider.len() <= 32
        && provider
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
        && provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        // OpenRouter names a maker's moving release `~<maker>/<model>-latest`.
        && model.split('/').all(|segment| {
            segment
                .strip_prefix('~')
                .unwrap_or(segment)
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && segment
                    .strip_prefix('~')
                    .unwrap_or(segment)
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        })
}

pub(crate) fn endpoint(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    raw.is_ascii()
        && !raw.contains(['{', '}', '\\'])
        && !raw
            .chars()
            .any(|c| c.is_ascii_whitespace() || c.is_control())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && (url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
}

pub(super) fn private(path: &Path) -> bool {
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    path.canonicalize().is_ok_and(|p| p == path)
        && path
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o777 == 0o700)
}

pub(crate) const MISSING: &str = "Install OpenCode on the server to use it.";
pub(crate) const UNTRUSTED: &str = "Install the standalone OpenCode, writable only by its owner.";
const OFF: &str = "OpenCode is turned off on this server.";

/// Where this server's OpenCode stands. Found like Codex and Claude Code: on
/// PATH, then the official installer's `~/.opencode/bin`. `SF_OPENCODE`
/// names an executable instead, or `off` hides OpenCode.
pub(crate) enum Executable {
    Off,
    Missing,
    Untrusted,
    Found(PathBuf),
}

/// Resolve `SF_OPENCODE` once at startup, so `cfg.opencode` is the
/// executable in use (explicit or found) and `None` when off or not found.
pub(crate) fn settle(cfg: &mut Config) {
    if cfg.opencode.as_deref() == Some(Path::new("off")) {
        cfg.opencode = None;
        cfg.opencode_off = true;
    } else if cfg.opencode.is_none() {
        cfg.opencode = search();
    }
}

/// Checked on every read: an install after startup is found, and a
/// replaced file is checked again.
pub(crate) fn locate(cfg: &Config) -> Executable {
    if cfg.opencode_off {
        return Executable::Off;
    }
    let Some(candidate) = cfg.opencode.clone().or_else(search) else {
        return Executable::Missing;
    };
    if candidate.is_absolute() && !candidate.exists() {
        return Executable::Missing;
    }
    match Some(candidate)
        .filter(|path| path.is_absolute())
        .and_then(|path| path.canonicalize().ok())
        .filter(|p| trusted(p) && owned(p) && !node_launcher(p))
    {
        Some(path) => Executable::Found(path),
        None => Executable::Untrusted,
    }
}

fn search() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installer = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".opencode/bin"));
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .chain(installer)
        .map(|dir| dir.join("opencode"))
        .find(|file| file.is_file())
}

/// The trusted OpenCode executable, or the fixed setup message.
pub(super) fn binary(cfg: &Config) -> Result<PathBuf> {
    match locate(cfg) {
        Executable::Found(path) => Ok(path),
        Executable::Off => anyhow::bail!(OFF),
        Executable::Missing => anyhow::bail!(MISSING),
        Executable::Untrusted => anyhow::bail!(UNTRUSTED),
    }
}

/// The pinned copy of this daemon's executable and the file it must still be.
struct Pinned {
    path: PathBuf,
    dev: u64,
    ino: u64,
}
static PINNED: std::sync::OnceLock<Pinned> = std::sync::OnceLock::new();

/// Copies the running executable (`/proc/self/exe`, which stays readable after
/// a rebuild replaces the file on disk) into private state, so sandboxes keep
/// binding the very binary that runs even when the checkout is rebuilt.
pub(crate) fn pin(state: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = state.join("forward");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    ensure!(private(&dir), "Keep {} private (mode 0700)", dir.display());
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::copy(&mut std::fs::File::open("/proc/self/exe")?, &mut temp)?;
    temp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o500))?;
    temp.as_file().sync_all()?;
    let path = dir.join("subfloord");
    temp.persist(&path)?;
    let meta = path.symlink_metadata()?;
    ensure!(trusted(&path) && owned(&path), "Untrusted executable copy");
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.file_name() != "subfloord" {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = PINNED.set(Pinned {
        path,
        dev: meta.dev(),
        ino: meta.ino(),
    });
    Ok(())
}

/// This daemon's own executable, the sandbox entrypoint (`opencode-forward`):
/// the private copy made at startup while it is still that exact file, owned
/// here and writable by no one else. Without a copy (tests), the executable
/// itself while it is still the trusted file it was started from.
pub(crate) fn forwarder() -> Option<PathBuf> {
    let Some(pinned) = PINNED.get() else {
        return std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .ok()
            .filter(|p| trusted(p));
    };
    pinned
        .path
        .canonicalize()
        .ok()
        .filter(|p| *p == pinned.path && trusted(p) && owned(p))
        .filter(|p| {
            p.metadata()
                .is_ok_and(|m| m.dev() == pinned.dev && m.ino() == pinned.ino)
        })
}

fn trusted(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0 && m.mode() & 0o022 == 0)
}

/// Another account could replace its own file between checks and runs.
fn owned(path: &Path) -> bool {
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    path.metadata()
        .is_ok_and(|m| m.uid() == uid || m.uid() == 0)
}

/// npm's `opencode` is a Node launcher for a package the sandbox can't see.
fn node_launcher(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    path.components().any(|c| c.as_os_str() == "node_modules")
        && std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok_and(|()| &head == b"#!")
}

/// `login`'s own vault accounts for a run in `project`. There is no fallback
/// to anyone else's.
pub(super) async fn accounts(login: &str, project: Option<Uuid>) -> Result<Vec<Account>> {
    accounts::list(login, project)
        .await
        .ok()
        .context(UNAVAILABLE)
}

fn pick(list: Vec<Account>, model: Option<&str>) -> Result<Account> {
    let model = model.context("Choose an OpenCode provider/model")?;
    ensure!(!list.is_empty(), NO_ACCOUNT);
    let id = accounts::pick(&list, model).map(|a| (a.kind, a.id.clone()));
    let (kind, id) =
        id.with_context(|| format!("Add a key that lists {model} in Settings → Vault."))?;
    Ok(list
        .into_iter()
        .find(|a| a.kind == kind && a.id == id)
        .expect("picked account"))
}

/// A run token held for the current turn. Replaced per turn; dropped (and so
/// revoked) with the launch when the run ends.
struct Held {
    lease: proxy::Lease,
    kind: &'static str,
    alias: Option<String>,
    minted: Instant,
}

#[derive(Clone)]
pub(crate) struct Launch {
    pub(super) binary: PathBuf,
    /// This daemon's own executable, the sandbox entrypoint.
    pub(super) forwarder: PathBuf,
    pub(super) socket: PathBuf,
    pub(super) home: PathBuf,
    /// Not the server owner: a home of the chat's own.
    pub(super) member: bool,
    /// Whose run it is: only this person's keys serve it.
    pub(super) login: String,
    project: Option<Uuid>,
    limit: Option<Duration>,
    held: Arc<Mutex<Option<Held>>>,
}

impl Launch {
    /// For a run of `login`. Mints the first run token when `model` names a
    /// vault-backed provider; later turns renew it.
    pub(crate) async fn new(
        app: &App,
        login: &str,
        project: Option<Uuid>,
        model: Option<&str>,
        limit: Option<Duration>,
    ) -> Result<Self> {
        let cfg = &app.cfg;
        let binary = binary(cfg)?;
        let forwarder = forwarder().context("Subfloor was updated. Restart it to use OpenCode")?;
        let socket = proxy::socket()
            .context("OpenCode cannot reach the vault. Restart Subfloor")?
            .to_owned();
        let root = cfg.state.join("profiles");
        // Sessions stay in the person's own profile, never named by login.
        let profile = crate::connections::profile_path(&app.db, cfg, login).await?;
        let member = profile.is_some();
        let home = profile
            .unwrap_or_else(|| root.join("local"))
            .join("opencode");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        ensure!(
            home.starts_with(root) && private(&home),
            "Keep the private OpenCode profile directory at permissions 0700"
        );
        let launch = Self {
            binary,
            forwarder,
            socket,
            home,
            member,
            login: login.to_owned(),
            project,
            limit,
            held: Arc::default(),
        };
        if model.is_some() {
            let account = launch.account(model).await?;
            launch.token(&account)?;
        }
        Ok(launch)
    }

    /// The vault account serving `model` for this run's project.
    pub(super) async fn account(&self, model: Option<&str>) -> Result<Account> {
        pick(accounts(&self.login, self.project).await?, model)
    }

    /// Recheck a lead choice against the vault, e.g. before a repair turn.
    pub(crate) async fn check_model(&self, model: Option<&str>) -> Result<()> {
        self.account(model).await.map(drop)
    }

    /// The run token for one turn on `account`. A token minted moments ago
    /// for the same provider is reused; otherwise a fresh one replaces it.
    pub(super) fn token(&self, account: &Account) -> Result<Zeroizing<String>> {
        let mut held = self.held.lock().expect("OpenCode lease");
        let fresh = held.as_ref().is_some_and(|h| {
            h.kind == account.kind && h.alias == account.alias && h.minted.elapsed() < MARGIN / 2
        });
        if !fresh {
            *held = None;
            let lease = proxy::lease(
                &self.login,
                self.project,
                account.kind,
                account.alias.as_deref(),
                crate::runner::lease_time(self.limit),
            )
            .context("OpenCode cannot reach the vault. Restart Subfloor")?;
            *held = Some(Held {
                lease,
                kind: account.kind,
                alias: account.alias.clone(),
                minted: Instant::now(),
            });
        }
        let token = held.as_ref().expect("held lease").lease.token().expose();
        Ok(Zeroizing::new(token.to_owned()))
    }
}

/// `(provider ids, provider/model ids)` `login` may choose: their own keys'.
pub(crate) async fn models(
    cfg: &Config,
    login: &str,
    project: Option<Uuid>,
) -> Result<(Vec<String>, Vec<String>)> {
    binary(cfg)?;
    let list = accounts(login, project).await?;
    let ids = list.iter().map(|a| a.id.clone()).collect();
    let models = list.iter().flat_map(Account::model_ids).collect();
    Ok((ids, models))
}

pub(crate) async fn check(
    cfg: &Config,
    login: &str,
    project: Option<Uuid>,
    model: Option<&str>,
) -> Result<()> {
    binary(cfg)?;
    pick(accounts(login, project).await?, model).map(drop)
}

#[test]
fn explicit_executables_keep_every_trust_check() -> Result<()> {
    use clap::Parser;
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let found = |value: &Path| {
        let mut cfg = Config::parse_from(
            ["subfloord", "--state", "/tmp"]
                .into_iter()
                .chain(["--opencode", value.to_str().expect("path")]),
        );
        settle(&mut cfg);
        match locate(&cfg) {
            Executable::Found(path) => Some(path),
            Executable::Off => Some("off".into()),
            Executable::Missing => Some("missing".into()),
            Executable::Untrusted => None,
        }
    };
    let file = tmp.path().join("opencode");
    std::fs::write(&file, "#!/bin/sh\n")?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
    let canonical = file.canonicalize()?;
    assert_eq!(found(&file), Some(canonical.clone()));
    assert_eq!(found(Path::new("off")), Some("off".into()));
    assert_eq!(found(Path::new("opencode")), None);
    assert_eq!(found(&tmp.path().join("absent")), Some("missing".into()));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o775))?;
    assert_eq!(found(&file), None);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))?;
    assert_eq!(found(&file), None);
    let npm = tmp.path().join("node_modules/opencode-ai/bin");
    std::fs::create_dir_all(&npm)?;
    std::fs::write(npm.join("opencode"), "#!/usr/bin/env node\n")?;
    std::fs::set_permissions(npm.join("opencode"), std::fs::Permissions::from_mode(0o755))?;
    assert_eq!(found(&npm.join("opencode")), None);
    Ok(())
}

#[test]
fn routes_use_exact_manual_ids_and_private_transport() {
    for s in [
        "demo/office-8107",
        "my-team/api/name:v1.2",
        "openrouter/~deepseek/deepseek-flash-latest",
    ] {
        assert!(valid_model(s));
    }
    for s in [
        "demo",
        "/x",
        "Cloud/x",
        "demo/@",
        "demo//x",
        "demo/../m",
        "demo/~",
        "demo/a~b",
        "demo/x y",
        "-flag/a",
    ] {
        assert!(!valid_model(s));
    }
    for url in [
        "https://example.test/v1",
        "http://127.0.0.1:8123/v1",
        "http://[::1]:8020",
    ] {
        assert!(endpoint(url));
    }
    for url in [
        "http://cloud.example/v1",
        "https://key@cloud.example",
        "file:///a",
        "https://a/{env:key}",
        "https://a/b?key",
    ] {
        assert!(!endpoint(url));
    }
}
