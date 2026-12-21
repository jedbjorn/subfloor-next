//! Support only the two standalone Linux layouts the operator can explicitly
//! authorize. Filesystem checks bind intent to an installation. They cannot
//! authenticate a publisher or protect against a hostile runtime account.
use crate::{
    Config,
    runner::{self, process},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::time::timeout;

pub(super) struct Install {
    pub fingerprint: String,
    pub version: String,
    binary: File,
    home: PathBuf,
    root: PathBuf,
    target: PathBuf,
    provider: &'static str,
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let n = parts.next()?;
        *part = n.parse().ok()?;
        if part.to_string() != n {
            return None;
        }
    }
    parts.next().is_none().then_some(result)
}

fn trusted(path: &Path, home: &Path, uid: u32) -> Result<()> {
    // In a user namespace the filesystem root and sticky /tmp can have
    // an unmapped owner. Never accept that exception inside HOME.
    let system = Path::new("/").metadata()?.uid();
    for parent in path.ancestors() {
        let meta = parent.symlink_metadata()?;
        let root = !parent.starts_with(home)
            && (meta.uid() == 0
                || (meta.uid() == system
                    && (parent == Path::new("/") || parent == Path::new("/tmp"))));
        ensure!(meta.is_dir() && (root || meta.uid() == uid));
        ensure!(meta.mode() & 0o022 == 0 || (root && meta.mode() & 0o1000 != 0));
    }
    Ok(())
}

fn identity(hash: &mut Sha256, meta: &fs::Metadata) {
    for number in [
        meta.dev(),
        meta.ino(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
    ] {
        hash.update(number.to_le_bytes());
    }
}

fn link(path: &Path, uid: u32, hash: &mut Sha256) -> Result<PathBuf> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_symlink() && meta.uid() == uid && meta.nlink() == 1);
    identity(hash, &meta);
    Ok(path.read_link()?)
}

// The runners spawn a bare launcher name through PATH. Resolve it the same way
// so the default SF_CLAUDE=claude can match the official ~/.local/bin launcher.
fn launcher(path: &Path) -> PathBuf {
    resolve(path, &env::var_os("PATH").unwrap_or_default())
}

fn resolve(path: &Path, search: &std::ffi::OsStr) -> PathBuf {
    if path.components().count() != 1 {
        return path.to_owned();
    }
    env::split_paths(search)
        .map(|dir| dir.join(path))
        .find(|candidate| candidate.is_absolute() && candidate.is_file())
        .unwrap_or_else(|| path.to_owned())
}

pub(super) fn open(cfg: &Config, provider: &str) -> Result<Install> {
    ensure!(super::allowed(provider));
    // SAFETY: these system calls have no arguments or preconditions.
    let uid = unsafe { libc::geteuid() };
    ensure!(uid != 0 && uid == unsafe { libc::getuid() });
    let home = PathBuf::from(env::var_os("HOME").context("home")?);
    ensure!(home.is_absolute() && home.parent().is_some() && home.canonicalize()? == home);
    let mut hash = Sha256::new();
    let bin = home.join(".local/bin");
    trusted(&bin, &home, uid)?;
    let (provider, root, target, release) = if provider == "codex" {
        let launcher = launcher(&cfg.codex);
        ensure!(launcher == bin.join("codex"));
        let root = home.join(".codex/packages/standalone");
        trusted(&root, &home, uid)?;
        ensure!(link(&launcher, uid, &mut hash)? == root.join("current/bin/codex"));
        let current = link(&root.join("current"), uid, &mut hash)?;
        ensure!(current.parent() == Some(root.join("releases").as_path()));
        let release = current
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.strip_suffix(&format!("-{}-unknown-linux-musl", env::consts::ARCH)))
            .context("platform")?
            .to_owned();
        ("codex", root, current.join("bin/codex"), release)
    } else {
        let launcher = launcher(&cfg.claude);
        ensure!(provider == "claude" && launcher == bin.join("claude"));
        let root = home.join(".local/share/claude");
        let target = link(&launcher, uid, &mut hash)?;
        ensure!(target.parent() == Some(root.join("versions").as_path()));
        let release = target
            .file_name()
            .and_then(|v| v.to_str())
            .context("version")?
            .to_owned();
        ("claude", root, target, release)
    };
    version(&release).context("stable version")?;
    trusted(target.parent().context("parent")?, &home, uid)?;
    let mut binary = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&target)?;
    let meta = binary.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == uid && meta.nlink() == 1 && meta.mode() & 0o6122 == 0o100
    );
    let mut header = [0; 4];
    binary.read_exact(&mut header)?;
    ensure!(&header == b"\x7fELF");
    identity(&mut hash, &meta);
    hash.update(target.as_os_str().as_encoded_bytes());
    Ok(Install {
        provider,
        home,
        root,
        target,
        binary,
        version: release,
        fingerprint: format!("{:x}", hash.finalize()),
    })
}

impl Install {
    // Other clients are outside this daemon's queue. Refuse an observed live
    // CLI from the same native installation, including an older release.
    pub fn reserve(&self) -> Result<File> {
        let lock = File::open(&self.root)?;
        // SAFETY: the file stays open across all probes and the native command.
        ensure!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0);
        for process in fs::read_dir("/proc")?.flatten() {
            if process.file_name().to_string_lossy().parse::<u32>().is_ok()
                && let Ok(exe) = process.path().join("exe").read_link()
            {
                ensure!(!exe.starts_with(&self.root));
            }
        }
        Ok(lock)
    }

    fn command(&self, arg: &str, cwd: &Path) -> tokio::process::Command {
        let update = arg == "update";
        let mut cmd = process::harness_command(Path::new("/usr/bin/bwrap"), cwd);
        cmd.args(["--die-with-parent", "--unshare-pid"]);
        for path in [
            "/usr/lib",
            "/usr/lib64",
            "/lib",
            "/lib64",
            "/etc/ld.so.cache",
        ] {
            if Path::new(path).exists() {
                cmd.args(["--ro-bind", path, path]);
            }
        }
        if !update || env::var_os("SF_HARNESS_UPDATES_OFFLINE").is_some() {
            cmd.arg("--unshare-net");
        } else {
            for path in [
                "/etc/ssl/certs",
                "/usr/share/ca-certificates",
                "/etc/resolv.conf",
                "/etc/hosts",
                "/etc/nsswitch.conf",
            ] {
                if Path::new(path).exists() {
                    cmd.args(["--ro-bind", path, path]);
                }
            }
        }
        if update {
            // Only expose the standalone install and its launcher directory.
            // Never mount project checkouts, profiles or the real CLI homes.
            for path in [&self.root, &self.home.join(".local/bin")] {
                cmd.arg("--bind").arg(path).arg(path);
            }
            cmd.env("HOME", &self.home);
        } else {
            cmd.env("HOME", cwd);
        }
        // Pin execution to the open file through Bubblewrap's mount setup.
        let fd = self.binary.as_raw_fd();
        // SAFETY: only fcntl on a live file descriptor in the child after fork.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd.args(["--proc", "/proc", "--dev", "/dev"])
            .arg("--bind")
            .arg(cwd)
            .arg(cwd)
            .arg("--ro-bind")
            .arg(format!("/proc/self/fd/{fd}"))
            .arg(&self.target)
            .arg("--chdir")
            .arg(cwd)
            .arg("--")
            .arg(&self.target)
            .arg(arg)
            .env("TMPDIR", cwd)
            .env("XDG_RUNTIME_DIR", cwd)
            .env("PATH", "/usr/bin:/bin");
        cmd
    }

    async fn probe(&self, arg: &str) -> Result<String> {
        let scratch = process::scratch()?;
        let mut cmd = self.command(arg, scratch.path());
        timeout(Duration::from_secs(8), process::output(&mut cmd, 65536)).await?
    }

    pub async fn update(&self) -> Result<bool> {
        let scratch = process::scratch()?;
        let mut cmd = self.command("update", scratch.path());
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let _group = process::ProcessGroup(child.id().context("child")? as i32);
        Ok(timeout(Duration::from_secs(90), child.wait())
            .await??
            .success())
    }

    pub async fn check(&self) -> Result<()> {
        let v = version(&self.version).context("version")?;
        let report = self.probe("--version").await?;
        let help = self.probe("--help").await?;
        let command = |name: &str| {
            help.lines()
                .any(|line| line.split_whitespace().next() == Some(name))
        };
        if self.provider == "codex" {
            ensure!(
                v[0] == 0
                    && v >= [0, 178, 0]
                    && report.trim() == format!("codex-cli {}", self.version)
            );
            ensure!(command("app-server") && command("features") && command("update"));
        } else {
            ensure!(
                v[0] == 2
                    && v >= [2, 1, 353]
                    && report.trim() == format!("{} (Claude Code)", self.version)
            );
            ensure!(command("update|upgrade") || command("update"));
            ensure!(
                runner::CLAUDE_REQUIRED
                    .iter()
                    .all(|option| help.contains(option))
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_launcher_names_resolve_through_the_search_path_only() {
        let dir = env::temp_dir().join(format!("sf-launcher-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("claude"), "").unwrap();
        let search = env::join_paths(["relative", dir.to_str().unwrap()]).unwrap();
        assert_eq!(resolve(Path::new("claude"), &search), dir.join("claude"));
        assert_eq!(resolve(Path::new("codex"), &search), Path::new("codex"));
        let absolute = Path::new("/opt/claude");
        assert_eq!(resolve(absolute, &search), absolute);
        fs::remove_dir_all(&dir).unwrap();
    }
}
