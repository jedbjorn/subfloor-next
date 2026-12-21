//! Only a server-side allowlist is accepted. Never parse native CLI config,
//! interpolate an operator's login into a path, or launch a CLI for status.
use crate::Config;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Account {
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    models: Vec<String>,
}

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
        && model.split('/').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && segment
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

pub(crate) struct Launch {
    pub(super) binary: PathBuf,
    pub(super) home: PathBuf,
}

impl Launch {
    pub(crate) fn new(cfg: &Config, profile: Option<&Path>) -> Result<Self> {
        let binary = cfg
            .opencode
            .as_ref()
            .filter(|path| path.is_absolute())
            .and_then(|path| path.canonicalize().ok())
            .filter(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0 && m.mode() & 0o022 == 0)
            })
            .context("Set SF_OPENCODE to the absolute path of a trusted OpenCode executable")?;
        let root = cfg.state.join("profiles");
        let home = profile
            .map_or_else(|| root.join("local"), Path::to_owned)
            .join("opencode");
        ensure!(
            home.starts_with(root) && private(&home),
            "Create your private OpenCode profile directory with permissions 0700"
        );
        Ok(Self { binary, home })
    }

    pub(super) fn account(&self, model: Option<&str>) -> Result<Account> {
        let path = self.home.join("account.json");
        // SAFETY: geteuid takes no arguments.
        let uid = unsafe { libc::geteuid() };
        ensure!(
            private(&self.home)
                && path.symlink_metadata().is_ok_and(|m| m.is_file()
                    && m.uid() == uid
                    && m.mode() & 0o077 == 0
                    && m.nlink() == 1
                    && m.len() <= 65536),
            "Create a private OpenCode account.json with permissions 0600"
        );
        let mut account: Account = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .context("Check the fields in your OpenCode account.json")?;
        ensure!(
            endpoint(&account.base_url),
            "Set an HTTPS or local loopback API base URL in your OpenCode account.json"
        );
        ensure!(
            !account.api_key.is_empty()
                && account.api_key.len() <= 8192
                && account.api_key.bytes().all(|b| b.is_ascii_graphic()),
            "Check the API key in your OpenCode account.json"
        );
        ensure!(
            account.provider.len() <= 32
                && !account.provider.contains('/')
                && !account.models.is_empty(),
            "Check the provider and model IDs in your OpenCode account.json"
        );
        for name in &mut account.models {
            *name = format!("{}/{}", account.provider, name);
            ensure!(
                valid_model(name),
                "Check the provider and model IDs in your OpenCode account.json"
            );
        }
        ensure!(
            model.is_none_or(|id| account.models.iter().any(|s| s == id)),
            "Choose a provider/model listed in your OpenCode account.json"
        );
        Ok(account)
    }
}

pub(crate) fn models(cfg: &Config, profile: Option<&Path>) -> Result<Vec<String>> {
    Ok(Launch::new(cfg, profile)?.account(None)?.models)
}

pub(crate) fn check(cfg: &Config, profile: Option<&Path>, model: Option<&str>) -> Result<()> {
    Launch::new(cfg, profile)?.account(model)?;
    Ok(())
}

#[test]
fn routes_use_exact_manual_ids_and_private_transport() {
    for s in ["demo/office-8107", "my-team/api/name:v1.2"] {
        assert!(valid_model(s));
    }
    for s in [
        "demo",
        "/x",
        "Cloud/x",
        "demo/@",
        "demo//x",
        "demo/../m",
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
