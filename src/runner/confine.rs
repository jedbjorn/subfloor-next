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
//! could have tailscaled connect to the Serve proxy port for it. Of the
//! sign-ins of Claude Code and Codex a harness sees its own and no other
//! (`cli_sign_ins`); the host starts helpers and research on another one, so
//! no harness needs a second. Browsers
//! see an empty, writable profile folder, so a run can still start its own.
//! `~/.npmrc` and `~/.docker` stay visible on purpose: builds
//! need them and they usually hold a read-only registry token, which a
//! model can then read.
//!
//! A run has no SSH of its own: other machines are reached through the
//! host's broker (`environments::broker`). Hidden for everyone, the owner
//! included: `~/.ssh` as a whole (private keys, agent sockets, and the
//! control sockets of the owner's open connections, which need no key at
//! all), the SSH agent sockets kept elsewhere, and Git's saved and cached
//! passwords. Tailscale SSH needs no key either, so a run also cannot open a
//! TCP connection to port 22 (`no_ssh`), nor listen on the app's own two
//! ports while the server restarts. MPTCP and SMC sockets are refused too. Host work
//! that needs the agent (clone, fetch, the updater) runs outside this mask and keeps it.
//!
//! Both command modes keep this mask: Full access means no harness
//! approvals or sandbox, never these paths. Research sandboxes, and OpenCode
//! turns without a shell, start from an empty root instead.
//!
//! An Ask turn (`ReadOnly`) sees the same host with every file read-only,
//! whatever its harness or command mode: only a `/tmp` of its own, its
//! private scratch and the harness's data stay writable. A delivery's review,
//! planning, conclusion, report and liberty check run the same way in a
//! folder of their own, where only what the host put there to judge stays
//! read-only. The system's
//! container sockets are hidden there too (the account's own are under the
//! hidden runtime folder), since a container could write what it cannot.
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{LazyLock, OnceLock},
};
use tokio::sync::OnceCell;

mod sockets;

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
    /// The turn's own test files, bound back read-only over the hidden ones.
    shown: Option<PathBuf>,
    /// Hidden after that: folders that can lie inside the own profile.
    inner: Vec<PathBuf>,
}

/// The host seen by an Ask turn or a review: nothing in the project can be
/// written.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ReadOnly {
    /// Checkouts, state and the harness itself, wherever they live.
    pub keep: Vec<PathBuf>,
    /// The harness's own data and this turn's scratch.
    pub writable: Vec<PathBuf>,
    /// What stays read-only inside those: the harness's settings,
    /// instructions and extensions, which would outlive the turn and steer
    /// later sessions, and what a review judges.
    pub fixed: Vec<PathBuf>,
    /// `(from, at)`, writable at `at`: a private copy in place of a single
    /// file the harness shares with the person's other sessions.
    pub copies: Vec<(PathBuf, PathBuf)>,
    /// What an Ask in the project's own folder sees as `full::ASIDE`.
    pub aside: Option<PathBuf>,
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
        if let Some(folder) = &self.aside {
            bind("--ro-bind", folder, Path::new(crate::full::ASIDE));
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

/// The SSH port, refused to every harness.
const SSH_PORT: u64 = 22;

/// The app's own two ports. They are free while the server restarts, and a
/// program of an agent there would answer at the app's true address.
static OWN_PORTS: OnceLock<[u16; 2]> = OnceLock::new();

pub(crate) fn own_ports(ports: [u16; 2]) {
    let _ = OWN_PORTS.set(ports);
}

/// The rules of every harness, built once.
fn ports() -> Option<BorrowedFd<'static>> {
    static RULES: LazyLock<Option<OwnedFd>> = LazyLock::new(|| {
        let own = OWN_PORTS.get();
        rules(SSH_PORT, own.map_or(&[], |ports| ports.as_slice()))
    });
    RULES.as_ref().map(AsFd::as_fd)
}

/// A Landlock ruleset that allows TCP connections to every port but SSH's,
/// and listening on every port but the app's own. None where the kernel has
/// no network rules (before 6.7).
fn rules(ssh: u64, own: &[u16]) -> Option<OwnedFd> {
    #[repr(C)]
    struct Attributes {
        filesystem: u64,
        network: u64,
    }
    #[repr(C)]
    struct Port {
        access: u64,
        port: u64,
    }
    const BIND_TCP: u64 = 1 << 0;
    const CONNECT_TCP: u64 = 1 << 1;
    const NET_PORT: libc::c_int = 2;
    let handled = Attributes {
        filesystem: 0,
        network: BIND_TCP | CONNECT_TCP,
    };
    // An old setuid Bubblewrap could not start with no_new_privs.
    if setuid_bwrap() {
        eprintln!(
            "A setuid Bubblewrap cannot refuse the SSH port and the app's own ports to agents."
        );
        return None;
    }
    // SAFETY: the kernel reads a live struct of the size given.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &handled,
            size_of::<Attributes>(),
            0,
        )
    };
    if fd < 0 {
        eprintln!(
            "This kernel cannot refuse the SSH port and the app's own ports to agents. Linux 6.7 or later can."
        );
        return None;
    }
    // SAFETY: a new descriptor this process owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as RawFd) };
    for port in 0..=u16::MAX {
        let mut access = 0;
        if u64::from(port) != ssh {
            access |= CONNECT_TCP;
        }
        if !own.contains(&port) {
            access |= BIND_TCP;
        }
        if access == 0 {
            continue;
        }
        let rule = Port {
            access,
            port: port.into(),
        };
        // SAFETY: as above, for one rule.
        let added = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                fd.as_raw_fd(),
                NET_PORT,
                &rule,
                0,
            )
        };
        if added != 0 {
            eprintln!("Could not refuse the SSH port and the app's own ports to agents.");
            return None;
        }
    }
    Some(fd)
}

fn setuid_bwrap() -> bool {
    static SETUID: LazyLock<bool> =
        LazyLock::new(|| std::fs::metadata(BWRAP).is_ok_and(|m| m.mode() & 0o4000 != 0));
    *SETUID
}

/// Refuse TCP connections to the SSH port and binding the app's ports, to
/// this command and everything it starts. MPTCP and SMC sockets are refused too.
pub(crate) fn no_ssh(cmd: &mut tokio::process::Command) {
    let rules = ports();
    if !setuid_bwrap() {
        refuse(cmd, rules);
    }
}

fn refuse(cmd: &mut tokio::process::Command, rules: Option<BorrowedFd<'static>>) {
    let filter = sockets::filter();
    if rules.is_none() && filter.is_none() {
        return;
    }
    // SAFETY: after the fork only system calls on values made before it.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || rules.is_some_and(|fd| {
                    libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0) != 0
                })
                || filter.is_some_and(|code| {
                    let program = libc::sock_fprog {
                        len: code.len() as u16,
                        filter: code.as_ptr().cast_mut(),
                    };
                    libc::syscall(
                        libc::SYS_seccomp,
                        libc::SECCOMP_SET_MODE_FILTER,
                        0,
                        &program,
                    ) != 0
                })
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// SSH agent sockets and Git's saved passwords outside the folders hidden
/// as a whole. OpenSSH's agent lives in `~/.ssh/agent` or `/tmp/ssh-*`;
/// GNOME, KDE, GnuPG and systemd keep theirs in the runtime directory.
fn sign_ins(home: &Path, config: &Path, cache: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = [
        ".1password",
        ".bitwarden-ssh-agent.sock",
        ".git-credential-cache",
        ".ssh",
        ".var/app/com.bitwarden.desktop/data/.bitwarden-ssh-agent.sock",
        "snap/bitwarden/current/.bitwarden-ssh-agent.sock",
    ]
    .map(|p| home.join(p))
    .into();
    found.push(config.join("git/credentials"));
    found.push(cache.join("git/credential"));
    found
}

/// The sign-ins of Claude Code and Codex that a harness has no use for: all
/// but its own, which `own` names by the variable of its folder, and in a
/// member's run (`profile`) all of the server owner's too.
pub(crate) fn cli_sign_ins(own: &str, profile: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return vec![];
    };
    let folder = |key: &str, name: &str| {
        std::env::var_os(key).map_or_else(|| home.join(name), PathBuf::from)
    };
    let owner = sign_in_files(
        &home,
        &folder("CLAUDE_CONFIG_DIR", ".claude"),
        &folder("CODEX_HOME", ".codex"),
    );
    others(own, owner, profile)
}

/// Each file with the variable of the harness it belongs to.
fn sign_in_files(home: &Path, claude: &Path, codex: &Path) -> [(&'static str, PathBuf); 4] {
    const CLAUDE: &str = "CLAUDE_CONFIG_DIR";
    [
        (CLAUDE, home.join(".claude.json")),
        (CLAUDE, claude.join(".claude.json")),
        (CLAUDE, claude.join(".credentials.json")),
        ("CODEX_HOME", codex.join("auth.json")),
    ]
}

/// Codex reads these from its folder in every turn, and no setting stops it:
/// the account's instructions and its own agent roles. They stay on disk for
/// the person's use of Codex outside this app.
pub(crate) const CODEX_NATIVE: [&str; 3] = ["AGENTS.md", "AGENTS.override.md", "agents"];

/// What a harness would tell its model besides this app, where only the mask
/// keeps it out.
pub(crate) fn native(own: &str, profile: Option<&Path>) -> Vec<PathBuf> {
    if own != "CODEX_HOME" {
        return vec![];
    }
    let data = match profile {
        Some(home) => Some(home.join(".codex")),
        None => std::env::var_os(own)
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex"))),
    };
    data.map_or_else(Vec::new, |data| {
        CODEX_NATIVE.iter().map(|name| data.join(name)).collect()
    })
}

fn others(own: &str, owner: [(&str, PathBuf); 4], profile: Option<&Path>) -> Vec<PathBuf> {
    let member = profile.map(|p| sign_in_files(p, &p.join(".claude"), &p.join(".codex")));
    let used = member.as_ref().unwrap_or(&owner);
    // A member's file can be a link to the owner's: what it needs stays.
    let needed: Vec<PathBuf> = (used.iter())
        .filter(|(key, _)| *key == own)
        .map(|(_, file)| existing(file).unwrap_or_else(|| file.clone()))
        .collect();
    (owner.iter().chain(member.iter().flatten()))
        .map(|(_, file)| existing(file).unwrap_or_else(|| file.clone()))
        .filter(|file| !needed.contains(file))
        .collect()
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
    let cache = env("XDG_CACHE_HOME").or_else(|| home.as_ref().map(|h| h.join(".cache")));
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
    // Folders are hidden here, single files and sockets below.
    let mut secrets = Vec::new();
    if let (Some(home), Some(config), Some(cache)) = (&home, &config, &cache) {
        secrets = sign_ins(home, config, cache);
    }
    secrets.extend(
        std::fs::read_dir("/tmp")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("ssh-") || name.starts_with("keyring-")
            })
            .map(|e| e.path()),
    );
    secrets.extend(env("SSH_AUTH_SOCK"));
    stores.extend(secrets.iter().cloned());
    let state_home = env("XDG_STATE_HOME");
    for server in state
        .map(Path::to_owned)
        .into_iter()
        .chain(servers(home.as_deref(), state_home.as_deref()))
    {
        // The desktop folder is a trial client's own browser data.
        stores.extend(
            [
                crate::auth::local::FOLDER,
                "desktop",
                "pg",
                // What people added to their chats: a turn has its own copies.
                crate::files::FOLDER,
                // Every project's test files: a turn gets its own back.
                crate::test_files::FOLDER,
                super::scratch::RELEASES,
                // Every project's compiled code and the files it came from.
                super::kept::FOLDER,
                // Connections the owner approved, and the server's key for them.
                "trusted-devices",
                "dev-ssh",
                // The keeper of the vault's key answers whoever asks first.
                crate::vault::keeper::FOLDER,
            ]
            .map(|d| server.join(d)),
        );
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
    // The key file and every file a change of key leaves beside it, also while
    // the key file itself is missing.
    let key = key.map(|key| existing(&key).unwrap_or(key));
    if let Some(key) = &key
        && let (Some(parent), Some(name)) = (key.parent().and_then(existing), key.file_name())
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
        .chain(secrets)
    {
        // An SSH login's folder in /tmp can go away meanwhile: that is no file.
        if let Some(file) =
            existing(&file).filter(|f| f.metadata().is_ok_and(|found| !found.is_dir()))
            && !masks.files.contains(&file)
            && !masks.dirs.iter().any(|d| file.starts_with(d))
        {
            masks.files.push(file);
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

/// What no harness of this person sees on this computer, for the one other
/// reader that takes a path from outside: a file named in a chat (`files`).
/// Both harness sign-ins count as hidden here, and every provider profile.
pub(crate) struct Hidden(Vec<PathBuf>);

impl Hidden {
    #[cfg(test)]
    pub(crate) fn of(paths: Vec<PathBuf>) -> Self {
        Self(paths)
    }

    /// `real` has no links left in it.
    pub(crate) fn covers(&self, real: &Path) -> bool {
        self.0.iter().any(|hidden| real.starts_with(hidden))
    }
}

pub(crate) fn hidden(profile: Option<&Path>) -> Hidden {
    let masks = masks(profile);
    let signs = cli_sign_ins("", profile);
    Hidden([masks.dirs, masks.empty, masks.files, signs].concat())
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
    for dir in masks.dirs.iter().chain(&masks.empty) {
        args.extend([OsString::from("--tmpfs"), dir.into()]);
    }
    // The own profile's mount point is made before the empty layers turn
    // read-only.
    if let Some(own) = &masks.own {
        args.extend([OsString::from("--bind"), own.into(), own.into()]);
    }
    if let Some(shown) = &masks.shown {
        args.extend([OsString::from("--ro-bind"), shown.into(), shown.into()]);
    }
    for dir in &masks.inner {
        args.extend([OsString::from("--tmpfs"), dir.into()]);
    }
    for dir in masks.dirs.iter().chain(&masks.inner) {
        args.extend([OsString::from("--remount-ro"), dir.into()]);
    }
    for file in &masks.files {
        args.extend([OsString::from("--ro-bind"), "/dev/null".into(), file.into()]);
    }
    // Last, over a member's own profile too.
    for path in ask.iter().flat_map(|view| &view.fixed) {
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
/// `hidden` are more files and folders this harness must not see, `shown` the
/// project's test files, which it sees read-only.
pub(crate) fn wrap(
    cwd: &Path,
    profile: Option<&Path>,
    ask: Option<&ReadOnly>,
    hidden: Vec<PathBuf>,
    shown: Option<&Path>,
) -> Vec<OsString> {
    let mut masks = masks(profile);
    masks.shown = shown.and_then(existing);
    for path in hidden.iter().filter_map(|p| existing(p)) {
        if path.is_file() {
            masks.files.push(path);
        } else if path.is_dir() {
            masks.inner.push(path);
        }
    }
    masks.dirs.retain(|dir| !cwd.starts_with(dir));
    masks.empty.retain(|dir| !cwd.starts_with(dir));
    arguments(cwd, &masks, ask)
}

/// Make one folder writable in a sandbox that is already running, for a
/// write the person allowed. `pid` is Bubblewrap's own process. The folder is
/// bound over itself with everything mounted below it, so the credential
/// mask, the Git data and the turn's settings in it stay as they are. Its
/// path has no links left: one put there since the person was asked is
/// refused.
pub(crate) fn allow(pid: u32, folder: &Path) -> Result<()> {
    use std::os::unix::{ffi::OsStrExt, process::CommandExt};
    const NS_GET_USERNS: u64 = 0xb701;
    let inside = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))?;
    let inside = inside.split_whitespace().next();
    let inside = inside.ok_or_else(|| anyhow::anyhow!("The sandbox has ended."))?;
    let mounts = std::fs::File::open(format!("/proc/{inside}/ns/mnt"))?;
    // SAFETY: a request without an argument on a live namespace file; the
    // result is a new descriptor of ours or an error.
    let owner = unsafe {
        let fd = libc::ioctl(mounts.as_raw_fd(), NS_GET_USERNS as _);
        ensure!(fd >= 0, std::io::Error::last_os_error());
        OwnedFd::from_raw_fd(fd)
    };
    let target = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    let mut cmd = std::process::Command::new("/usr/bin/true");
    cmd.env_clear().current_dir("/");
    // SAFETY: after the fork only system calls on values made before it.
    unsafe {
        cmd.pre_exec(move || {
            let done = |result: libc::c_int| match result {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            };
            let none = std::ptr::null();
            let here = c".".as_ptr();
            let enter = || {
                let mut how: libc::open_how = std::mem::zeroed();
                how.flags = (libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) as u64;
                how.resolve = libc::RESOLVE_NO_SYMLINKS;
                let fd = libc::syscall(
                    libc::SYS_openat2,
                    libc::AT_FDCWD,
                    target.as_ptr(),
                    &how,
                    size_of::<libc::open_how>(),
                ) as libc::c_int;
                done(fd.min(0))?;
                done(libc::fchdir(fd))
            };
            done(libc::setns(owner.as_raw_fd(), libc::CLONE_NEWUSER))?;
            done(libc::setns(mounts.as_raw_fd(), libc::CLONE_NEWNS))?;
            enter()?;
            let bind = libc::MS_BIND | libc::MS_REC;
            done(libc::mount(here, here, none, bind, none.cast()))?;
            // Again, now into the new mount.
            enter()?;
            let mut now: libc::statvfs = std::mem::zeroed();
            done(libc::statvfs(here, &mut now))?;
            // Only read-only is taken away.
            let keep = now.f_flag & (libc::ST_NOSUID | libc::ST_NODEV | libc::ST_NOEXEC);
            done(libc::mount(
                std::ptr::null(),
                here,
                none,
                libc::MS_REMOUNT | libc::MS_BIND | keep,
                none.cast(),
            ))
        });
    }
    ensure!(cmd.status()?.success(), "The folder did not open.");
    Ok(())
}

/// Fail before a turn starts, with a clear message, if this host cannot
/// create the mask. Checked once per server.
pub(crate) async fn check() -> Result<()> {
    static READY: OnceCell<bool> = OnceCell::const_new();
    let ready = *READY
        .get_or_init(|| async {
            let mut cmd = super::process::command(Path::new(BWRAP), Path::new("/"));
            cmd.args(wrap(Path::new("/"), None, None, vec![], None))
                .arg("/bin/true");
            no_ssh(&mut cmd);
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

    /// A running sandbox with a read-only host: only the allowed folder opens,
    /// and what is hidden or fixed below it stays so.
    #[test]
    fn one_folder_opens_in_a_running_sandbox() {
        // Not below /tmp, which a read-only view replaces.
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&base).unwrap();
        let root = tempfile::tempdir_in(&base).unwrap();
        let root = root.path().canonicalize().unwrap();
        for dir in ["work", "open/keys", "open/fixed", "shut"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("open/keys/secret"), "fixture").unwrap();
        let masks = Masks {
            dirs: vec![root.join("open/keys")],
            ..Default::default()
        };
        let view = ReadOnly {
            writable: vec![root.join("work")],
            fixed: vec![root.join("open/fixed")],
            ..Default::default()
        };
        let script = "touch ../open/early 2>/dev/null && echo early
            touch started; until [ -e go ]; do sleep .05; done
            for f in ../open/late ../open/keys/late ../open/fixed/late ../shut/late; do
                touch $f 2>/dev/null && echo $f
            done
            cat ../open/keys/secret 2>/dev/null; echo end";
        let child = std::process::Command::new(BWRAP)
            .args(arguments(&root.join("work"), &masks, Some(&view)))
            .args(["/bin/sh", "-c", script])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        while !root.join("work/started").exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        allow(child.id(), &root.join("open")).unwrap();
        // The folder was swapped for a link after the person saw its name.
        std::os::unix::fs::symlink(root.join("shut"), root.join("work/swapped")).unwrap();
        assert!(allow(child.id(), &root.join("work/swapped")).is_err());
        std::fs::write(root.join("work/go"), "").unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "../open/late\nend\n");
        assert!(root.join("open/late").exists());
    }

    /// The three masks of an editing turn on this very computer. Asks only
    /// whether something is there, never what it says.
    #[test]
    fn opencode_sees_no_sign_in_or_key_the_others_cannot() {
        let cwd = tempfile::tempdir().unwrap();
        let cwd = cwd.path().canonicalize().unwrap();
        let masks = masks(None);
        let mut places = [masks.dirs, masks.inner, masks.files].concat();
        places.extend(cli_sign_ins("", None));
        places.retain(|p| p.exists());
        let seen = |own: &str| -> Vec<String> {
            // As the turns do: OpenCode names no sign-in of its own (`HOME`).
            let out = std::process::Command::new(BWRAP)
                .args(wrap(&cwd, None, None, cli_sign_ins(own, None), None))
                .args(["/bin/sh", "-c"])
                .arg("for p; do if [ -d \"$p\" ]; then [ -n \"$(ls -A \"$p\")\" ] && echo \"$p\"; elif [ -s \"$p\" ]; then echo \"$p\"; fi; done; true")
                .arg("sh")
                .args(&places)
                .output()
                .unwrap();
            assert!(out.status.success());
            let text = String::from_utf8(out.stdout).unwrap();
            text.lines().map(str::to_owned).collect()
        };
        let (claude, codex) = (seen("CLAUDE_CONFIG_DIR"), seen("CODEX_HOME"));
        assert_eq!(seen("HOME"), Vec::<String>::new());
        assert!(claude.iter().all(|p| !codex.contains(p)));
    }

    #[test]
    fn a_harness_keeps_its_own_sign_in_and_no_other() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let files = |home: &Path| sign_in_files(home, &home.join(".claude"), &home.join(".codex"));
        let (owner, member) = (root.join("owner"), root.join("member"));
        let hidden = |own: &str, profile: Option<&Path>| {
            let mut found: Vec<String> = others(own, files(&owner), profile)
                .iter()
                .map(|p| p.strip_prefix(&root).unwrap().display().to_string())
                .collect();
            found.sort();
            found
        };
        let claude = |who: &str| {
            [
                ".claude.json",
                ".claude/.claude.json",
                ".claude/.credentials.json",
            ]
            .map(|f| format!("{who}/{f}"))
        };
        let codex = |who: &str| format!("{who}/.codex/auth.json");
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        assert_eq!(hidden("CLAUDE_CONFIG_DIR", None), [codex("owner")]);
        assert_eq!(hidden("CODEX_HOME", None), sorted(claude("owner").into()));
        // OpenCode uses neither.
        assert_eq!(hidden("HOME", None).len(), 4);
        // A member's run sees nothing of the owner's.
        let mut all = claude("owner").to_vec();
        all.extend([codex("owner"), codex("member")]);
        assert_eq!(hidden("CLAUDE_CONFIG_DIR", Some(&member)), sorted(all));
        // Unless its own file is a link to it.
        std::fs::create_dir_all(owner.join(".codex")).unwrap();
        std::fs::create_dir_all(member.join(".codex")).unwrap();
        std::fs::write(owner.join(".codex/auth.json"), "{}").unwrap();
        std::os::unix::fs::symlink(
            owner.join(".codex/auth.json"),
            member.join(".codex/auth.json"),
        )
        .unwrap();
        assert!(!hidden("CODEX_HOME", Some(&member)).contains(&codex("owner")));
    }

    #[test]
    fn hides_directories_and_files_and_returns_only_the_own_profile() {
        let masks = Masks {
            dirs: vec!["/home/someone/.config/gh".into(), "/state/profiles".into()],
            files: vec!["/state/vault.key".into()],
            own: Some("/state/profiles/member".into()),
            shown: None,
            empty: vec!["/home/someone/.mozilla".into()],
            inner: vec!["/state/profiles/member/.codex/agents".into()],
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
             --tmpfs /state/profiles/member/.codex/agents \
             --remount-ro /home/someone/.config/gh --remount-ro /state/profiles \
             --remount-ro /state/profiles/member/.codex/agents"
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
        // The own profile's instructions and agent roles for Codex.
        let codex = profiles.join("own/.codex");
        std::fs::create_dir_all(codex.join("agents")).unwrap();
        std::fs::write(codex.join("agents/role.toml"), "hidden").unwrap();
        std::fs::write(codex.join("AGENTS.md"), "hidden").unwrap();
        let native = native("CODEX_HOME", Some(&profiles.join("own")));
        assert!(native.contains(&codex.join("AGENTS.md")));
        let masks = Masks {
            dirs: vec![gh.clone(), profiles.clone()],
            files: vec![key.clone(), codex.join("AGENTS.md")],
            own: Some(profiles.join("own")),
            inner: vec![codex.join("agents")],
            ..Masks::default()
        };
        let script = format!(
            "cat {gh}/hosts.yml 2>/dev/null; cat {key} 2>/dev/null; cat {p}/other/auth.json 2>/dev/null; \
             cat {p}/own/.codex/AGENTS.md {p}/own/.codex/agents/* 2>/dev/null; \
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
    async fn nothing_a_harness_started_outlives_it() {
        use std::time::{Duration, Instant};
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        for case in ["ends", "is stopped", "loses its parent"] {
            let arg = format!("300.{}", uuid::Uuid::new_v4().as_u128());
            // Seen from the host, whatever the namespace calls them.
            let running = || {
                std::fs::read_dir("/proc")
                    .unwrap()
                    .flatten()
                    .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
                    .filter(|line| *line == format!("sleep\0{arg}\0").into_bytes())
                    .count()
            };
            let then = if case == "ends" { "read -r l" } else { "wait" };
            let script = format!(
                "sleep {arg} & setsid sleep {arg} & (setsid sh -c 'sleep {arg} & sleep {arg}' &)
                 {then}"
            );
            // The shell stands for the server that started the harness.
            let mut cmd = crate::runner::process::command(Path::new("/bin/sh"), &root);
            let mut child = cmd
                .args(["-c", "\"$@\"; exit", "sh", BWRAP])
                .args(arguments(&root, &Masks::default(), None))
                .args(["/bin/sh", "-c", &script])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let group = crate::runner::process::ProcessGroup(child.id().unwrap() as i32);
            let until = Instant::now() + Duration::from_secs(60);
            while running() < 4 && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(running(), 4, "{case}");
            match case {
                "ends" => drop(child.stdin.take()),
                "is stopped" => drop(group),
                _ => child.start_kill().unwrap(),
            }
            child.wait().await.unwrap();
            while running() > 0 && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(running(), 0, "{case}");
        }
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
            aside: None,
            writable: vec![root.join("data"), root.join("temp"), root.join("absent")],
            fixed: vec![root.join("data/config")],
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
    async fn every_ssh_and_git_sign_in_is_unreachable_and_so_is_the_ssh_port() {
        let scratch = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let home = scratch.path().canonicalize().unwrap();
        let (config, cache) = (home.join(".config"), home.join(".cache"));
        for dir in [".ssh/agent", ".config/git", ".cache/git/credential"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let sockets = [
            ".ssh/agent/s.1",
            ".ssh/control-owner",
            ".bitwarden-ssh-agent.sock",
            ".cache/git/credential/socket",
        ];
        let _open: Vec<_> = sockets
            .iter()
            .map(|s| std::os::unix::net::UnixListener::bind(home.join(s)).unwrap())
            .collect();
        std::fs::write(home.join(".ssh/id_ed25519"), "key").unwrap();
        std::fs::write(home.join(".config/git/credentials"), "password").unwrap();
        let mut masks = Masks::default();
        for path in sign_ins(&home, &config, &cache) {
            match existing(&path) {
                Some(dir) if dir.is_dir() => masks.dirs.push(dir),
                Some(file) => masks.files.push(file),
                None => {}
            }
        }
        assert_eq!((masks.dirs.len(), masks.files.len()), (2, 2), "{masks:?}");
        let script = format!(
            "cd {}; ls -A .ssh .cache/git/credential | grep -v : | grep .; cat .config/git/credentials; \
             for s in {}; do test -S $s && echo \"$s open\"; done; echo end",
            home.display(),
            sockets.join(" "),
        );
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &home);
        cmd.args(arguments(&home, &masks, None))
            .args(["/bin/sh", "-c", &script]);
        no_ssh(&mut cmd);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "end\n");
        if ports().is_none() {
            return;
        }
        // Refused by the kernel before anything is sent; another closed port
        // answers as usual.
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &home);
        cmd.args(arguments(&home, &masks, None)).args([
            "/bin/bash",
            "-c",
            "for p in 22 1; do (exec 3<>/dev/tcp/127.0.0.1/$p) 2>&1 | grep -o 'Permission denied\\|Connection refused' | head -1; done",
        ]);
        no_ssh(&mut cmd);
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "Permission denied\nConnection refused\n");
    }

    #[tokio::test]
    async fn the_apps_own_ports_are_refused_and_others_are_not() {
        let [app, proxy, other] = [(); 3]
            .map(|()| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .map(|l| l.local_addr().unwrap().port());
        let Some(rules) = rules(SSH_PORT, &[app, proxy]) else {
            return;
        };
        let rules: &'static OwnedFd = Box::leak(Box::new(rules));
        let root = std::env::temp_dir().canonicalize().unwrap();
        let script = format!(
            "import socket, errno\n\
             for host, port in [('127.0.0.1', {app}), ('0.0.0.0', {proxy}), ('::1', {app}), ('127.0.0.1', {other}), ('127.0.0.1', 0)]:\n\
             \x20 s = socket.socket(socket.AF_INET6 if ':' in host else socket.AF_INET)\n\
             \x20 try: s.bind((host, port)); s.listen(); print('open')\n\
             \x20 except OSError as e: print(errno.errorcode[e.errno])\n"
        );
        let mut cmd = crate::runner::process::command(Path::new(BWRAP), &root);
        cmd.args(arguments(&root, &Masks::default(), None))
            .args(["python3", "-c", &script]);
        refuse(&mut cmd, Some(rules.as_fd()));
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "EACCES\nEACCES\nEACCES\nopen\nopen\n");
    }

    #[tokio::test]
    async fn mptcp_and_smc_sockets_are_refused_too() {
        // SAFETY: socket returns a new descriptor or an errno.
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, libc::IPPROTO_MPTCP) };
        let mptcp = if fd < 0 {
            let err = std::io::Error::last_os_error();
            if matches!(
                err.raw_os_error(),
                Some(libc::EPROTONOSUPPORT | libc::ENOPROTOOPT)
            ) {
                eprintln!("MPTCP is unavailable on this kernel");
            } else {
                panic!("MPTCP socket: {err}");
            }
            0
        } else {
            // SAFETY: the successful socket call gave us ownership.
            drop(unsafe { OwnedFd::from_raw_fd(fd) });
            1
        };
        let [refused, allowed, bind] =
            [(); 3].map(|()| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
        let port = |listener: &std::net::TcpListener| listener.local_addr().unwrap().port();
        let (refused_port, allowed_port, bind_port) = (port(&refused), port(&allowed), port(&bind));
        drop(bind);
        let Some(rules) = rules(refused_port.into(), &[bind_port]) else {
            return;
        };
        if sockets::filter().is_none() {
            return;
        }
        let rules: &'static OwnedFd = Box::leak(Box::new(rules));
        let script = format!(
            r#"
import errno, socket

def refused(protocol, operation, port, expected, family=socket.AF_INET):
    try:
        with socket.socket(family, socket.SOCK_STREAM, protocol) as s:
            getattr(s, operation)(('::1' if family == socket.AF_INET6 else '127.0.0.1', port))
    except OSError as e:
        assert e.errno == expected, e
    else:
        raise AssertionError(operation)

refused(0, 'connect', {refused_port}, errno.EACCES)
refused(0, 'bind', {bind_port}, errno.EACCES)
if {mptcp}:
    for family in (socket.AF_INET, socket.AF_INET6):
        refused(262, 'connect', {refused_port}, errno.EPROTONOSUPPORT, family)
        refused(262, 'bind', {bind_port}, errno.EPROTONOSUPPORT, family)

# The socket call itself must fail, even on a kernel that supports SMC.
for family, protocol, expected in (
    (43, 0, errno.EAFNOSUPPORT),
    (socket.AF_INET, 256, errno.EPROTONOSUPPORT),
    (socket.AF_INET6, 256, errno.EPROTONOSUPPORT),
):
    try:
        with socket.socket(family, socket.SOCK_STREAM, protocol):
            raise AssertionError((family, protocol))
    except OSError as e:
        assert e.errno == expected, e

with socket.create_connection(('127.0.0.1', {allowed_port}), timeout=2):
    print('open')
"#
        );
        let mut cmd =
            crate::runner::process::command(Path::new("/usr/bin/python3"), Path::new("/"));
        cmd.args(["-c", &script]);
        refuse(&mut cmd, Some(rules.as_fd()));
        let out = crate::runner::process::output(&mut cmd, 4096)
            .await
            .unwrap();
        assert_eq!(out, "open\n");
    }
}
