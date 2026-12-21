//! ACP has no isolated workspace capability. The CLI sees only one checkout,
//! a generated read-only config, and its own session's private data directory.
use super::{Launch, profile::Account};
use crate::{
    questions,
    runner::{Job, process},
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
            ensure!(
                !matches!(
                    name.to_ascii_lowercase().to_str(),
                    Some(
                        "opencode.json"
                            | "opencode.jsonc"
                            | ".opencode.json"
                            | ".opencode.jsonc"
                            | ".opencode"
                            | ".git"
                    )
                ),
                "OpenCode requires a checkout without project OpenCode settings, .opencode or nested Git repositories"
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

impl Launch {
    pub(crate) async fn preflight(&self, model: Option<&str>, cwd: &Path) -> Result<()> {
        self.checked(model, cwd).await?;
        Ok(())
    }

    pub(super) async fn checked(&self, model: Option<&str>, cwd: &Path) -> Result<Account> {
        ensure!(model.is_some(), "Choose an OpenCode provider/model");
        let account = self.account(model)?;
        let root = cwd.canonicalize()?;
        ensure!(
            !self.home.starts_with(&root)
                && !root.starts_with(&self.home)
                && !self.binary.starts_with(&root),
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
        model: &str,
        job: &Job,
        account: Account,
    ) -> Result<Command> {
        let ask = job.kind == "ask";
        let config = scratch.join("opencode.json");
        fs::write(
            &config,
            serde_json::to_vec(&settings(&account, model, ask, questions::enabled(job))?)?,
        )?;
        let mut cmd = process::command(Path::new("/usr/bin/bwrap"), Path::new("/"));
        // External connectivity is needed by the manually selected API. The
        // installed-CLI acceptance suite nests this inside an offline namespace.
        cmd.args([
            "--unshare-all",
            "--share-net",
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
            "/etc/resolv.conf",
            "/etc/ssl/certs",
            "/etc/ca-certificates",
        ] {
            cmd.args(["--ro-bind-try", path, path]);
        }
        cmd.args([
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/run",
            "--tmpfs",
            "/home/agent",
            "--ro-bind",
        ])
        .arg(&self.binary)
        .arg("/h/opencode")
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
        cmd.args([
            "--chdir",
            "/workspace",
            "--remount-ro",
            "/",
            "--",
            "/h/opencode",
            "acp",
            "--log-level",
            "error",
        ])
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
        // process::command clears the inherited environment. Keep the
        // profile key off disk, off the command line and out of JSONL.
        .env("SF_OPENCODE_KEY", account.api_key);
        Ok(cmd)
    }
}

fn settings(account: &Account, model: &str, ask: bool, interactive: bool) -> Result<Value> {
    let (_, name) = model
        .split_once('/')
        .context("Choose an OpenCode provider/model")?;
    let mut permissions = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    for tool in ["read", "glob", "grep"] {
        permissions.push(json!({"action":tool,"resource":"*","effect":"allow"}));
    }
    if interactive {
        permissions.push(json!({"action":"question","resource":"*","effect":"allow"}));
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
    Ok(json!({
        "model":model, "providers":{(&account.provider):{
            "name":account.provider,"env":["SF_OPENCODE_KEY"],
            "package":"@opencode/ai/providers/openai-compatible",
            "settings":{"baseURL":account.base_url},"models":{(name):{"name":name}}
        }},
        "permissions":permissions,
        "agents":{"title":{"disabled":true},"summary":{"disabled":true}},
        "lsp":false, "formatter":false, "update":"disable"
    }))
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
    inspect(root.clone())?;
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
