//! ACP has no isolated workspace capability. The CLI sees only one checkout,
//! a generated read-only config, and its own session's private data directory.
//! It has no network of its own: the only way out is the forwarder (this
//! daemon's own executable as the sandbox entrypoint) on the sandbox
//! loopback, which carries bytes to the vault key proxy's socket. OpenCode
//! holds a run token, never a provider key.
//!
//! Full access adds the web for its shell: a second forwarded port to the
//! egress proxy (`research::egress`), with `HTTPS_PROXY` set to it and a
//! lease for this run. That proxy carries HTTPS (and plain HTTP on port 80)
//! to public addresses only and refuses loopback, private and tailnet ones,
//! so the server's own ports and the key proxy's upstream stay out of reach;
//! provider calls still go to the key proxy on the sandbox loopback.
use super::{Launch, forward, lead};
use crate::{
    questions,
    runner::{Job, process},
    vault::{accounts::Account, providers, proxy},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use tokio::process::Command;

// Common script links and package shims use relative paths. Resolve each
// component under the mount without ever following a link on the host.
fn local_file(root: &Path, dir: &Path, target: &Path) -> bool {
    let mut resolved = dir.to_owned();
    for part in target.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir if resolved != root => {
                resolved.pop();
            }
            Component::Normal(name) if name != ".git" => {
                resolved.push(name);
                if !resolved.symlink_metadata().is_ok_and(|m| !m.is_symlink()) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    resolved
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.nlink() == 1)
}

/// The project's own OpenCode settings (`opencode.json`, `.opencode`) may be
/// there: `OPENCODE_DISABLE_PROJECT_CONFIG` keeps OpenCode from loading them,
/// which `tests/native_opencode.py` proves on the installed version.
fn inspect(root: PathBuf) -> Result<()> {
    let mut pending = vec![root.clone()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let meta = entry.metadata()?;
            if name == ".git" && dir == root {
                ensure!(
                    meta.is_file() || meta.is_dir(),
                    "Unsupported OpenCode checkout metadata"
                );
                continue;
            }
            // The mount hides only the checkout's own Git metadata. A nested
            // repository's would stay readable and writable: its remotes can
            // hold a sign-in, its hooks run on the host.
            ensure!(
                !name.eq_ignore_ascii_case(".git"),
                "OpenCode requires a checkout without nested Git repositories"
            );
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                // In particular a workspace symlink could give a native file
                // tool an apparently local path into its own private profile.
                ensure!(
                    (meta.is_file() && meta.nlink() == 1)
                        || (meta.is_symlink()
                            && local_file(&root, &dir, &fs::read_link(entry.path())?)),
                    "OpenCode supports only regular files and direct relative links to files in the checkout"
                );
            }
        }
    }
    Ok(())
}

/// The no-network base every harness sandbox starts from (OpenCode, and the
/// research sandbox). No network namespace is shared: bwrap gives the
/// sandbox its own network with only `lo`, so the harness cannot reach the
/// host's loopback (and this daemon's API), the LAN or the internet. Its own
/// user, PID and IPC namespaces, no further user namespaces, no capabilities,
/// the system's read-only program directories and fresh /proc, /dev, /tmp
/// and /run. Callers add their binds, then `--` and the entrypoint.
pub(crate) fn offline() -> Command {
    let mut cmd = process::command(Path::new("/usr/bin/bwrap"), Path::new("/"));
    cmd.args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
    ]);
    for path in [
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/usr/share",
        "/bin",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    cmd.args([
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run",
    ]);
    cmd
}

impl Launch {
    pub(crate) async fn preflight(&self, model: Option<&str>, cwd: &Path) -> Result<()> {
        self.checked(model, cwd).await?;
        Ok(())
    }

    pub(super) async fn checked(&self, model: Option<&str>, cwd: &Path) -> Result<Account> {
        ensure!(model.is_some(), "Choose an OpenCode provider/model");
        let account = self.account(model).await?;
        let root = cwd.canonicalize()?;
        ensure!(
            !self.home.starts_with(&root)
                && !root.starts_with(&self.home)
                && !self.binary.starts_with(&root)
                && !self.forwarder.starts_with(&root),
            "Keep OpenCode profiles and executable separate from the checkout"
        );
        tokio::task::spawn_blocking(move || inspect(root)).await??;
        Ok(account)
    }

    pub(super) fn command(
        &self,
        cwd: &Path,
        scratch: &Path,
        data: &Path,
        job: &Job,
        account: &Account,
        daemon: &lead::Daemon,
    ) -> Result<(Command, Option<crate::research::egress::Lease>)> {
        let model = job
            .model
            .as_deref()
            .context("Choose an OpenCode provider/model")?;
        let ask = job.kind == "ask";
        let token = self.token(account)?;
        let config = scratch.join("opencode.json");
        let shell = job.shell().then_some(job.commands);
        let base = settings(account, model, ask, questions::enabled(job), shell)?;
        let mut generated = base.clone();
        daemon.configure(&mut generated);
        fs::write(&config, serde_json::to_vec(&generated)?)?;
        let written: Value = serde_json::from_slice(&fs::read(&config)?)?;
        ensure!(daemon.confirm(&written, &base), lead::POSTURE);
        // Full access: the web through the egress proxy, for this run only.
        let egress = (shell == Some(crate::commands::Mode::Full))
            .then(|| {
                let socket = crate::research::egress::socket()?;
                let lease = crate::research::egress::lease(
                    crate::auth::LOCAL,
                    job.timeout + std::time::Duration::from_secs(300),
                )?;
                Some((socket, lease))
            })
            .flatten();
        let mut cmd = offline();
        cmd.args(["--tmpfs", "/home/agent", "--ro-bind"])
            .arg(&self.binary)
            .arg("/h/opencode")
            .arg("--ro-bind")
            .arg(&self.forwarder)
            .arg("/h/forward")
            .arg("--bind")
            .arg(&self.socket)
            .arg(forward::SOCKET)
            .arg("--ro-bind")
            .arg(&config)
            .arg("/home/agent/.config/opencode/opencode.json")
            .arg("--bind")
            .arg(data)
            .arg("/data")
            .arg(if ask { "--ro-bind" } else { "--bind" })
            .arg(cwd)
            .arg("/workspace");
        // Hide both the repository administration tree and the linked
        // worktree's pointer file. No Git operations are delegated to ACP.
        if cwd.join(".git").is_dir() {
            cmd.args([
                "--tmpfs",
                "/workspace/.git",
                "--remount-ro",
                "/workspace/.git",
            ]);
        } else {
            let empty = scratch.join("empty");
            fs::write(&empty, "")?;
            cmd.arg("--ro-bind").arg(empty).arg("/workspace/.git");
        }
        let mut ports = vec![proxy::SANDBOX_PORT.to_string()];
        if let Some((socket, _)) = &egress {
            use crate::research::sandbox::{EGRESS_PORT, EGRESS_SOCKET};
            for path in ["/etc/ssl", "/etc/ca-certificates", "/etc/pki"] {
                cmd.args(["--ro-bind-try", path, path]);
            }
            cmd.arg("--bind").arg(socket).arg(EGRESS_SOCKET);
            ports.push(format!("{EGRESS_PORT}={EGRESS_SOCKET}"));
        }
        cmd.args([
            "--chdir",
            "/workspace",
            "--remount-ro",
            "/",
            "--",
            "/h/forward",
            forward::ARG,
        ])
        .args(&ports)
        .args(["--", "/h/opencode", "acp", "--log-level", "error"])
        .env("HOME", "/home/agent")
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_CONFIG_HOME", "/home/agent/.config")
        .env("XDG_DATA_HOME", "/data")
        .env("XDG_STATE_HOME", "/tmp/state")
        .env("XDG_CACHE_HOME", "/tmp/cache")
        .env("XDG_RUNTIME_DIR", "/run")
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env("OPENCODE_DISABLE_LSP_DOWNLOAD", "1")
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
        .env("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1")
        .env("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        // process::command clears the inherited environment. The run token
        // stays off disk, off the command line and out of JSONL; it is
        // revoked when the run ends.
        .env("SF_PROXY_TOKEN", token.as_str());
        if let Some(tools) = daemon.token() {
            // Like the run token: off disk and revoked when the run ends.
            cmd.env(lead::TOKEN_ENV, tools);
        }
        let lease = egress.map(|(_, lease)| {
            let url = crate::research::sandbox::proxy_url(lease.token());
            for key in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
                cmd.env(key, url.as_str());
            }
            // Provider traffic stays on the sandbox loopback, to the key proxy.
            cmd.env("NO_PROXY", "127.0.0.1,localhost")
                .env("no_proxy", "127.0.0.1,localhost");
            lease
        });
        Ok((cmd, lease))
    }
}

/// The provider block points at the forwarder with the run token; the policy
/// allows exactly this provider (hiding OpenCode's own hosted models). The
/// chosen model is always declared by its bare name: OpenCode merges that
/// over its bundled catalog entry and needs it for models missing there.
/// `shell` turns the shell on for editing work in a command mode. OpenCode
/// has no reviewer of its own: Approve for me keeps its built-in asks (a
/// path outside the checkout, a repeated failing call), which the host puts
/// to the person; Full access asks nothing. Either way the shell runs inside
/// this offline sandbox, with the key proxy as the only way out.
pub(super) fn settings(
    account: &Account,
    model: &str,
    ask: bool,
    interactive: bool,
    shell: Option<crate::commands::Mode>,
) -> Result<Value> {
    let (provider, name) = model
        .split_once('/')
        .context("Choose an OpenCode provider/model")?;
    ensure!(provider == account.id, "Choose an OpenCode provider/model");
    let mut permissions = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    for tool in ["read", "glob", "grep"] {
        permissions.push(json!({"action":tool,"resource":"*","effect":"allow"}));
    }
    if interactive {
        permissions.push(json!({"action":"question","resource":"*","effect":"allow"}));
    }
    if let Some(mode) = shell.filter(|_| !ask) {
        let asks = if mode == crate::commands::Mode::Approve {
            "ask"
        } else {
            "allow"
        };
        permissions.push(json!({"action":"shell","resource":"*","effect":"allow"}));
        for action in ["external_directory", "doom_loop"] {
            permissions.push(json!({"action":action,"resource":"*","effect":asks}));
        }
    }
    if !ask {
        permissions.push(json!({"action":"edit","resource":"*","effect":"allow"}));
        for file in [
            "opencode.json*",
            ".opencode*",
            ".git",
            ".git/*",
            "*/.opencode*",
            "*/opencode.json*",
            "*/.git",
            "*/.git/*",
        ] {
            permissions.push(json!({"action":"edit","resource":file,"effect":"deny"}));
        }
    }
    let mut block = json!({
        "settings":{
            "apiKey":"{env:SF_PROXY_TOKEN}",
            "baseURL":format!("http://{}/{}", proxy::AUTHORITY, account.id),
        },
        "models":{(name):{"name":name}},
    });
    if account.kind == "openai-compatible" {
        let package = providers::find(account.kind)
            .and_then(|p| p.ai.as_ref()?.package)
            .context("Choose an OpenCode provider/model")?;
        block["name"] = json!(account.id);
        block["package"] = json!(package);
    }
    Ok(json!({
        "model":model, "providers":{(&account.id):block},
        "policies":[
            {"action":"provider.use","resource":"*","effect":"deny"},
            {"action":"provider.use","resource":account.id,"effect":"allow"},
        ],
        "permissions":permissions,
        "agents":{"title":{"disabled":true},"summary":{"disabled":true}},
        "lsp":false, "formatter":false, "update":"disable"
    }))
}

#[test]
fn generated_config_holds_only_the_run_token_reference() -> Result<()> {
    let account = |kind: &'static str, id: &str| Account {
        kind,
        id: id.into(),
        alias: (kind == "openai-compatible").then(|| id.into()),
        upstream: "https://upstream.example.test/v1".into(),
        models: vec!["m-1".into()],
    };
    for (kind, id) in [
        ("openai", "openai"),
        ("anthropic", "anthropic"),
        ("deepseek", "deepseek"),
        ("ollama-cloud", "ollama-cloud"),
        ("openai-compatible", "demo"),
    ] {
        let cfg = settings(&account(kind, id), &format!("{id}/m-1"), false, true, None)?;
        let block = &cfg["providers"][id];
        assert_eq!(block["settings"]["apiKey"], "{env:SF_PROXY_TOKEN}");
        assert_eq!(
            block["settings"]["baseURL"],
            format!("http://127.0.0.1:4319/{id}")
        );
        assert_eq!(block["models"], json!({"m-1":{"name":"m-1"}}));
        assert_eq!(
            block.get("package").is_some(),
            kind == "openai-compatible",
            "{kind}"
        );
        assert_eq!(cfg["policies"][1]["resource"], id);
        assert_eq!(cfg["providers"].as_object().unwrap().len(), 1);
        let text = cfg.to_string();
        assert!(!text.contains("upstream.example") && !text.contains("SF_OPENCODE_KEY"));
    }
    assert!(settings(&account("openai", "openai"), "demo/m-1", true, false, None).is_err());
    // The shell per mode, and never on an Ask.
    use crate::commands::Mode;
    let rules = |ask, shell| {
        let cfg = settings(
            &account("openai", "openai"),
            "openai/m-1",
            ask,
            false,
            shell,
        )
        .unwrap();
        cfg["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| format!("{}:{}:{}", r["action"], r["resource"], r["effect"]).replace('"', ""))
            .collect::<Vec<_>>()
    };
    assert!(rules(false, None).iter().all(|r| !r.starts_with("shell")));
    assert!(
        rules(true, Some(Mode::Full))
            .iter()
            .all(|r| !r.starts_with("shell"))
    );
    let approve = rules(false, Some(Mode::Approve));
    for rule in [
        "shell:*:allow",
        "external_directory:*:ask",
        "doom_loop:*:ask",
    ] {
        assert!(approve.contains(&rule.to_owned()), "{rule}");
    }
    let full = rules(false, Some(Mode::Full));
    for rule in [
        "shell:*:allow",
        "external_directory:*:allow",
        "doom_loop:*:allow",
    ] {
        assert!(full.contains(&rule.to_owned()), "{rule}");
    }
    assert!(
        full.iter()
            .all(|r| !r.ends_with(":ask") && !r.starts_with("execute"))
    );
    Ok(())
}

#[test]
fn checkout_links_stay_inside_and_do_not_expose_metadata() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("checkout");
    fs::create_dir_all(root.join(".git"))?;
    fs::create_dir_all(root.join("bin"))?;
    fs::write(root.join("app"), "example")?;
    fs::write(root.join(".git/config"), "private")?;
    fs::write(tmp.path().join("sibling"), "private")?;
    symlink("../app", root.join("bin/shim"))?;
    // Project settings are left in place and never loaded.
    fs::write(root.join("opencode.json"), "{}")?;
    fs::create_dir_all(root.join(".opencode/plugins"))?;
    inspect(root.clone())?;
    fs::create_dir_all(root.join("vendor/.git"))?;
    assert!(inspect(root.clone()).is_err());
    fs::remove_dir_all(root.join("vendor"))?;
    for target in [
        "../sibling",
        "/data/account.json",
        "bin",
        "bin/shim",
        ".git/config",
        "missing",
    ] {
        let link = root.join("test");
        symlink(target, &link)?;
        assert!(inspect(root.clone()).is_err());
        fs::remove_file(link)?;
    }
    fs::hard_link(tmp.path().join("sibling"), root.join("hard"))?;
    assert!(inspect(root).is_err());
    Ok(())
}
