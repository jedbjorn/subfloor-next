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
//! `.pgpass`). `~/.npmrc` and `~/.docker` stay visible on purpose: builds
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
//! get no agent socket. Tailscale SSH needs no key files and its daemon
//! socket is outside the mask.
//!
//! Both command modes keep this mask: Full access means no harness
//! approvals or sandbox, never these paths. OpenCode and research sandboxes
//! start from an empty root instead and never see these paths.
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
    files: Vec<PathBuf>,
    /// A member's own profile, bound back over the hidden profiles directory.
    own: Option<PathBuf>,
    /// Shown read-only (`~/.ssh`); private key files inside are in `files`.
    read_only: Vec<PathBuf>,
    /// The SSH agent socket, bound back after the hidden directories.
    sockets: Vec<PathBuf>,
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
    let mut masks = Masks::default();
    for dir in gh
        .iter()
        .chain(runtime.iter().flatten())
        .chain(&stores)
        .cloned()
        .chain(state.map(|s| s.join("pg")))
    {
        // Never hide the state directory itself, wherever it lives.
        if let Some(dir) = existing(&dir).filter(|d| d.is_dir())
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
fn arguments(cwd: &Path, masks: &Masks) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--unshare-user",
        "--unshare-pid",
        "--die-with-parent",
        "--dev-bind",
        "/",
        "/",
        "--proc",
        "/proc",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    for dir in &masks.read_only {
        args.extend([OsString::from("--ro-bind"), dir.into(), dir.into()]);
    }
    for dir in &masks.dirs {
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
    args.extend([OsString::from("--chdir"), cwd.into(), "--".into()]);
    args
}

/// The wrapper's arguments for this launch; the caller appends the CLI.
pub(crate) fn wrap(cwd: &Path, profile: Option<&Path>, agent: Option<PathBuf>) -> Vec<OsString> {
    let mut masks = masks(profile);
    masks.sockets.extend(agent);
    masks.dirs.retain(|dir| !cwd.starts_with(dir));
    arguments(cwd, &masks)
}

/// Fail before a turn starts, with a clear message, if this host cannot
/// create the mask. Checked once per server.
pub(crate) async fn check() -> Result<()> {
    static READY: OnceCell<bool> = OnceCell::const_new();
    let ready = *READY
        .get_or_init(|| async {
            let mut cmd = super::process::command(Path::new(BWRAP), Path::new("/"));
            cmd.args(wrap(Path::new("/"), None, None)).arg("/bin/true");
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
            ..Masks::default()
        };
        let args: Vec<String> = arguments(Path::new("/state/worktrees/x"), &masks)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let joined = args.join(" ");
        assert!(joined.starts_with(
            "--unshare-user --unshare-pid --die-with-parent --dev-bind / / --proc /proc"
        ));
        assert!(joined.contains(
            "--tmpfs /home/someone/.config/gh --tmpfs /state/profiles \
             --bind /state/profiles/member /state/profiles/member \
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
        cmd.args(arguments(&root, &masks))
            .args(["/bin/sh", "-c", &script]);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "ownseen isolated\n");
        check().await.unwrap();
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
        cmd.args(arguments(&root, &masks))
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
