//! ACP has no isolated workspace capability. The CLI sees only one checkout,
//! a generated read-only config, and its own session's private data directory.
//! It has no network of its own: the only way out is the forwarder (this
//! daemon's own executable as the sandbox entrypoint) on the sandbox
//! loopback, which carries bytes to the vault key proxy's socket. OpenCode
//! holds a run token, never a provider key.
//!
//! An Ask mounts the checkout read-only, with its Git history readable
//! (`history`). Editing work sees no Git metadata. A review mounts only the
//! folder the host made for it: what it judges read-only, its own copy to run
//! things in writable, and the project's objects for that copy's history. The
//! review of a Dependabot PR has file tools and no shell or web. A turn that
//! needs no files gets an empty folder and no file tools.
//!
//! An Ask, a review and Full access add the web for the shell: a second forwarded port to the
//! egress proxy (`research::egress`), with `HTTPS_PROXY` set to it and a
//! lease for this run. That proxy carries HTTPS (and plain HTTP on port 80)
//! to public addresses only and refuses loopback, private and tailnet ones,
//! so the server's own ports and the key proxy's upstream stay out of reach;
//! provider calls still go to the key proxy on the sandbox loopback.
use super::{Launch, forward, lead};
use crate::{
    questions,
    runner::{Job, WORK, process},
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
                    "OpenCode cannot work here: the project's .git is not a file or folder"
                );
                continue;
            }
            // The mount hides only the checkout's own Git metadata. A nested
            // repository's would stay readable and writable: its remotes can
            // hold a sign-in, its hooks run on the host.
            ensure!(
                !name.eq_ignore_ascii_case(".git"),
                "OpenCode cannot work here: the project contains another Git repository"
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
                    "OpenCode cannot work here: the project has a link or special file it must not follow"
                );
            }
        }
    }
    Ok(())
}

/// Whether OpenCode can work in this checkout.
pub(crate) async fn fits(checkout: &Path) -> bool {
    let root = checkout.to_owned();
    matches!(
        tokio::task::spawn_blocking(move || inspect(root)).await,
        Ok(Ok(()))
    )
}

/// The Git directory of a registered checkout, following a worktree's own
/// pointer. The checkout's pointer file is writable by editing work, so it
/// counts only when it leads into the registered repository.
fn git_dirs(cwd: &Path, repo: &Path) -> Option<(PathBuf, PathBuf)> {
    let open = |root: &Path| -> Option<(PathBuf, PathBuf)> {
        let entry = root.join(".git");
        let meta = entry.symlink_metadata().ok()?;
        if meta.is_dir() {
            let dir = entry.canonicalize().ok()?;
            return Some((dir.clone(), dir));
        }
        let text = meta.is_file().then(|| fs::read_to_string(&entry).ok())??;
        let own = root.join(text.strip_prefix("gitdir:")?.trim());
        let own = own.canonicalize().ok()?;
        let common = fs::read_to_string(own.join("commondir")).ok()?;
        let common = own.join(common.trim()).canonicalize().ok()?;
        Some((own, common))
    };
    let (own, common) = open(cwd)?;
    let (_, registered) = open(repo)?;
    (common == registered && (own == common || own.parent()? == common.join("worktrees")))
        .then_some((own, common))
}

/// Let an Ask read the checkout's history: the repository's own Git folder,
/// read-only, with a configuration that keeps only its format. Remote
/// addresses (which can carry a sign-in), hooks, helpers and submodule
/// folders stay out. False when there is no Git folder it may read.
fn history(cmd: &mut Command, cwd: &Path, repo: &Path, scratch: &Path) -> Result<bool> {
    const KEEP: &str = "^(core\\.(repositoryformatversion|bare|filemode|ignorecase|symlinks|precomposeunicode)|extensions\\.(objectformat|compatobjectformat|refstorage))$";
    let Some((own, common)) = git_dirs(cwd, repo) else {
        return Ok(false);
    };
    let out = std::process::Command::new("git")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["config", "--file"])
        .arg(common.join("config"))
        .args(["--get-regexp", KEEP])
        .output()?;
    if !out.status.success() {
        return Ok(false);
    }
    let mut text = String::new();
    for line in String::from_utf8(out.stdout)?.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, "true"));
        let (section, name) = key.split_once('.').context("Invalid Git setting")?;
        ensure!(
            value.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Invalid Git setting"
        );
        text.push_str(&format!("[{section}]\n\t{name} = {value}\n"));
    }
    let config = scratch.join("git-config");
    fs::write(&config, text)?;
    // A linked worktree's pointer names the real path; a plain checkout has
    // the folder inside the workspace.
    let inside = if own == common {
        PathBuf::from("/workspace/.git")
    } else {
        cmd.arg("--ro-bind").arg(&common).arg(&common);
        common.clone()
    };
    cmd.arg("--ro-bind").arg(config).arg(inside.join("config"));
    if common.join("modules").is_dir() {
        cmd.arg("--tmpfs").arg(inside.join("modules"));
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    Ok(true)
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

/// OpenCode's own folders inside the sandbox, and everything it would fetch
/// or pick up by itself turned off.
pub(super) fn environment(cmd: &mut Command) {
    cmd.env("HOME", "/home/agent")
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
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1");
}

impl Launch {
    pub(crate) async fn preflight(&self, model: Option<&str>, cwd: &Path) -> Result<()> {
        self.checked(model, cwd, cwd).await?;
        Ok(())
    }

    /// `code` is the project's part of `cwd`: all of it, or a review's copy.
    pub(super) async fn checked(
        &self,
        model: Option<&str>,
        cwd: &Path,
        code: &Path,
    ) -> Result<Account> {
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
        let code = code.canonicalize()?;
        tokio::task::spawn_blocking(move || inspect(code)).await??;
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
        let files = Files::of(job);
        let review = job.kind == "review" && job.shell();
        let token = self.token(account)?;
        let config = scratch.join("opencode.json");
        let shell = job.shell().then_some(job.commands);
        let base = settings(account, model, files, questions::enabled(job), shell)?;
        let mut generated = base.clone();
        daemon.configure(&mut generated);
        fs::write(&config, serde_json::to_vec(&generated)?)?;
        let written: Value = serde_json::from_slice(&fs::read(&config)?)?;
        ensure!(daemon.confirm(&written, &base), lead::POSTURE);
        // The web through the egress proxy, for this run only.
        let egress = (job.investigates() || shell == Some(crate::commands::Mode::Full))
            .then(|| {
                let socket = crate::research::egress::socket()?;
                let lease = crate::research::egress::lease(crate::runner::lease_time(job.timeout))?;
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
            .arg(if files == Files::Edit || review {
                "--bind"
            } else {
                "--ro-bind"
            })
            .arg(cwd)
            .arg("/workspace");
        if let Some(folder) = process::handout(job) {
            if process::aside(job).is_some() {
                let shelf = folder.parent().context("Missing output folder")?;
                cmd.arg("--bind").arg(shelf).arg(crate::full::ASIDE);
            } else {
                let tree = job.worktree.canonicalize()?;
                let inside = Path::new("/workspace").join(folder.strip_prefix(tree)?);
                cmd.arg("--bind").arg(&folder).arg(inside);
            }
        }
        // Otherwise hide both the repository administration tree and the
        // linked worktree's pointer file.
        if review {
            for path in process::supplied(cwd)? {
                let name = path.file_name().context("Invalid review folder")?;
                let inside = Path::new("/workspace").join(name);
                cmd.arg("--ro-bind").arg(&path).arg(inside);
            }
            let shared = cwd.join(WORK).join(".git/objects/info/alternates");
            let objects = PathBuf::from(fs::read_to_string(shared)?.trim_end());
            cmd.arg("--ro-bind").arg(&objects).arg(&objects);
        } else if job.isolated() {
            // The host made this folder: it holds no Git metadata to hide.
        } else if job.investigates() && history(&mut cmd, cwd, &job.repo, scratch)? {
        } else if cwd.join(".git").is_dir() {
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
        if job.shell() {
            // What the host's own check of this project sees too.
            for path in [
                "/usr/include",
                "/usr/libexec",
                "/usr/local",
                "/etc/alternatives",
            ] {
                cmd.args(["--ro-bind-try", path, path]);
            }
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
        // process::command clears the inherited environment. The run token
        // stays off disk, off the command line and out of JSONL; it is
        // revoked when the run ends.
        .env("SF_PROXY_TOKEN", token.as_str());
        environment(&mut cmd);
        if job.shell() {
            cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        }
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

/// What a turn may do with files.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Files {
    Edit,
    /// An Ask or a review: no edit tools, and what it looks at is mounted
    /// read-only.
    Read,
    /// A turn whose whole input is its prompt.
    None,
}

impl Files {
    pub(super) fn of(job: &Job) -> Self {
        match job.kind.as_str() {
            _ if job.snapshot() => Self::None,
            "ask" | "review" => Self::Read,
            _ => Self::Edit,
        }
    }
}

/// The provider block points at the forwarder with the run token; the policy
/// allows exactly this provider (hiding OpenCode's own hosted models). The
/// chosen model is always declared by its bare name: OpenCode merges that
/// over its bundled catalog entry and needs it for models missing there.
/// `shell` turns the shell on in a command mode. OpenCode
/// has no reviewer of its own: Approve for me keeps its built-in asks (a
/// path outside the checkout, a repeated failing call), which the host puts
/// to the person; Full access asks nothing. Either way the shell runs inside
/// this sandbox.
pub(super) fn settings(
    account: &Account,
    model: &str,
    files: Files,
    interactive: bool,
    shell: Option<crate::commands::Mode>,
) -> Result<Value> {
    let (provider, name) = model
        .split_once('/')
        .context("Choose an OpenCode provider/model")?;
    ensure!(provider == account.id, "Choose an OpenCode provider/model");
    let mut permissions = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    if files != Files::None {
        for tool in ["read", "glob", "grep"] {
            permissions.push(json!({"action":tool,"resource":"*","effect":"allow"}));
        }
    }
    if interactive {
        permissions.push(json!({"action":"question","resource":"*","effect":"allow"}));
    }
    if let Some(mode) = shell {
        let asks = if mode == crate::commands::Mode::Approve {
            "ask"
        } else {
            "allow"
        };
        permissions.push(json!({"action":"shell","resource":"*","effect":"allow"}));
        for action in ["external_directory", "doom_loop"] {
            permissions.push(json!({"action":action,"resource":"*","effect":asks}));
        }
        // The sandbox's own temporary folder is no other project's.
        permissions
            .push(json!({"action":"external_directory","resource":"/tmp/*","effect":"allow"}));
    }
    if files == Files::Edit {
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
        refused: false,
    };
    for (kind, id) in [
        ("openai", "openai"),
        ("anthropic", "anthropic"),
        ("deepseek", "deepseek"),
        ("ollama-cloud", "ollama-cloud"),
        ("openai-compatible", "demo"),
    ] {
        let cfg = settings(
            &account(kind, id),
            &format!("{id}/m-1"),
            Files::Edit,
            true,
            None,
        )?;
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
    assert!(
        settings(
            &account("openai", "openai"),
            "demo/m-1",
            Files::Read,
            false,
            None
        )
        .is_err()
    );
    // The shell per mode; an Ask or a review has it without edits.
    use crate::commands::Mode;
    let rules = |files, shell| {
        let cfg = settings(
            &account("openai", "openai"),
            "openai/m-1",
            files,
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
    assert!(
        rules(Files::Edit, None)
            .iter()
            .all(|r| !r.starts_with("shell"))
    );
    // A Dependabot PR's review reads, a turn on its prompt alone has no tools
    // of its own.
    let read = ["*:*:deny", "read:*:allow", "glob:*:allow", "grep:*:allow"];
    assert_eq!(rules(Files::Read, None), read);
    assert_eq!(rules(Files::None, None), read[..1]);
    for mode in [Mode::Approve, Mode::Full] {
        let ask = rules(Files::Read, Some(mode));
        assert!(ask.contains(&"shell:*:allow".to_owned()));
        assert!(ask.iter().all(|r| !r.starts_with("edit")));
    }
    let approve = rules(Files::Edit, Some(Mode::Approve));
    for rule in [
        "shell:*:allow",
        "external_directory:*:ask",
        "doom_loop:*:ask",
    ] {
        assert!(approve.contains(&rule.to_owned()), "{rule}");
    }
    let full = rules(Files::Edit, Some(Mode::Full));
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
fn an_ask_reads_only_the_registered_repositorys_history() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let git = |cwd: &Path, args: &[&str]| {
        let done = std::process::Command::new("git")
            .current_dir(cwd)
            .args(["-c", "user.name=t", "-c", "user.email=tester@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}");
    };
    for name in ["repo", "other"] {
        fs::create_dir(root.join(name))?;
        git(&root.join(name), &["init", "-q"]);
        git(
            &root.join(name),
            &["commit", "-q", "--allow-empty", "-m", "one"],
        );
    }
    let repo = root.join("repo");
    git(
        &repo,
        &["remote", "add", "origin", "https://private.example/x"],
    );
    git(&repo, &["worktree", "add", "-q", "../tree"]);
    let tree = root.join("tree");
    assert_eq!(git_dirs(&tree, &repo).unwrap().1, repo.join(".git"));
    let mut cmd = Command::new("true");
    assert!(history(&mut cmd, &tree, &repo, &root)?);
    let config = fs::read_to_string(root.join("git-config"))?;
    assert!(config.contains("repositoryformatversion = 0"), "{config}");
    assert!(!config.contains("remote") && !config.contains("private"));
    // A rewritten pointer cannot expose another folder.
    let other = root.join("other/.git");
    fs::write(tree.join(".git"), format!("gitdir: {}", other.display()))?;
    assert!(git_dirs(&tree, &repo).is_none());
    assert!(!history(&mut cmd, &tree, &repo, &root)?);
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
