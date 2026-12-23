//! The effort levels OpenCode offers for each model of a person's keys, read
//! from OpenCode itself: a session without a prompt, in the sandbox without
//! network. Nothing reaches a provider and nothing is kept on disk.
use super::{acp, profile, sandbox};
use crate::{Config, runner::process};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::time::timeout;

pub(crate) type Levels = HashMap<String, Vec<String>>;

/// What the levels depend on: OpenCode's file and the listed models.
type Key = (u64, u64, i64, Vec<String>);

type Cache = HashMap<String, (Key, Instant, Levels)>;

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
static SINGLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A reading stays current this long; one with a gap is tried again sooner.
const TTL: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(60);

/// `login`'s models with the levels each offers. A model OpenCode did not
/// answer for is left out.
pub(crate) async fn levels(cfg: &Config, login: &str) -> Levels {
    read(cfg, login).await.unwrap_or_default()
}

async fn read(cfg: &Config, login: &str) -> Result<Levels> {
    let binary = profile::binary(cfg)?;
    let accounts = profile::accounts(login, None).await?;
    let meta = binary.metadata()?;
    let models: Vec<String> = accounts.iter().flat_map(|a| a.model_ids()).collect();
    let key = (meta.ino(), meta.len(), meta.mtime(), models);
    let cached = || {
        let cache = CACHE.lock().expect("OpenCode levels");
        let (_, _, levels) = cache.get(login).filter(|(k, at, levels)| {
            let whole = key.3.iter().all(|m| levels.contains_key(m));
            *k == key && at.elapsed() < if whole { TTL } else { RETRY }
        })?;
        Some(levels.clone())
    };
    if let Some(levels) = cached() {
        return Ok(levels);
    }
    let _single = SINGLE.lock().await;
    if let Some(levels) = cached() {
        return Ok(levels);
    }
    // One provider that fails leaves the others' levels.
    let sessions = accounts.iter().map(|account| {
        let ids: Vec<String> = account.model_ids().collect();
        let binary = &binary;
        async move {
            if ids.is_empty() {
                return Levels::new();
            }
            match timeout(Duration::from_secs(15), session(binary, account, &ids)).await {
                Ok(Ok(found)) => found,
                _ => Levels::new(),
            }
        }
    });
    let levels: Levels = futures_util::future::join_all(sessions)
        .await
        .into_iter()
        .flatten()
        .collect();
    CACHE
        .lock()
        .expect("OpenCode levels")
        .insert(login.to_owned(), (key, Instant::now(), levels.clone()));
    Ok(levels)
}

async fn session(
    binary: &std::path::Path,
    account: &crate::vault::accounts::Account,
    ids: &[String],
) -> Result<Levels> {
    let (_scratch, mut cmd) = offline(binary, account, ids)?;
    cmd.args(["/h/opencode", "acp", "--log-level", "error"]);
    let mut cli = process::Interactive::spawn(&mut cmd)?;
    let (sid, mut request) = acp::open(&mut cli).await?;
    let mut levels = Levels::new();
    for id in ids {
        let set: Value = acp::choose(&mut cli, request, &sid, "model", id).await?;
        acp::selected(&set["configOptions"], id)?;
        levels.insert(id.clone(), acp::levels(&set["configOptions"]));
        request += 1;
    }
    Ok(levels)
}

/// The sandbox for a question to OpenCode itself about `ids` of `account`,
/// without a key and without network. The caller adds the program; the
/// folder holds its settings while it runs.
pub(super) fn offline(
    binary: &std::path::Path,
    account: &crate::vault::accounts::Account,
    ids: &[String],
) -> Result<(crate::runner::scratch::Scratch, tokio::process::Command)> {
    let scratch = process::scratch()?;
    let first = ids.first().context("model id")?;
    let mut config = sandbox::settings(account, first, sandbox::Files::Read, false, None)?;
    for id in ids {
        let (_, name) = id.split_once('/').context("model id")?;
        config["providers"][&account.id]["models"][name] = json!({"name":name});
    }
    let file = scratch.path().join("opencode.json");
    std::fs::write(&file, serde_json::to_vec(&config)?)?;
    let mut cmd = sandbox::offline();
    cmd.args(["--tmpfs", "/home/agent", "--ro-bind"])
        .arg(binary)
        .arg("/h/opencode")
        .arg("--ro-bind")
        .arg(&file)
        .arg("/home/agent/.config/opencode/opencode.json")
        .args(["--tmpfs", "/workspace"])
        .args(["--chdir", "/workspace", "--remount-ro", "/", "--"])
        .env("HOME", "/home/agent")
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_DATA_HOME", "/tmp/data")
        .env("XDG_STATE_HOME", "/tmp/state")
        .env("XDG_CACHE_HOME", "/tmp/cache")
        .env("XDG_RUNTIME_DIR", "/run")
        .envs(sandbox::QUIET)
        // No key and no network: nothing here sends a prompt.
        .env("SF_PROXY_TOKEN", "none")
        .env(super::forward::URL_ENV, "http://127.0.0.1:1");
    Ok((scratch, cmd))
}
