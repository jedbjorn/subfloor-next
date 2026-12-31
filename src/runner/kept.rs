//! Folders that stay between the checks and jobs of one project, so what is
//! compiled once is used again. Each belongs to one check or job at a time
//! and never to another project. A dependency bot's code gets none.
use super::{git, keep, process, scratch};
use anyhow::{Result, ensure};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::SystemTime,
};
use uuid::Uuid;

pub(crate) const FOLDER: &str = "kept-builds";
/// For one project. A check or job beyond these gets a fresh copy.
const MOST: usize = 4;
/// Written at each use: how long a folder has been unused.
const USED: &str = "used";

static BUSY: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

/// One kept folder, nobody else's until this is dropped.
struct Slot(PathBuf);

impl Slot {
    fn take(path: PathBuf) -> Option<Self> {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = busy.insert(path.clone());
        // Built only when it is ours: dropping one locks BUSY and frees it.
        fresh.then(|| Self(path))
    }

    /// The lowest free number, so the first ones stay warm and the others
    /// become the longest unused.
    fn free(project: &Path) -> Option<Self> {
        (1..=MOST).find_map(|n| Self::take(project.join(n.to_string())))
    }

    /// Exactly the files of `tree`, with the compiled code of earlier runs.
    async fn fill(&self, checkout: &git::Checkout, tree: &str) -> Result<PathBuf> {
        let dir = self.0.join("checkout");
        fs::create_dir_all(&self.0)?;
        fs::write(self.0.join(USED), "")?;
        if dir.is_dir() {
            let renewed = async {
                git::renew_copy(&checkout.path, tree, &dir).await?;
                ensure!(checkout.copy_matches(&dir, tree).await?, "it differs");
                anyhow::Ok(())
            };
            match renewed.await {
                Ok(()) => return Ok(dir),
                Err(e) => eprintln!("A kept build folder starts over: {e:#}"),
            }
            keep::clear(&dir).await?;
        }
        fs::create_dir(&dir)?;
        git::task_copy(&checkout.path, tree, &dir).await?;
        Ok(dir)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        busy.remove(&self.0);
    }
}

/// The files of one tree for one check or job, until this is dropped.
pub(super) struct Folder {
    pub dir: PathBuf,
    _slot: Option<Slot>,
    _scratch: Option<scratch::Scratch>,
}

impl Folder {
    /// `project`: whose kept folders to use. None: a fresh copy that goes.
    pub async fn new(project: Option<Uuid>, checkout: &git::Checkout, tree: &str) -> Result<Self> {
        let slot = project
            .zip(scratch::state())
            .and_then(|(id, state)| Slot::free(&state.join(FOLDER).join(id.to_string())));
        if let Some(slot) = slot {
            return Ok(Self {
                dir: slot.fill(checkout, tree).await?,
                _slot: Some(slot),
                _scratch: None,
            });
        }
        let scratch = process::scratch()?;
        let dir = scratch.path().join("checkout");
        fs::create_dir(&dir)?;
        git::task_copy(&checkout.path, tree, &dir).await?;
        Ok(Self {
            dir,
            _slot: None,
            _scratch: Some(scratch),
        })
    }
}

/// Take kept folders away, the longest unused first, until the rest fits
/// `limit`: of one project, or of all together. One in use stays. Returns the
/// bytes that went.
pub(crate) async fn trim(project: Option<Uuid>, limit: u64) -> Result<u64> {
    let Some(root) = scratch::state().map(|state| state.join(FOLDER)) else {
        return Ok(0);
    };
    let projects = match project {
        Some(id) => vec![root.join(id.to_string())],
        None => folders(&root),
    };
    tokio::task::spawn_blocking(move || trim_in(&projects, limit)).await?
}

fn trim_in(projects: &[PathBuf], limit: u64) -> Result<u64> {
    let mut kept: Vec<(SystemTime, PathBuf, u64)> = projects
        .iter()
        .flat_map(|project| folders(project))
        .map(|path| {
            let used = fs::metadata(path.join(USED)).and_then(|m| m.modified());
            let bytes = size(&path);
            (used.unwrap_or(SystemTime::UNIX_EPOCH), path, bytes)
        })
        .collect();
    kept.sort();
    let mut left: u64 = kept.iter().map(|k| k.2).sum();
    let mut freed = 0;
    for (_, path, bytes) in kept {
        if left <= limit {
            break;
        }
        let Some(slot) = Slot::take(path) else {
            continue;
        };
        scratch::remove(&slot.0)?;
        left -= bytes;
        freed += bytes;
    }
    Ok(freed)
}

fn folders(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// What a file or folder takes on the disk. Cargo links its results to a
/// second name: each counts once. Links to elsewhere are not followed.
pub(crate) fn size(path: &Path) -> u64 {
    let (mut bytes, mut seen, mut next) = (0, HashSet::new(), vec![path.to_owned()]);
    while let Some(path) = next.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.nlink() > 1 && !meta.is_dir() && !seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        bytes += meta.blocks() * 512;
        if meta.is_dir() {
            let inside = fs::read_dir(&path).into_iter().flatten().flatten();
            next.extend(inside.map(|entry| entry.path()));
        }
    }
    bytes
}

/// Cargo's build folders in a checkout people or agents work in: named
/// `target`, ignored by Git and with the tag Cargo puts there.
pub(crate) async fn built(checkout: &Path) -> Result<Vec<PathBuf>> {
    // Its settings can make Git answer for another folder, and a link lead
    // there: only what is really inside counts.
    let checkout = checkout.canonicalize()?;
    let tagged = git::tagged(git::git(&checkout), &checkout).await?;
    Ok(tagged
        .into_iter()
        .map(|name| checkout.join(name))
        .filter(|dir| {
            dir.canonicalize().is_ok_and(|real| real.as_path() == dir)
                && dir.file_name().is_some_and(|name| name == "target")
                && fs::read_to_string(dir.join(git::CACHE))
                    .is_ok_and(|tag| tag.contains("created by cargo"))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Fixture {
        _root: tempfile::TempDir,
        checkout: git::Checkout,
        project: PathBuf,
    }

    impl Fixture {
        async fn new() -> Result<Self> {
            let root = tempfile::tempdir()?;
            let repo = root.path().join("repo");
            fs::create_dir(&repo)?;
            git::initialize(&repo).await?;
            fs::write(repo.join(".gitignore"), "target/\n*.log\n/.env\n")?;
            fs::write(repo.join("same"), "same")?;
            Ok(Self {
                checkout: git::Checkout {
                    path: repo,
                    base: String::new(),
                },
                project: root.path().join("kept/project"),
                _root: root,
            })
        }

        async fn tree(&self, changed: &str) -> Result<String> {
            fs::write(self.checkout.path.join("changed"), changed)?;
            self.checkout.snapshot().await
        }
    }

    #[tokio::test]
    async fn the_next_run_gets_its_own_files_and_only_the_compiled_code_of_the_last() -> Result<()>
    {
        let on = Fixture::new().await?;
        let one = on.tree("one").await?;
        let slot = Slot::free(&on.project).unwrap();
        let dir = slot.fill(&on.checkout, &one).await?;
        fs::create_dir_all(dir.join("target/debug"))?;
        fs::write(dir.join("target/CACHEDIR.TAG"), "tag")?;
        fs::write(dir.join("target/debug/object"), "compiled")?;
        // What an earlier run left, changed or replaced is not under test.
        fs::write(dir.join(".env"), "left")?;
        fs::write(dir.join("run.log"), "left")?;
        fs::create_dir(dir.join("new"))?;
        fs::write(dir.join("new/file"), "left")?;
        let old = SystemTime::now() - Duration::from_secs(3600);
        let same = fs::File::options().write(true).open(dir.join("same"))?;
        same.set_modified(old)?;
        fs::write(dir.join("changed"), "tampered")?;

        let two = on.tree("two").await?;
        assert_eq!(slot.fill(&on.checkout, &two).await?, dir);
        assert_eq!(fs::read_to_string(dir.join("changed"))?, "two");
        assert_eq!(fs::metadata(dir.join("same"))?.modified()?, old);
        assert_eq!(
            fs::read_to_string(dir.join("target/debug/object"))?,
            "compiled"
        );
        for left in [".env", "run.log", "new"] {
            assert!(!dir.join(left).exists(), "{left}");
        }
        // A file replaced by a link is put back, and nothing goes through it.
        fs::remove_file(dir.join("same"))?;
        std::os::unix::fs::symlink(on.checkout.path.join("same"), dir.join("same"))?;
        slot.fill(&on.checkout, &one).await?;
        assert!(fs::symlink_metadata(dir.join("same"))?.is_file());
        // One that cannot be brought up to date starts over.
        fs::remove_file(dir.join(".git"))?;
        slot.fill(&on.checkout, &one).await?;
        assert!(on.checkout.copy_matches(&dir, &one).await?);
        assert!(!dir.join("target").exists());
        Ok(())
    }

    #[test]
    fn the_longest_unused_goes_first_and_one_in_use_stays() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("project");
        let slots: Vec<Slot> = std::iter::from_fn(|| Slot::free(&project)).collect();
        assert_eq!(slots.len(), MOST);
        let now = SystemTime::now();
        for (n, slot) in slots.iter().enumerate() {
            fs::create_dir_all(&slot.0)?;
            fs::write(slot.0.join("object"), vec![1; 1 << 20])?;
            let used = fs::File::create(slot.0.join(USED))?;
            // The first was used last.
            used.set_modified(now - Duration::from_secs(60 * n as u64))?;
        }
        let there = || slots_there(&project);
        let of = [project.clone()];
        assert_eq!(trim_in(&of, 0)?, 0, "all are in use");
        let (first, rest) = (slots.into_iter().next(), 5 << 19);
        assert!(trim_in(&of, rest)? >= 1 << 20);
        assert_eq!(there(), [1, 2]);
        trim_in(&of, 0)?;
        assert_eq!(there(), [1]);
        drop(first);
        trim_in(&of, 0)?;
        assert!(there().is_empty());
        Ok(())
    }

    fn slots_there(project: &Path) -> Vec<usize> {
        (1..=MOST)
            .filter(|n| project.join(n.to_string()).exists())
            .collect()
    }

    #[tokio::test]
    async fn only_cargos_own_ignored_target_is_a_build_folder() -> Result<()> {
        let on = Fixture::new().await?;
        let repo = &on.checkout.path;
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
        for (folder, text) in [("app/target", tag), ("notes/target", "mine")] {
            fs::create_dir_all(repo.join(folder))?;
            fs::write(repo.join(folder).join("CACHEDIR.TAG"), text)?;
        }
        assert_eq!(built(repo).await?, [repo.join("app/target")]);
        // Not ignored: it could be someone's work.
        fs::write(repo.join(".gitignore"), "")?;
        assert!(built(repo).await?.is_empty());
        Ok(())
    }
}
