//! Push one approved tree to a new `sf/` branch from a sandboxed child, like
//! the bundle export: a scratch bare repository borrows the project's objects
//! read-only, so the project's config, hooks and includes are never read.
//! The child alone has the network, pushes one commit to `refs/heads/sf/*`
//! of the bound repository without force, and gets the token on a pipe.
use crate::{runner::process, vault::Secret};
use std::{
    ffi::OsString,
    io::Write as _,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;
use uuid::Uuid;

/// The descriptor the push child reads its one credential from.
const TOKEN_FD: i32 = 3;

/// `sf/` and a lowercase slug: the only branches the host ever pushes.
pub(crate) fn valid_branch(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("sf/") else {
        return false;
    };
    (1..=63).contains(&rest.len())
        && rest
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !rest.ends_with('-')
        && rest
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The branch for a run, named from the work, never from a person:
/// `sf/b<run>-<slug>` for a Build and `sf/s<run>-<slug>` for a sprint.
pub(crate) fn branch(kind: &str, run: Uuid, title: &str) -> String {
    let prefix = if kind == "sprint" { 's' } else { 'b' };
    let id = run.simple().to_string();
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("sf/{prefix}{}", &id[..8])
    } else {
        format!("sf/{prefix}{}-{slug}", &id[..8])
    }
}

/// `<commit>:refs/heads/sf/...`. Never a leading `+`, never another namespace.
pub(crate) fn refspec(commit: &str, branch: &str) -> Option<String> {
    (matches!(commit.len(), 40 | 64)
        && commit.bytes().all(|c| c.is_ascii_hexdigit())
        && valid_branch(branch))
    .then(|| format!("{commit}:refs/heads/{branch}"))
}

pub(crate) struct Approved<'a> {
    pub path: &'a Path,
    pub base: &'a str,
    pub tree: &'a str,
    pub diff: &'a str,
    pub when: i64,
}

pub(crate) enum Failure {
    Rebuild,
    Exists,
    Refused,
    Push,
}

impl Failure {
    pub(crate) fn message(&self, branch: &str) -> String {
        match self {
            Failure::Rebuild => "Couldn't rebuild the approved tree from the project's own Git objects. Use the bundle or patch below.".into(),
            Failure::Exists => format!("{branch} already exists on GitHub with other commits. Delete that branch on GitHub, then try again."),
            Failure::Refused => "GitHub refused the branch. Check the repository's rules for sf/ branches.".into(),
            Failure::Push => "Couldn't push to GitHub. Check the server's GitHub sign-in or the project's GitHub token, and its network.".into(),
        }
    }
}

/// Where the push goes: GitHub over HTTPS, or a scratch server's own
/// `file://` stand-in for tests. Never anything else.
pub(super) struct Remote {
    pub url: String,
    pub protocol: &'static str,
    pub bind: Option<PathBuf>,
}

pub(super) fn remote(repository: &str) -> Option<Remote> {
    if !super::broker::valid_repository(repository) {
        return None;
    }
    let scratch = std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1");
    if let (true, Some(root)) = (scratch, std::env::var_os("SF_GITHUB_GIT_URL")) {
        let root = root.to_str()?.strip_prefix("file://")?;
        let dir = Path::new(root);
        if !dir.is_absolute() || root.ends_with('/') || !dir.is_dir() {
            return None;
        }
        return Some(Remote {
            url: format!("file://{root}/{repository}.git"),
            protocol: "file",
            bind: Some(dir.to_owned()),
        });
    }
    Some(Remote {
        url: format!("https://github.com/{repository}.git"),
        protocol: "https",
        bind: None,
    })
}

/// The sandbox, before `--` and the script. Only the system's programs,
/// libraries, name service and CA files; the project's objects read-only
/// with their alternates masked; a bounded private work directory.
fn sandbox(objects: &Path, remote: Option<&Path>) -> Vec<OsString> {
    sandbox_with(objects, remote.into_iter().collect::<Vec<_>>().as_slice())
}

/// The same sandbox with more host directories bound read-write at their
/// own paths: the test remote, or the host fetch's scratch repository.
pub(super) fn sandbox_with(objects: &Path, binds: &[&Path]) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--unshare-all",
        "--share-net",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--setenv",
        "HOME",
        "/work",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    for path in [
        "/bin",
        "/lib",
        "/lib64",
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/usr/libexec",
        "/usr/share/ca-certificates",
        "/usr/share/pki",
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/pki",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/host.conf",
        "/etc/gai.conf",
    ] {
        args.extend(["--ro-bind-try", path, path].map(OsString::from));
    }
    args.extend(["--proc", "/proc", "--dev", "/dev", "--ro-bind"].map(OsString::from));
    args.push(objects.into());
    args.extend(
        [
            "/objects",
            "--tmpfs",
            "/objects/info",
            "--remount-ro",
            "/objects/info",
        ]
        .map(OsString::from),
    );
    for dir in binds {
        args.extend([OsString::from("--bind"), (*dir).into(), (*dir).into()]);
    }
    args.extend(
        [
            "--size",
            "134217728",
            "--tmpfs",
            "/work",
            "--chdir",
            "/work",
            "--remount-ro",
            "/",
        ]
        .map(OsString::from),
    );
    args
}

/// A pipe holding the token, its write end already closed. Both ends are
/// close-on-exec, so no other child the server starts can inherit it.
pub(super) fn token_pipe(token: &Secret) -> std::io::Result<OwnedFd> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills both descriptors on success; each is owned once.
    let (read, write) = unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    let mut write = std::fs::File::from(write);
    // A token is far below the pipe's buffer: the write never blocks.
    write.write_all(token.expose().as_bytes())?;
    drop(write);
    Ok(read)
}

/// A bubblewrap child with the push limits that inherits `pipe` as its
/// descriptor 3 and nothing else of the server's.
pub(super) fn child(pipe: &OwnedFd) -> tokio::process::Command {
    let mut cmd = process::command(Path::new("/usr/bin/bwrap"), Path::new("/"));
    process::push_limits(&mut cmd);
    let raw = pipe.as_raw_fd();
    // SAFETY: only dup2 and fcntl, async-signal-safe, on a descriptor this
    // process owns until after spawn. The copy at 3 is not close-on-exec.
    unsafe {
        cmd.pre_exec(move || {
            if raw == TOKEN_FD {
                let flags = libc::fcntl(raw, libc::F_GETFD);
                if flags < 0 || libc::fcntl(raw, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(raw, TOKEN_FD) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}

/// Push the approved tree as one commit on `branch`. Returns the commit ID.
pub(crate) async fn push(
    approved: &Approved<'_>,
    repository: &str,
    branch: &str,
    message: &str,
    token: &Secret,
) -> Result<String, Failure> {
    let Approved {
        path,
        base,
        tree,
        diff,
        when,
    } = *approved;
    if !(matches!(base.len(), 40 | 64)
        && base.len() == tree.len()
        && base
            .bytes()
            .chain(tree.bytes())
            .all(|b| b.is_ascii_hexdigit())
        && valid_branch(branch)
        && message.len() <= 64 * 1024)
    {
        return Err(Failure::Rebuild);
    }
    let remote = remote(repository).ok_or(Failure::Push)?;
    let objects = path.join(".git/objects");
    let info = objects.join("info");
    if tokio::fs::canonicalize(&info).await.ok().as_ref() != Some(&info) {
        return Err(Failure::Rebuild);
    }
    let pipe = token_pipe(token).map_err(|_| Failure::Push)?;
    let mut cmd = child(&pipe);
    cmd.args(sandbox(&objects, remote.bind.as_deref()))
        .args([
            "--",
            "/bin/sh",
            "-eu",
            "-c",
            include_str!("../runner/push.sh"),
            "push",
        ])
        .args([
            base,
            tree,
            &when.to_string(),
            branch,
            &remote.url,
            remote.protocol,
            message,
        ]);
    let run = process::execute(&mut cmd, diff.as_bytes(), |pipe| {
        process::capture(pipe, 64 * 1024)
    });
    let result = timeout(Duration::from_secs(180), run).await;
    drop(cmd);
    drop(pipe);
    let Ok(Ok((status, out, _))) = result else {
        return Err(Failure::Push);
    };
    match status.code() {
        Some(0) => {}
        Some(10) => return Err(Failure::Rebuild),
        Some(20) => return Err(Failure::Exists),
        Some(23) => return Err(Failure::Refused),
        _ => return Err(Failure::Push),
    }
    let text = String::from_utf8_lossy(&out.bytes);
    let commit = text.lines().next().unwrap_or_default();
    refspec(commit, branch).ok_or(Failure::Push)?;
    Ok(commit.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_come_from_the_work() {
        let run = Uuid::parse_str("0123abcd-0000-4000-8000-000000000000").unwrap();
        assert_eq!(
            branch("build", run, "Fix add() — returns a-b!"),
            "sf/b0123abcd-fix-add-returns-a-b"
        );
        assert_eq!(
            branch("sprint", run, "Import reader"),
            "sf/s0123abcd-import-reader"
        );
        assert_eq!(branch("build", run, "  ‼ "), "sf/b0123abcd");
        let long = branch("build", run, &"word ".repeat(40));
        assert!(valid_branch(&long) && long.len() <= 3 + 10 + 40, "{long}");
        for title in [
            "../../main",
            "refs/heads/main",
            "+main",
            "Ünïcødé ✓",
            "a\nb",
        ] {
            assert!(valid_branch(&branch("build", run, title)), "{title}");
        }
    }

    #[test]
    fn the_refspec_targets_only_sf_branches_without_force() {
        let commit = "a".repeat(40);
        assert_eq!(
            refspec(&commit, "sf/b0123abcd-x").unwrap(),
            format!("{commit}:refs/heads/sf/b0123abcd-x")
        );
        for branch in [
            "main",
            "sf/",
            "sf/X",
            "sf/-x",
            "sf/x-",
            "sf/x/y",
            "sf/x..y",
            "sf/x y",
            "+sf/x",
            "refs/heads/sf/x",
            "sf/x:refs/heads/main",
            &format!("sf/{}", "x".repeat(64)),
        ] {
            assert!(refspec(&commit, branch).is_none(), "{branch}");
        }
        assert!(refspec("+aaaa", "sf/x").is_none());
        assert!(refspec(&"g".repeat(40), "sf/x").is_none());
        assert!(refspec(&"b".repeat(64), "sf/x").is_some());
    }

    #[test]
    fn the_sandbox_has_network_but_no_project_config() {
        let objects = Path::new("/srv/project/.git/objects");
        let args: Vec<String> = sandbox(objects, None)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let joined = args.join(" ");
        assert!(joined.starts_with("--unshare-all --share-net --unshare-user --disable-userns"));
        assert!(joined.contains("--clearenv"));
        assert!(
            joined.contains("--ro-bind /srv/project/.git/objects /objects --tmpfs /objects/info")
        );
        assert!(!joined.contains("/srv/project/.git/config") && !joined.contains("hooks"));
        assert!(!args.iter().any(|a| a == "--bind" || a.starts_with("/home")));
        assert!(joined.ends_with("--chdir /work --remount-ro /"));
        let test = sandbox(objects, Some(Path::new("/tmp/remote")));
        assert!(
            test.windows(3)
                .any(|w| w[0] == "--bind" && w[1] == "/tmp/remote")
        );
    }

    #[test]
    fn the_remote_is_github_unless_a_scratch_server_says_otherwise() {
        // Unit tests never set SF_SCRATCH_SERVER: the override is ignored.
        let remote = remote("example/calculator").unwrap();
        assert_eq!(remote.url, "https://github.com/example/calculator.git");
        assert_eq!(remote.protocol, "https");
        assert!(remote.bind.is_none());
        assert!(super::remote("example/../x").is_none());
    }

    #[test]
    fn the_token_travels_in_a_pipe_that_no_other_child_inherits() {
        let token = Secret::for_tests("sample-token-value");
        let read = token_pipe(&token).unwrap();
        let flags = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_GETFD) };
        assert!(flags & libc::FD_CLOEXEC != 0);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(read), &mut text).unwrap();
        assert_eq!(text, "sample-token-value");
    }
}
