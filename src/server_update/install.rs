//! What this server was started from, read once at startup.
//!
//! - A release archive runs `bin/subfloord`; its version is the release
//!   tag the package script wrote to `VERSION` (the crate version if missing).
//! - A clone runs `target/{debug,release}/subfloord`; its version is the
//!   crate version plus the checkout's revision when the server started.
//!   It follows published releases like an archive, by their tags: commits on
//!   its branch that no release has are never offered.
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
    /// No remote to fetch a release from.
    Remote,
    /// The checkout has commits of its own that the newer release lacks.
    Diverged,
    /// The release's tag could not be fetched.
    Unreachable,
}

/// A release a clone can go to: its version, its commit and how many
/// commits it is ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub version: Release,
    pub commit: String,
    pub commits: u32,
}

/// Where the host keeps the tags of releases it looked at, apart from the
/// person's own tags, which it never writes.
const RELEASES: &str = "refs/subfloor/release";

/// Compare a checkout with a published release at least as new as what it
/// was built from. None when the checkout already contains it.
pub async fn clone_target(
    root: &Path,
    version: &Release,
    current: &Release,
) -> Result<Option<Target>, CloneProblem> {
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
    // The branch's own remote, else origin, else the only one there is.
    let remotes = run(git(&["remote"])).await.unwrap_or_default();
    let remotes: Vec<&str> = remotes.lines().filter(|r| !r.starts_with('-')).collect();
    let branch = run(git(&["symbolic-ref", "-q", "--short", "HEAD"])).await;
    let tracked = match &branch {
        Some(b) => run(git(&["config", "--get", &format!("branch.{b}.remote")])).await,
        None => None,
    };
    let remote = remotes
        .iter()
        .find(|r| Some(**r) == tracked.as_deref())
        .or_else(|| remotes.iter().find(|r| **r == "origin"))
        .or(remotes.first())
        .ok_or(CloneProblem::Remote)?;
    // A fork may lack the tag: the project's own repository has it.
    let tag = version.tag();
    let reference = format!("{RELEASES}/{tag}");
    let refspec = format!("+refs/tags/{tag}:{reference}");
    let home = super::release::repository().map(|r| format!("https://github.com/{r}.git"));
    let mut fetched = false;
    for source in [Some((*remote).to_owned()), home].into_iter().flatten() {
        let fetch = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--",
            &source,
            &refspec,
        ];
        if run(git(&fetch)).await.is_some() {
            fetched = true;
            break;
        }
    }
    if !fetched {
        return Err(CloneProblem::Unreachable);
    }
    let commit = run(git(&["rev-parse", &format!("{reference}^{{commit}}")]))
        .await
        .filter(|c| short_revision(&c[..c.len().min(40)]))
        .ok_or(CloneProblem::Unreachable)?;
    let count = |args: Vec<String>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let run = run(git(&args));
        async move { run.await?.parse::<u32>().ok() }
    };
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let commits = count(words(&["rev-list", "--count", &commit, "--not", "HEAD"]))
        .await
        .ok_or(CloneProblem::Unreachable)?;
    // At this release or past it.
    if commits == 0 {
        return Ok(None);
    }
    // What only this checkout has: not in the release nor in an earlier one,
    // also when it is on a fork's branch. Updating would leave it out.
    let mut own = words(&["rev-list", "--count", "HEAD", "--not", &commit]);
    own.extend([format!("--glob={RELEASES}/*"), "--tags=v[0-9]*".into()]);
    match count(own).await {
        Some(0) => Ok(Some(Target {
            version: version.clone(),
            commit,
            commits,
        })),
        // Built from this very version and changed since: nothing is newer.
        Some(_) if version == current => Ok(None),
        Some(_) => Err(CloneProblem::Diverged),
        None => Err(CloneProblem::Unreachable),
    }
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

    #[tokio::test]
    async fn a_forks_own_commits_are_never_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (fork, tree) = (dir.path().join("fork"), dir.path().join("tree"));
        let git = |at: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(at)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} {out:?}");
        };
        let commit = |at: &Path, text: &str| {
            git(at, &["commit", "-q", "--allow-empty", "-m", text]);
        };
        git(dir.path(), &["init", "-q", "-b", "main", "fork"]);
        commit(&fork, "One");
        git(&fork, &["tag", "v0.4.0-alpha.1"]);
        git(dir.path(), &["clone", "-q", "fork", "tree"]);
        git(&fork, &["checkout", "-q", "-b", "release"]);
        commit(&fork, "Two");
        git(&fork, &["tag", "v0.4.0-alpha.2"]);
        git(&fork, &["checkout", "-q", "main"]);
        let version = |s: &str| Release::parse(s).unwrap();
        let (old, new) = (version("0.4.0-alpha.1"), version("0.4.0-alpha.2"));
        let found = clone_target(&tree, &new, &old).await.unwrap().unwrap();
        assert_eq!((found.version, found.commits), (new.clone(), 1));
        // The person's own change, pushed to the fork this install came from.
        commit(&fork, "Own change");
        git(&tree, &["pull", "-q", "--ff-only"]);
        assert_eq!(
            clone_target(&tree, &new, &old).await,
            Err(CloneProblem::Diverged)
        );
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
