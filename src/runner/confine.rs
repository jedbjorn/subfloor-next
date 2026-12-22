//! The mask every model-driven harness CLI starts in. Claude Code and Codex
//! run as the server's own user and Codex's shell may read any host file, so
//! the harness process and everything it starts see the host as it is,
//! except: no other process (a private PID namespace and /proc), and none of
//! the server owner's credentials. Hidden are the `gh` configuration
//! directories, the session runtime directory (keyring and session bus), the
//! vault key file and its kept copies, the database socket directory, every
//! other member's provider profile, and the owner's usual credential stores
//! (SSH and GPG keys, cloud and container sign-ins, OpenCode's own keys,
//! netrc and Git credential files). Both command modes keep this mask: Full
//! access means no harness approvals or sandbox, never these paths. OpenCode
//! and research sandboxes start from an empty root instead and never see
//! these paths.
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
        for dir in [
            ".ssh",
            ".gnupg",
            ".aws",
            ".azure",
            ".kube",
            ".docker",
            ".password-store",
        ] {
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
    for file in home.iter().flat_map(|h| {
        [".netrc", ".git-credentials", ".pgpass", ".npmrc", ".pypirc"].map(|f| h.join(f))
    }) {
        if let Some(file) = existing(&file).filter(|f| f.is_file())
            && !masks.files.contains(&file)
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
    for dir in &masks.dirs {
        args.extend([OsString::from("--tmpfs"), dir.into()]);
    }
    // The own profile's mount point is made before the empty layers turn
    // read-only.
    if let Some(own) = &masks.own {
        args.extend([OsString::from("--bind"), own.into(), own.into()]);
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
pub(crate) fn wrap(cwd: &Path, profile: Option<&Path>) -> Vec<OsString> {
    let mut masks = masks(profile);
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
            cmd.args(wrap(Path::new("/"), None)).arg("/bin/true");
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
}
