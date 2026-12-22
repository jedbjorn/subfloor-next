//! Keep disposable runner files separate from durable worktrees and profiles.
//! A killed process cannot run TempDir's destructor. The next exclusive owner
//! recovers the same private directories before any worker can start.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, Permissions},
    io::ErrorKind,
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::OnceLock,
};

struct Directory {
    path: PathBuf,
    file: File,
    prefix: &'static str,
}

struct Roots {
    state: PathBuf,
    runner: Directory,
    drive: Directory,
}
static ROOTS: OnceLock<Roots> = OnceLock::new();

/// The daemon's canonical state directory, once the runner has recovered it.
pub(crate) fn state() -> Option<&'static Path> {
    ROOTS.get().map(|roots| roots.state.as_path())
}

// The daemon has one canonical state directory and holds the PostgreSQL
// advisory lock when jobs::recover calls this, before serving any requests.
pub(crate) fn recover(state: &Path) -> Result<()> {
    ensure!(ROOTS.get().is_none(), "Runner scratch already initialized");
    let roots = Roots {
        state: state.to_owned(),
        runner: Directory::open(state, "runner-scratch", "work-")?,
        drive: Directory::open(state, "drive-workspaces", "candidate-")?,
    };
    roots.runner.sweep()?;
    roots.drive.sweep()?;
    ensure!(
        ROOTS.set(roots).is_ok(),
        "Runner scratch already initialized"
    );
    Ok(())
}

impl Directory {
    fn open(state: &Path, name: &str, prefix: &'static str) -> Result<Self> {
        let path = state.join(name);
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&path)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)
            .with_context(|| format!("Cannot open private {name} directory"))?;
        let meta = file.metadata()?;
        // Older Live drive roots inherited the host umask inside private state.
        let forbidden = if name == "drive-workspaces" {
            0o022
        } else {
            0o077
        };
        ensure!(
            meta.uid() == state.metadata()?.uid() && meta.mode() & forbidden == 0,
            "Check {name} ownership and permissions"
        );
        let root = Self { path, file, prefix };
        let worktrees = state.join("worktrees").canonicalize()?;
        ensure!(
            root.anchor().canonicalize()? == root.path && !worktrees.starts_with(&root.path),
            "Invalid {name} directory"
        );
        Ok(root)
    }

    fn anchor(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
    }

    fn sweep(&self) -> Result<()> {
        let owner = self.file.metadata()?.uid();
        for entry in fs::read_dir(self.anchor())? {
            let entry = entry?;
            let name = entry.file_name();
            if name
                .to_str()
                .and_then(|n| n.strip_prefix(self.prefix))
                .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
            {
                let meta = entry.metadata()?;
                if meta.is_dir() && meta.uid() == owner {
                    fs::remove_dir_all(entry.path())?;
                }
            }
        }
        Ok(())
    }

    fn create(&'static self) -> Result<Scratch> {
        let guard = tempfile::Builder::new()
            .prefix(self.prefix)
            .rand_bytes(6)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(self.anchor())?;
        // TempDir removes through the pinned parent. Children need a real
        // absolute cwd because the host descriptor closes on exec.
        let path = guard.path().canonicalize()?;
        ensure!(
            path.parent() == Some(&self.path),
            "Runner scratch directory moved"
        );
        Ok(Scratch {
            path,
            _guard: guard,
        })
    }
}

pub(crate) struct Scratch {
    path: PathBuf,
    _guard: tempfile::TempDir,
}

impl Scratch {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

pub(crate) fn create() -> Result<Scratch> {
    // Unit tests run without a daemon or shared state directory.
    #[cfg(test)]
    if ROOTS.get().is_none() {
        let guard = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()?;
        return Ok(Scratch {
            path: guard.path().to_owned(),
            _guard: guard,
        });
    }
    ROOTS
        .get()
        .context("Runner scratch unavailable")?
        .runner
        .create()
}

pub(super) fn drive() -> Result<Scratch> {
    ROOTS
        .get()
        .context("Live drive scratch unavailable")?
        .drive
        .create()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn recovery_never_follows_replaced_roots_or_nested_links() -> Result<()> {
        let state = tempfile::tempdir()?;
        let state = state.path().canonicalize()?;
        let durable = state.join("worktrees");
        fs::create_dir(&durable)?;
        let saved = durable.join("work-Ah1d33");
        fs::create_dir(&saved)?;
        fs::write(saved.join("source"), "keep")?;
        let root = Directory::open(&state, "runner-scratch", "work-")?;
        assert_eq!(root.file.metadata()?.mode() & 0o777, 0o700);
        let abandoned = root.path.join("work-yK203f");
        fs::create_dir(&abandoned)?;
        symlink(&durable, abandoned.join("nested"))?;
        symlink(&durable, root.path.join("work-up884b"))?;
        fs::create_dir(root.path.join("work-unrelated"))?;
        let original = state.join("renamed");
        fs::rename(&root.path, &original)?;
        symlink(&durable, &root.path)?;
        assert!(Directory::open(&state, "runner-scratch", "work-").is_err());
        root.sweep()?;
        assert!(!original.join("work-yK203f").exists());
        assert!(original.join("work-up884b").is_symlink());
        assert!(original.join("work-unrelated").is_dir());
        assert_eq!(fs::read_to_string(saved.join("source"))?, "keep");
        Ok(())
    }
}
