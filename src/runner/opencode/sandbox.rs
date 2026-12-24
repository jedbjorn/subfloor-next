//! Where OpenCode runs. A turn with a shell runs as Claude Code and Codex do:
//! on this computer, in its real checkout, with the network, under the same
//! credential mask (`confine`). Hidden besides: Claude Code's and Codex's own
//! sign-ins, which OpenCode never needs. OpenCode has no file limits of its
//! own, so the mounts are the limits: an Ask or a review sees the computer
//! read-only, a Build in Approve for me writes only its checkout (not its Git
//! data) and its temporary folder, and Full access writes as the person does.
//!
//! A turn without a shell (a Dependabot PR, or one whose whole input is its
//! prompt) gets an empty system with its folder in it and no network.
//!
//! OpenCode holds a run token, never a provider key. The forwarder (this
//! daemon's own executable, OpenCode's parent) listens on a free loopback
//! port and carries bytes to the vault key proxy's socket.
use super::{Launch, forward, lead};
use crate::{
    commands::Mode,
    questions,
    runner::{Job, confine, process},
    vault::{accounts::Account, providers},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;

/// The key proxy as the generated config names it; the forwarder sets it.
pub(super) const PROXY: &str = "{env:SF_PROXY_URL}";

/// The shell OpenCode starts for the model: the person's own environment
/// again, without OpenCode's private folders and this run's tokens.
const SHELL: &str = "#!/bin/bash
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME \\
  SF_PROXY_TOKEN SF_PROXY_URL SF_TOOLS_TOKEN \"${!OPENCODE_@}\"
exec /bin/bash \"$@\"
";

/// The no-network base of a turn without a shell and of the research sandbox.
/// bwrap gives it a network of its own with only `lo`, so the harness cannot
/// reach the host's loopback (and this daemon's API), the LAN or the
/// internet. Its own user, PID and IPC namespaces, no further user
/// namespaces, no capabilities, the system's read-only program directories
/// and fresh /proc, /dev, /tmp and /run. Callers add their binds, then `--`
/// and the entrypoint.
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

/// Everything OpenCode would fetch or pick up by itself, turned off.
pub(super) const QUIET: [(&str, &str); 7] = [
    ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
    ("OPENCODE_DISABLE_MODELS_FETCH", "1"),
    ("OPENCODE_DISABLE_LSP_DOWNLOAD", "1"),
    ("OPENCODE_DISABLE_PROJECT_CONFIG", "1"),
    ("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1"),
    ("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE", "1"),
];

/// The folders of one turn.
pub(super) struct Room<'a> {
    pub cwd: &'a Path,
    /// This turn's own, gone after it.
    pub scratch: &'a Path,
    /// The chat's folder below the hidden profiles. None when nothing of the
    /// session is kept.
    pub chat: Option<&'a Path>,
    /// Where OpenCode keeps the session.
    pub data: &'a Path,
}

impl Room<'_> {
    pub(super) fn runtime(&self) -> PathBuf {
        self.scratch.join("runtime")
    }

    pub(super) fn temp(&self) -> PathBuf {
        self.scratch.join("tmp")
    }

    /// What steers OpenCode: its config and the shell it starts.
    fn setup(&self) -> PathBuf {
        self.scratch.join("setup")
    }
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
        Ok(account)
    }

    /// The forwarder with OpenCode as its child, ready for OpenCode's own
    /// arguments.
    pub(super) fn command(
        &self,
        room: &Room,
        job: &Job,
        account: &Account,
        daemon: &lead::Daemon,
    ) -> Result<Command> {
        let model = job
            .model
            .as_deref()
            .context("Choose an OpenCode provider/model")?;
        let shell = job.shell().then_some(job.commands);
        let mut base = settings(
            account,
            model,
            Files::of(job),
            questions::enabled(job),
            shell,
        )?;
        if job.shell() {
            let program = room.setup().join("bash");
            fs::create_dir_all(room.setup())?;
            fs::write(&program, SHELL)?;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
            base["shell"] = json!(program);
        }
        if let Some(rules) = job.system() {
            let file = room.setup().join("project-rules.md");
            fs::create_dir_all(room.setup())?;
            fs::write(&file, rules)?;
            base["instructions"] = json!([file]);
        }
        let mut generated = base.clone();
        daemon.configure(&mut generated);
        ensure!(
            daemon.confirm(&write(room, &generated)?, &base),
            lead::POSTURE
        );
        let cmd = if job.shell() {
            self.host(room, job)?
        } else {
            self.closed(room, Files::of(job))?
        };
        let mut cmd = self.started(cmd, room, account)?;
        if let Some(tools) = daemon.token() {
            // Like the run token: off disk and revoked when the run ends.
            cmd.env(lead::TOKEN_ENV, tools);
        }
        Ok(cmd)
    }

    /// OpenCode on a saved session without tools, files or network.
    pub(super) fn bare(&self, room: &Room, model: &str, account: &Account) -> Result<Command> {
        write(room, &settings(account, model, Files::None, false, None)?)?;
        self.started(self.closed(room, Files::None)?, room, account)
    }

    /// `cmd` starts the forwarder: make OpenCode its child.
    fn started(&self, mut cmd: Command, room: &Room, account: &Account) -> Result<Command> {
        for dir in [room.runtime(), room.temp(), room.scratch.join("home")] {
            fs::create_dir_all(dir)?;
        }
        cmd.arg("--")
            .arg(&self.binary)
            // The run token stays off disk, off the command line and out of
            // JSONL; it is revoked when the run ends.
            .env("SF_PROXY_TOKEN", self.token(account)?.as_str())
            .env("XDG_CONFIG_HOME", room.setup().join("config"))
            .env("XDG_DATA_HOME", room.data)
            .env("XDG_STATE_HOME", room.scratch.join("state"))
            .env("XDG_CACHE_HOME", room.scratch.join("cache"))
            .env("XDG_RUNTIME_DIR", room.runtime())
            .env("TMPDIR", room.temp())
            .envs(QUIET);
        Ok(cmd)
    }

    /// On this computer, under the credential mask.
    fn host(&self, room: &Room, job: &Job) -> Result<Command> {
        let cwd = room.cwd;
        let view = self.view(room, job)?;
        let mut cmd = process::provider(Path::new(confine::BWRAP), cwd, "HOME", None)?;
        cmd.args(confine::wrap(
            cwd,
            room.chat,
            view.as_ref(),
            confine::cli_sign_ins("HOME", None),
        ))
        .arg(&self.forwarder)
        .arg(forward::ARG)
        .arg(format!("0={}", self.socket.display()));
        confine::no_ssh(&mut cmd);
        if self.member {
            // Never the server owner's home.
            let home = room.chat.unwrap_or(room.scratch).join("home");
            fs::create_dir_all(&home)?;
            cmd.env("HOME", home);
        }
        if view.is_some() {
            process::caches(&mut cmd, room.scratch);
            if job.investigates() {
                cmd.env("GIT_OPTIONAL_LOCKS", "0");
            }
        }
        Ok(cmd)
    }

    /// The read-only host and what this turn may write there; None with Full
    /// access.
    fn view(&self, room: &Room, job: &Job) -> Result<Option<confine::ReadOnly>> {
        let closing = job.closing.is_some();
        if !job.investigates() && job.commands == Mode::Full && !closing {
            return Ok(None);
        }
        let mut view = process::read_only(job, room.cwd, &[&self.binary, &self.forwarder]);
        view.writable
            .extend([room.scratch.to_owned(), room.data.to_owned()]);
        view.fixed.push(room.setup());
        process::hand_out(job, &mut view);
        if closing {
            // Nothing but its own scratch.
        } else if !job.investigates() {
            view.writable.push(room.cwd.to_owned());
            view.fixed.push(room.cwd.join(".git"));
        } else if job.kind == "review" {
            view.writable.push(room.cwd.to_owned());
            view.fixed.extend(process::supplied(room.cwd)?);
        }
        Ok(Some(view))
    }

    /// An empty system with the turn's folder in it and no network.
    fn closed(&self, room: &Room, files: Files) -> Result<Command> {
        let cwd = room.cwd;
        let mut cmd = offline();
        let mut bind = |how: &str, path: &Path| {
            cmd.arg(how).arg(path).arg(path);
        };
        bind("--ro-bind", &self.binary);
        bind("--ro-bind", &self.forwarder);
        bind("--bind", room.scratch);
        bind("--ro-bind", &room.setup());
        bind("--bind", room.data);
        bind(
            if files == Files::Edit {
                "--bind"
            } else {
                "--ro-bind"
            },
            cwd,
        );
        let git = cwd.join(".git");
        if git.is_dir() {
            cmd.arg("--tmpfs").arg(&git).arg("--remount-ro").arg(&git);
        } else if git.exists() {
            let empty = room.scratch.join("empty");
            fs::write(&empty, "")?;
            cmd.arg("--ro-bind").arg(empty).arg(&git);
        }
        cmd.arg("--bind")
            .arg(&self.socket)
            .arg(forward::SOCKET)
            .arg("--chdir")
            .arg(cwd)
            .args(["--remount-ro", "/", "--"])
            .arg(&self.forwarder)
            .args([forward::ARG, "0"])
            .env("HOME", room.scratch.join("home"))
            .env("PATH", "/usr/bin:/bin");
        Ok(cmd)
    }
}

/// Write OpenCode's config and read it back.
fn write(room: &Room, config: &Value) -> Result<Value> {
    let folder = room.setup().join("config/opencode");
    fs::create_dir_all(&folder)?;
    let file = folder.join("opencode.json");
    fs::write(&file, serde_json::to_vec(config)?)?;
    Ok(serde_json::from_slice(&fs::read(&file)?)?)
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
/// `shell` turns the shell, the web and OpenCode's own sub-agents on; a
/// sub-agent works under the same rules in the same process. OpenCode has no
/// reviewer of its own: Approve for me keeps its ask about a repeated failing
/// call, which the host puts to the person; the mounts are the file limits.
pub(super) fn settings(
    account: &Account,
    model: &str,
    files: Files,
    interactive: bool,
    shell: Option<Mode>,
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
        for action in [
            "shell",
            "external_directory",
            "webfetch",
            "websearch",
            "subagent",
        ] {
            permissions.push(json!({"action":action,"resource":"*","effect":"allow"}));
        }
        let asks = if mode == Mode::Approve {
            "ask"
        } else {
            "allow"
        };
        permissions.push(json!({"action":"doom_loop","resource":"*","effect":asks}));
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
            "baseURL":format!("{PROXY}/{}", account.id),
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
    let mut config = json!({
        "model":model, "providers":{(&account.id):block},
        "policies":[
            {"action":"provider.use","resource":"*","effect":"deny"},
            {"action":"provider.use","resource":account.id,"effect":"allow"},
        ],
        "permissions":permissions,
        "agents":{"title":{"disabled":true},"summary":{"disabled":true}},
        "lsp":false, "formatter":false, "update":"disable"
    });
    if shell.is_some() {
        // The search OpenCode can use without a key of its own.
        config["websearch"] = json!({"provider":"exa"});
    }
    Ok(config)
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
            format!("{{env:SF_PROXY_URL}}/{id}")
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
    let full = rules(Files::Edit, Some(Mode::Full));
    for action in [
        "shell",
        "external_directory",
        "webfetch",
        "websearch",
        "subagent",
    ] {
        for rules in [&approve, &full] {
            assert!(rules.contains(&format!("{action}:*:allow")), "{action}");
        }
    }
    assert!(approve.contains(&"doom_loop:*:ask".to_owned()));
    assert!(full.contains(&"doom_loop:*:allow".to_owned()));
    assert!(
        full.iter()
            .all(|r| !r.ends_with(":ask") && !r.starts_with("execute"))
    );
    Ok(())
}
