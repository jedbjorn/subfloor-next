//! What this server was started from, read once at startup.
//!
//! - A release archive runs `bin/subfloord`; its version is the release
//!   tag the package script wrote to `VERSION` (the crate version if missing).
//! - A clone runs `target/{debug,release}/subfloord`; its version is the
//!   crate version plus the checkout's revision when the server started.
//!   It is newer when the tracked branch's upstream has commits it lacks.
//!
//! Anything else (a binary copied elsewhere, a checkout without Git) cannot
//! update itself.
use super::version::Release;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clone,
    Archive,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Clone => "clone",
            Kind::Archive => "archive",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Install {
    pub root: PathBuf,
    pub kind: Kind,
    pub version: Release,
    /// A clone's revision at startup, twelve characters.
    pub revision: Option<String>,
    /// The same as Git shortens it here, for people.
    pub short: Option<String>,
}

static INSTALL: OnceLock<Option<Install>> = OnceLock::new();

fn crate_version() -> Release {
    Release::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is a plain version")
}

/// The version a release archive records, next to `bin/`.
fn recorded(root: &Path) -> Option<Release> {
    let text = std::fs::read_to_string(root.join("VERSION")).ok()?;
    Release::parse(text.strip_suffix('\n').unwrap_or(&text))
}

/// For `subfloord release`: the running archive's version.
pub fn archive_version() -> Release {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.to_path_buf()))
        .and_then(|root| recorded(&root))
        .unwrap_or_else(crate_version)
}

/// Where the executable sits decides the kind; the launcher next to it is required.
fn locate(exe: &Path) -> Option<(PathBuf, Kind)> {
    let folder = exe.parent()?;
    let (root, kind) = match folder.file_name()?.to_str()? {
        "bin" => (folder.parent()?, Kind::Archive),
        "debug" | "release" if folder.parent()?.file_name()? == "target" => {
            (folder.parent()?.parent()?, Kind::Clone)
        }
        _ => return None,
    };
    let launcher = root.join("scripts/subfloor").is_file() && root.join("scripts/update").is_file();
    let fits = match kind {
        Kind::Archive => root.join("bin/subfloord").is_file(),
        Kind::Clone => root.join("Cargo.toml").is_file() && root.join(".git").exists(),
    };
    (launcher && fits).then(|| (root.to_path_buf(), kind))
}

/// Read once, before anything can replace the executable.
pub fn detect() -> Option<&'static Install> {
    INSTALL
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let (root, kind) = locate(&exe)?;
            let (version, revision, short) = match kind {
                Kind::Archive => (recorded(&root).unwrap_or_else(crate_version), None, None),
                Kind::Clone => (
                    crate_version(),
                    revision_at(&root, "--short=12"),
                    revision_at(&root, "--short"),
                ),
            };
            if kind == Kind::Clone && revision.is_none() {
                return None;
            }
            Some(Install {
                root,
                kind,
                version,
                revision,
                short,
            })
        })
        .as_ref()
}

/// Abbreviated object names only.
pub fn short_revision(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn revision_at(root: &Path, length: &str) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["-C"])
        .arg(root)
        .args(["rev-parse", length, "HEAD"])
        .env_clear()
        .envs(git_env())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let rev = text.trim_end();
    (out.status.success() && short_revision(rev)).then(|| rev.to_owned())
}

/// Git runs from a cleared environment: home, path, language and an SSH
/// agent for the owner's remote; never a prompt. A test upstream allows
/// only local file remotes, so a test never reaches a real host.
fn git_env() -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("LANG", "C.UTF-8".to_owned()),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
        ("GIT_OPTIONAL_LOCKS", "0".to_owned()),
    ];
    for key in [
        "HOME",
        "PATH",
        "SSH_AUTH_SOCK",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
    ] {
        if let Ok(value) = std::env::var(key) {
            env.push((key, value));
        }
    }
    env
}

fn testing() -> bool {
    std::env::var("SF_UPDATES_UPSTREAM")
        .ok()
        .and_then(|raw| crate::vault::providers::loopback_origin(&raw))
        .is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneProblem {
    /// Detached, or a branch that tracks no upstream.
    Branch,
    /// The checkout has commits its upstream lacks, and the upstream has newer ones.
    Diverged,
    /// The upstream could not be fetched.
    Unreachable,
}

/// The upstream's short revision and how many of its commits this checkout lacks.
pub async fn clone_check(root: &Path) -> Result<(String, u32), CloneProblem> {
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(root);
        cmd.args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ]);
        if testing() {
            cmd.args([
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.file.allow=always",
            ]);
        }
        cmd.args(args)
            .env_clear()
            .envs(git_env())
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        cmd
    };
    let run = |mut cmd: Command| async move {
        let out = tokio::time::timeout(Duration::from_secs(90), cmd.output())
            .await
            .ok()?
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())
            .flatten()
            .map(|s| s.trim_end().to_owned())
    };
    run(git(&["symbolic-ref", "-q", "HEAD"]))
        .await
        .ok_or(CloneProblem::Branch)?;
    run(git(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{upstream}",
    ]))
    .await
    .ok_or(CloneProblem::Branch)?;
    run(git(&[
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
    ]))
    .await
    .ok_or(CloneProblem::Unreachable)?;
    let counts = run(git(&[
        "rev-list",
        "--left-right",
        "--count",
        "HEAD...@{upstream}",
    ]))
    .await
    .ok_or(CloneProblem::Branch)?;
    let (ahead, behind) = counts.split_once('\t').ok_or(CloneProblem::Branch)?;
    let (ahead, behind): (u32, u32) = (
        ahead.parse().map_err(|_| CloneProblem::Branch)?,
        behind.parse().map_err(|_| CloneProblem::Branch)?,
    );
    if ahead > 0 && behind > 0 {
        return Err(CloneProblem::Diverged);
    }
    let upstream = run(git(&["rev-parse", "--short=12", "@{upstream}"]))
        .await
        .filter(|r| short_revision(r))
        .ok_or(CloneProblem::Branch)?;
    Ok((upstream, behind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_follows_the_executable_and_its_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        let archive = root.join("bin/subfloord");
        let clone = root.join("target/debug/subfloord");
        assert_eq!(locate(&archive), None, "no launcher");
        std::fs::write(root.join("scripts/subfloor"), "").unwrap();
        std::fs::write(root.join("scripts/update"), "").unwrap();
        assert_eq!(locate(&archive), None, "no executable");
        std::fs::write(&archive, "").unwrap();
        assert_eq!(locate(&archive), Some((root.into(), Kind::Archive)));
        assert_eq!(locate(&clone), None, "no checkout");
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
        assert_eq!(locate(&clone), Some((root.into(), Kind::Clone)));
        assert_eq!(locate(&root.join("target/other/subfloord")), None);
        assert_eq!(locate(&root.join("subfloord")), None);

        assert_eq!(recorded(root), None);
        std::fs::write(root.join("VERSION"), "0.4.0-alpha.1\n").unwrap();
        assert_eq!(recorded(root), Release::parse("0.4.0-alpha.1"));
        std::fs::write(root.join("VERSION"), "0.4.0 and more\n").unwrap();
        assert_eq!(recorded(root), None);
    }

    #[test]
    fn revisions_are_short_hex() {
        assert!(short_revision("0123abc"));
        assert!(short_revision("0123456789ab"));
        for bad in ["", "0123ab", "0123ABC", "0123abg", "main", &"a".repeat(41)] {
            assert!(!short_revision(bad), "{bad}");
        }
    }
}
