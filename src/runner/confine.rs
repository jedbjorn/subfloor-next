//! The mask every model-driven harness CLI starts in. Claude Code and Codex
//! run as the server's own user and their shells may read any host file, so
//! the harness process and everything it starts see the host as it is,
//! except: no other process (a private PID namespace and /proc), and none of
//! the server owner's credentials. Hidden are the `gh` configuration
//! directories, the session runtime directory (keyring and session bus), the
//! vault key file and its kept copies, the database socket directory, every
//! other member's provider profile, and the owner's high-risk credential
//! stores: GPG keys, the password store, cloud CLI sign-ins (AWS, Azure,
//! gcloud, Kubernetes), OpenCode's own keys, and the files that hold
//! passwords or publish rights (`.netrc`, `.git-credentials`, `.pypirc`,
//! `.pgpass`). Hidden too is what would let a run act as the owner in the app
//! (`auth::local`): the owner token's folder, the desktop client's data and
//! the usual browser profiles, whose cookies are the owner's sign-in, those
//! folders and the database socket of every other Subfloor server of this
//! account (a trial), and tailscaled's control socket, through which a run
//! could have tailscaled connect to the Serve proxy port for it. Browsers
//! see an empty, writable profile folder, so a run can still start its own.
//! `~/.npmrc` and `~/.docker` stay visible on purpose: builds
//! need them and they usually hold a read-only registry token, which a
//! model can then read.
//!
//! SSH stays usable without its keys being readable: `~/.ssh` is shown
//! read-only (config, known_hosts and public keys are not secrets), each
//! private key file found there at launch reads as empty, and the owner's
//! runs get the server account's SSH agent socket (`SSH_AUTH_SOCK`) bound
//! back in, so SSH can sign with keys the agent holds but no process in
//! the mask can read. A key file added to `~/.ssh` while a turn runs is
//! visible to that turn only; the next launch hides it. Collaborators' runs
//! get no agent socket. Plain `ssh` to a tailnet machine works, Tailscale
//! SSH included; the `tailscale` command does not reach its daemon.
//!
//! Both command modes keep this mask: Full access means no harness
//! approvals or sandbox, never these paths. OpenCode and research sandboxes
//! start from an empty root instead and never see these paths.
//!
//! An Ask turn (`ReadOnly`) sees the same host with every file read-only,
//! whatever its harness or command mode: only a `/tmp` of its own, its
//! private scratch and the harness's data stay writable. The system's
//! container sockets are hidden there too (the account's own are under the
//! hidden runtime folder), since a container could write what it cannot.
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
use tokio::sync::OnceCell;

pub(crate) const BWRAP: &str = "/usr/bin/bwrap";
pub(crate) const UNAVAILABLE: &str =
    "Cannot start the harness sandbox. Check Bubblewrap and Linux user namespace support.";

/// What to hide for one launch, computed fresh each time so a later `gh`
/// sign-in or a new key file is covered too.
#[derive(Debug, Default, PartialEq)]
struct Masks {
    dirs: Vec<PathBuf>,
    /// Hidden the same way but writable: browser profile folders.
    empty: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// A member's own profile, bound back over the hidden profiles directory.
    own: Option<PathBuf>,
    /// Shown read-only (`~/.ssh`); private key files inside are in `files`.
    read_only: Vec<PathBuf>,
    /// The SSH agent socket, bound back after the hidden directories.
    sockets: Vec<PathBuf>,
}

/// The host seen by an Ask turn: nothing in the project can be written.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ReadOnly {
    /// Checkouts, state and the harness itself, wherever they live.
    pub keep: Vec<PathBuf>,
    /// The harness's own data and this turn's scratch.
    pub writable: Vec<PathBuf>,
    /// The harness's settings, instructions and extensions inside its data:
    /// they would outlive the turn and steer later sessions.
    pub settings: Vec<PathBuf>,
    /// `(copy, path)`: a private copy the harness may change in place of a
    /// single file it shares with the person's other sessions.
    pub copies: Vec<(PathBuf, PathBuf)>,
}

impl ReadOnly {
    /// The mounts under the credential mask, in the order they apply.
    fn arguments(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = ["--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev"]
            .into_iter()
            .chain(["--tmpfs", "/tmp"])
            .map(OsString::from)
            .collect();
        // A launcher that is a link below the hidden /tmp still has to be found.
        for path in &self.keep {
            if path.starts_with("/tmp")
                && path.is_symlink()
                && let Some(target) = existing(path)
            {
                args.extend([OsString::from("--symlink"), target.into(), path.into()]);
            }
        }
        let mut bind = |how: &str, from: &Path, to: &Path| {
            if let Some(from) = existing(from) {
                args.extend([OsString::from(how), from.into(), to.into()]);
            }
        };
        let real = |p: &Path| existing(p).unwrap_or_else(|| p.to_owned());
        for path in &self.keep {
            bind("--ro-bind", path, &real(path));
        }
        for path in &self.writable {
            bind("--bind", path, &real(path));
        }
        for (copy, path) in &self.copies {
            bind("--bind", copy, &real(path));
        }
        for socket in ["/run/docker.sock", "/run/podman/podman.sock"] {
            if Path::new(socket).exists() {
                bind("--ro-bind", Path::new("/dev/null"), Path::new(socket));
            }
        }
        args
    }
}

/// The server account's SSH agent socket, when one is running.
pub(crate) fn ssh_agent() -> Option<PathBuf> {
    use std::os::unix::fs::FileTypeExt;
    let path = PathBuf::from(std::env::var_os("SSH_AUTH_SOCK")?);
    existing(&path).filter(|p| p.metadata().is_ok_and(|m| m.file_type().is_socket()))
}

/// Whether a file in `~/.ssh` holds a private key: the usual names, or a
/// private key header at its start. Only the first bytes are read.
fn private_key(path: &Path) -> bool {
    use std::io::Read;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.ends_with(".pub")
        || matches!(
            name.as_str(),
            "config" | "known_hosts" | "known_hosts.old" | "authorized_keys"
        )
    {
        return false;
    }
    if name.starts_with("id_")
        || name == "identity"
        || [".pem", ".key", ".ppk", ".p12", ".pfx"]
            .iter()
            .any(|e| name.ends_with(e))
    {
        return true;
    }
    let mut head = [0u8; 512];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    let head = String::from_utf8_lossy(&head[..read]);
    head.contains("PRIVATE KEY") || head.contains("PuTTY-User-Key-File")
}

/// `~/.ssh` and its private key files, two levels deep.
fn ssh(home: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    let dir = existing(&home.join(".ssh")).filter(|d| d.is_dir())?;
    let mut keys = Vec::new();
    let mut walk = vec![(dir.clone(), 0)];
    while let Some((at, depth)) = walk.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth < 1 {
                walk.push((path, depth + 1));
            } else if kind.is_file() && private_key(&path) {
                keys.push(path);
            }
        }
    }
    keys.sort();
    Some((dir, keys))
}

fn existing(path: &Path) -> Option<PathBuf> {
    path.is_absolute()
        .then(|| path.canonicalize().ok())
        .flatten()
        .filter(|p| p.components().count() > 2)
}

/// Where browsers keep their profiles, cookies included: Chromium and
/// Firefox families as packages, snaps and flatpaks.
fn browsers(home: &Path, config: &Path, data: &Path) -> Vec<PathBuf> {
    const CONFIG: [&str; 18] = [
        "BraveSoftware",
        "chromium",
        "google-chrome",
        "google-chrome-beta",
        "google-chrome-for-testing",
        "google-chrome-unstable",
        "helium",
        "librewolf",
        "microsoft-edge",
        "microsoft-edge-beta",
        "microsoft-edge-dev",
        "mozilla",
        "net.imput.helium",
        "opera",
        "thorium",
        "vivaldi",
        "vivaldi-snapshot",
        "zen",
    ];
    const HOME: [&str; 5] = [".floorp", ".librewolf", ".mozilla", ".waterfox", ".zen"];
    const DATA: [&str; 4] = ["dev.subfloor.desktop", "epiphany", "falkon", "qutebrowser"];
    const SNAP: [&str; 6] = [
        "brave",
        "chromium",
        "firefox",
        "microsoft-edge",
        "opera",
        "vivaldi",
    ];
    const FLATPAK: [&str; 13] = [
        "app.zen_browser.zen",
        "com.brave.Browser",
        "com.google.Chrome",
        "com.microsoft.Edge",
        "com.opera.Opera",
        "com.vivaldi.Vivaldi",
        "io.github.ungoogled_software.ungoogled_chromium",
        "io.gitlab.librewolf-community",
        "one.ablaze.floorp",
        "org.chromium.Chromium",
        "org.gnome.Epiphany",
        "org.kde.falkon",
        "org.mozilla.firefox",
    ];
    let under = |base: PathBuf, names: &[&str]| -> Vec<PathBuf> {
        names.iter().map(|n| base.join(n)).collect()
    };
    [
        under(config.to_owned(), &CONFIG),
        under(home.to_owned(), &HOME),
        under(data.to_owned(), &DATA),
        under(home.join("snap"), &SNAP),
        under(home.join(".var/app"), &FLATPAK),
    ]
    .concat()
}

/// The state folders of this account's other servers: the usual two, and
/// those of every server running now, such as a trial kept elsewhere.
fn servers(home: Option<&Path>, state_home: Option<&Path>) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut found: Vec<PathBuf> = state_home
        .map(Path::to_owned)
        .into_iter()
        .chain(home.map(|h| h.join(".local/state")))
        .flat_map(|base| ["subfloor-next", "subfloor-next-trial"].map(|n| base.join(n)))
        .collect();
    for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let path = process.path();
        if !std::fs::read_link(path.join("exe")).is_ok_and(|exe| {
            exe.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("subfloord"))
        }) {
            continue;
        }
        let Ok(environment) = std::fs::read(path.join("environ")) else {
            continue;
        };
        found.extend(
            environment
                .split(|b| *b == 0)
                .filter_map(|pair| pair.strip_prefix(b"SF_STATE="))
                .map(|value| PathBuf::from(OsString::from_vec(value.to_vec()))),
        );
    }
    found
}

fn masks(profile: Option<&Path>) -> Masks {
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let mut gh = Vec::new();
    gh.extend(env("GH_CONFIG_DIR"));
    gh.extend(env("XDG_CONFIG_HOME").map(|d| d.join("gh")));
    gh.extend(env("HOME").map(|d| d.join(".config/gh")));
    let runtime = [
        env("XDG_RUNTIME_DIR"),
        // SAFETY: getuid has no preconditions.
        Some(PathBuf::from(format!("/run/user/{}", unsafe {
            libc::getuid()
        }))),
    ];
    let state = super::scratch::state();
    let key = crate::vault::get().map(|v| v.key_path().to_owned());
    let home = env("HOME");
    let config = env("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")));
    let data = env("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local/share")));
    let mut stores = Vec::new();
    if let Some(home) = &home {
        for dir in [".gnupg", ".aws", ".azure", ".kube", ".password-store"] {
            stores.push(home.join(dir));
        }
    }
    stores.extend(
        config
            .iter()
            .flat_map(|c| [c.join("opencode"), c.join("gcloud")]),
    );
    stores.extend(data.iter().map(|d| d.join("opencode")));
    stores.push(crate::auth::peer::TAILSCALED.into());
    let state_home = env("XDG_STATE_HOME");
    for server in state
        .map(Path::to_owned)
        .into_iter()
        .chain(servers(home.as_deref(), state_home.as_deref()))
    {
        // The desktop folder is a trial client's own browser data.
        stores.extend([crate::auth::local::FOLDER, "desktop", "pg"].map(|d| server.join(d)));
    }
    let mut masks = Masks::default();
    if let (Some(home), Some(config), Some(data)) = (&home, &config, &data) {
        for dir in browsers(home, config, data) {
            if let Some(dir) = existing(&dir).filter(|d| d.is_dir())
                && !masks.empty.contains(&dir)
                && !state.is_some_and(|s| s.starts_with(&dir))
            {
                masks.empty.push(dir);
            }
        }
    }
    for dir in gh.iter().chain(runtime.iter().flatten()).chain(&stores) {
        // Never hide the state directory itself, wherever it lives.
        if let Some(dir) = existing(dir).filter(|d| d.is_dir())
            && !masks.dirs.contains(&dir)
            && !state.is_some_and(|s| s.starts_with(&dir))
        {
            masks.dirs.push(dir);
        }
    }
    // The key file and every copy a reset kept beside it.
    if let Some(key) = key.as_deref().and_then(existing)
        && let (Some(parent), Some(name)) = (key.parent(), key.file_name())
    {
        let name = name.to_string_lossy().into_owned();
        for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with(&name)
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                masks.files.push(path);
            }
        }
        masks.files.sort();
    }
    for file in home
        .iter()
        .flat_map(|h| [".netrc", ".git-credentials", ".pgpass", ".pypirc"].map(|f| h.join(f)))
    {
        if let Some(file) = existing(&file).filter(|f| f.is_file())
            && !masks.files.contains(&file)
        {
            masks.files.push(file);
        }
    }
    if let Some((dir, keys)) = home.as_deref().and_then(ssh) {
        masks.read_only.push(dir);
        for key in keys {
            if !masks.files.contains(&key) {
                masks.files.push(key);
            }
        }
    }
    // The agent socket is the owner's: only the owner's shell turns get it
    // back (`wrap`). A collaborator's run also loses the usual agent socket
    // folders.
    let agent = ssh_agent();
    if profile.is_some() {
        let tmp = std::fs::read_dir("/tmp")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("ssh-"))
            .map(|e| e.path());
        let parent = agent
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .filter(|p| p.components().count() > 2);
        let home_agent = home.as_ref().map(|h| h.join(".ssh/agent"));
        for dir in tmp.chain(parent).chain(home_agent) {
            if let Some(dir) = existing(&dir).filter(|d| d.is_dir())
                && !masks.dirs.contains(&dir)
            {
                masks.dirs.push(dir);
            }
        }
    }
    if let Some(profiles) = state.and_then(|s| existing(&s.join("profiles")))
        && profiles.is_dir()
    {
        masks.dirs.push(profiles.clone());
        masks.own = profile
            .and_then(existing)
            .filter(|own| own.starts_with(&profiles) && own != &profiles);
    }
    masks
}

/// bwrap arguments up to and including `--`, for a harness started in `cwd`.
fn arguments(cwd: &Path, masks: &Masks, ask: Option<&ReadOnly>) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--unshare-user", "--unshare-pid", "--die-with-parent"]
        .into_iter()
        .map(OsString::from)
        .collect();
    match ask {
        Some(view) => args.extend(view.arguments()),
        None => args.extend(["--dev-bind", "/", "/"].map(OsString::from)),
    }
    args.extend(["--proc", "/proc"].map(OsString::from));
    for dir in &masks.read_only {
        args.extend([OsString::from("--ro-bind"), dir.into(), dir.into()]);
    }
    for dir in masks.dirs.iter().chain(&masks.empty) {
        args.extend([OsString::from("--tmpfs"), dir.into()]);
    }
    // The own profile's mount point is made before the empty layers turn
    // read-only.
    if let Some(own) = &masks.own {
        args.extend([OsString::from("--bind"), own.into(), own.into()]);
    }
    // The agent socket comes back after its folder (usually the hidden
    // runtime directory) is emptied, before the empty layers turn read-only.
    for socket in &masks.sockets {
        args.extend([OsString::from("--bind"), socket.into(), socket.into()]);
    }
    for dir in &masks.dirs {
        args.extend([OsString::from("--remount-ro"), dir.into()]);
    }
    for file in &masks.files {
        args.extend([OsString::from("--ro-bind"), "/dev/null".into(), file.into()]);
    }
    // Last, over a member's own profile too.
    for path in ask.iter().flat_map(|view| &view.settings) {
        if let Some(path) = existing(path) {
            args.extend([
                OsString::from("--ro-bind"),
                path.clone().into(),
                path.into(),
            ]);
        }
    }
    args.extend([OsString::from("--chdir"), cwd.into(), "--".into()]);
    args
}

/// The wrapper's arguments for this launch; the caller appends the CLI.
pub(crate) fn wrap(
    cwd: &Path,
    profile: Option<&Path>,
    agent: Option<PathBuf>,
    ask: Option<&ReadOnly>,
) -> Vec<OsString> {
    let mut masks = masks(profile);
    masks.sockets.extend(agent);
    masks.dirs.retain(|dir| !cwd.starts_with(dir));
    masks.empty.retain(|dir| !cwd.starts_with(dir));
    arguments(cwd, &masks, ask)
}

/// Fail before a turn starts, with a clear message, if this host cannot
/// create the mask. Checked once per server.
pub(crate) async fn check() -> Result<()> {
    static READY: OnceCell<bool> = OnceCell::const_new();
    let ready = *READY
        .get_or_init(|| async {
            let mut cmd = super::process::command(Path::new(BWRAP), Path::new("/"));
            cmd.args(wrap(Path::new("/"), None, None, None))
                .arg("/bin/true");
            super::process::output(&mut cmd, 1024).await.is_ok()
        })
        .await;
    ensure!(ready, UNAVAILABLE);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn hides_directories_and_files_and_returns_only_the_own_profile() {
        let masks = Masks {
            dirs: vec!["/home/someone/.config/gh".into(), "/state/profiles".into()],
            files: vec!["/state/vault.key".into()],
            own: Some("/state/profiles/member".into()),
            empty: vec!["/home/someone/.mozilla".into()],
            ..Masks::default()
        };
        let args: Vec<String> = arguments(Path::new("/state/worktrees/x"), &masks, None)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let joined = args.join(" ");
        assert!(joined.starts_with(
            "--unshare-user --unshare-pid --die-with-parent --dev-bind / / --proc /proc"
        ));
        assert!(joined.contains(
            "--tmpfs /home/someone/.config/gh --tmpfs /state/profiles \
             --tmpfs /home/someone/.mozilla --bind /state/profiles/member /state/profiles/member \
             --remount-ro /home/someone/.config/gh --remount-ro /state/profiles"
        ));
        assert!(joined.contains("--ro-bind /dev/null /state/vault.key"));
        assert!(joined.ends_with("--chdir /state/worktrees/x --"));
    }

    #[tokio::test]
    async fn the_harness_cannot_read_what_is_hidden_or_see_other_processes() {
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let gh = root.join("gh");
        std::fs::create_dir(&gh).unwrap();
        std::fs::write(gh.join("hosts.yml"), "oauth_token: hidden").unwrap();
        let key = root.join("vault.key");
        std::fs::write(&key, "hidden").unwrap();
        let profiles = root.join("profiles");
        for name in ["own", "other"] {
            std::fs::create_dir_all(profiles.join(name)).unwrap();
            std::fs::write(profiles.join(name).join("auth.json"), name).unwrap();
        }
        std::fs::write(root.join("visible"), "seen").unwrap();
        let masks = Masks {
            dirs: vec![gh.clone(), profiles.clone()],
            files: vec![key.clone()],
            own: Some(profiles.join("own")),
            ..Masks::default()
        };
        let script = format!(
            "cat {gh}/hosts.yml 2>/dev/null; cat {key} 2>/dev/null; cat {p}/other/auth.json 2>/dev/null; \
             cat {p}/own/auth.json; cat {v}; test -d /proc/{parent} || echo ' isolated'",
            gh = gh.display(),
            key = key.display(),
            p = profiles.display(),
            v = root.join("visible").display(),
            parent = std::process::id(),
        );
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &root);
        cmd.args(arguments(&root, &masks, None))
            .args(["/bin/sh", "-c", &script]);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "ownseen isolated\n");
        check().await.unwrap();
    }

    #[tokio::test]
    async fn an_ask_reads_the_host_and_writes_only_its_own_data() {
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = scratch.path().canonicalize().unwrap();
        for dir in ["repo", "data", "temp"] {
            std::fs::create_dir(root.join(dir)).unwrap();
        }
        for (name, text) in [
            ("repo/file", "source"),
            ("data/config", "settings"),
            ("shared", "shared"),
            ("temp/shared", "shared"),
        ] {
            std::fs::write(root.join(name), text).unwrap();
        }
        let view = ReadOnly {
            keep: vec![root.join("repo")],
            writable: vec![root.join("data"), root.join("temp"), root.join("absent")],
            settings: vec![root.join("data/config")],
            copies: vec![(root.join("temp/shared"), root.join("shared"))],
        };
        let script = "cat file; w() { (echo x > \"$1\") 2>/dev/null && echo \"$1 written\"; }; \
             w file; w new; w ../data/config; rm -f ../data/config 2>/dev/null; w /etc/new; \
             w ../data/new; w ../temp/new; w ../shared; true";
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &root.join("repo"));
        cmd.args(arguments(
            &root.join("repo"),
            &Masks::default(),
            Some(&view),
        ))
        .args(["/bin/sh", "-c", script]);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(
            out,
            "source../data/new written\n../temp/new written\n../shared written\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("shared")).unwrap(),
            "shared"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("data/config")).unwrap(),
            "settings"
        );
    }

    #[tokio::test]
    async fn ssh_is_usable_but_its_private_keys_are_not_readable() {
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let ssh_dir = root.join(".ssh");
        std::fs::create_dir_all(ssh_dir.join("keys")).unwrap();
        let begin = ["-----BEGIN OPENSSH ", "PRIVATE KEY-----"].concat();
        for (name, text) in [
            ("config", "Host example\n"),
            ("known_hosts", "example ssh-ed25519 AAAA\n"),
            ("id_ed25519.pub", "ssh-ed25519 AAAA\n"),
            ("id_ed25519", "secret-a"),
            ("work", begin.as_str()),
            ("keys/deploy.pem", "secret-b"),
        ] {
            std::fs::write(ssh_dir.join(name), text).unwrap();
        }
        let (dir, keys) = ssh(&root).unwrap();
        assert_eq!(dir, ssh_dir);
        let names: Vec<_> = keys
            .iter()
            .map(|k| k.strip_prefix(&ssh_dir).unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                Path::new("id_ed25519"),
                Path::new("keys/deploy.pem"),
                Path::new("work")
            ]
        );
        let socket_dir = root.join("run");
        std::fs::create_dir(&socket_dir).unwrap();
        let socket = socket_dir.join("agent.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        std::fs::write(socket_dir.join("other"), "hidden").unwrap();
        let masks = Masks {
            dirs: vec![socket_dir.clone()],
            files: keys,
            read_only: vec![ssh_dir.clone()],
            sockets: vec![socket.clone()],
            ..Masks::default()
        };
        let script = format!(
            "cd {s}; cat config known_hosts id_ed25519.pub id_ed25519 work keys/deploy.pem; \
             test -S {sock} && echo socket; cat {o} 2>/dev/null; touch new 2>/dev/null || echo read-only",
            s = ssh_dir.display(),
            sock = socket.display(),
            o = socket_dir.join("other").display(),
        );
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &root);
        cmd.args(arguments(&root, &masks, None))
            .args(["/bin/sh", "-c", &script]);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(
            out,
            "Host example\nexample ssh-ed25519 AAAA\nssh-ed25519 AAAA\nsocket\nread-only\n"
        );
    }
}
