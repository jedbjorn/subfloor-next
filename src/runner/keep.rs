//! Taking a chat's worktree away and putting it back. Everything Git would
//! keep of it becomes one tree and one binary patch, written to scratch only,
//! so a removal leaves no objects behind in the project. When a worktree may
//! go is decided in `crate::worktrees`.
use super::{
    follow,
    git::{self, git, query},
    process, scratch,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tokio::{fs, process::Command};

/// The largest patch the database takes.
pub(crate) const CAP: usize = 64 << 20;
/// New files above this are not even read: no patch of them fits.
const FILES: u64 = 4 * CAP as u64;
const LIST: usize = 64 << 20;
const OUTPUTS: &str = ":(top,exclude).subfloor-outputs";
const SHARED: &str = "shared";
/// The server's own refs that hold the commits of a chat without a worktree.
const CHATS: &str = "refs/subfloor/chat/";
const SPRINTS: &str = "refs/subfloor/sprint/";

async fn list(cmd: &mut Command) -> Result<Vec<String>> {
    let (status, out, _) = process::execute(cmd, &[], |p| process::capture(p, LIST)).await?;
    ensure!(
        status.success() && !out.truncated,
        "Cannot list the worktree's files"
    );
    out.bytes
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8(name.to_vec()).context("A file name is not UTF-8"))
        .collect()
}

async fn fed(cmd: &mut Command, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let input = paths.join("\0") + "\0";
    let (status, _, err) =
        process::execute(cmd, input.as_bytes(), |p| process::capture(p, 1024)).await?;
    ensure!(
        status.success(),
        "Git could not read the worktree's files: {}",
        err.display()
    );
    Ok(())
}

async fn size(path: PathBuf) -> u64 {
    fs::symlink_metadata(path).await.map_or(0, |m| m.len())
}

/// The state of a worktree, read against the tree `from`.
pub(crate) struct State {
    path: PathBuf,
    scratch: scratch::Scratch,
    objects: PathBuf,
    from: String,
    /// Files under shared/ that are kept elsewhere, so they are no part of it.
    apart: Vec<String>,
    keep_marker: bool,
    /// Repositories inside it with something of their own: no patch holds it.
    pub nested: Vec<String>,
    /// None when its new files alone are too big to read.
    pub tree: Option<String>,
}

impl State {
    pub async fn read(path: &Path, from: &str, apart: Vec<String>) -> Result<Self> {
        Self::snapshot(path, from, apart, true).await
    }

    /// Match the index used by Git's sync, which leaves the output folder alone.
    pub async fn before_sync(path: &Path, from: &str) -> Result<Self> {
        Self::snapshot(path, from, Vec::new(), false).await
    }

    async fn snapshot(
        path: &Path,
        from: &str,
        apart: Vec<String>,
        keep_marker: bool,
    ) -> Result<Self> {
        let scratch = process::scratch()?;
        fs::create_dir(scratch.path().join("objects")).await?;
        let mut state = Self {
            path: path.to_owned(),
            objects: git::objects(path).await?,
            scratch,
            from: from.to_owned(),
            apart,
            keep_marker,
            nested: Vec::new(),
            tree: None,
        };
        process::output(state.git("index").args(["read-tree", from]), 1024).await?;
        // Later reads then only look at files that changed since.
        let mut refresh = state.git("index");
        refresh.args(["update-index", "-q", "--refresh"]);
        process::execute(&mut refresh, &[], |p| process::capture(p, 1024)).await?;
        let new = state.new_files().await?;
        state.nested = state.repositories(&new).await?;
        let mut bytes = 0;
        for name in &new {
            bytes += size(state.path.join(name)).await;
        }
        if bytes <= FILES {
            state.tree = Some(state.write().await?);
        }
        Ok(state)
    }

    /// Git on this worktree with an index and new objects of our own.
    fn git(&self, index: &str) -> Command {
        let mut cmd = git(&self.path);
        cmd.env("GIT_INDEX_FILE", self.scratch.path().join(index))
            .env("GIT_WORK_TREE", &self.path)
            .env("GIT_OBJECT_DIRECTORY", self.scratch.path().join("objects"))
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.objects)
            .args(["-c", "core.quotePath=false", "-c", "core.splitIndex=false"]);
        cmd
    }

    /// Files Git does not have and does not ignore. A repository inside the
    /// worktree is one name that ends in a slash.
    async fn new_files(&self) -> Result<Vec<String>> {
        let mut cmd = self.git("index");
        cmd.args(["ls-files", "--others", "--exclude-standard", "-z", "--"])
            .args([".", OUTPUTS]);
        let apart: HashSet<_> = self.apart.iter().map(String::as_str).collect();
        let mut files = list(&mut cmd).await?;
        files.retain(|name| !apart.contains(name.as_str()));
        Ok(files)
    }

    async fn repositories(&self, new: &[String]) -> Result<Vec<String>> {
        let mut found: Vec<_> = new.iter().filter(|n| n.ends_with('/')).cloned().collect();
        for (_, path) in git::links(&self.path, &self.from).await? {
            let inside = std::fs::read_dir(self.path.join(&path));
            if inside.is_ok_and(|mut dir| dir.next().is_some()) {
                let mut status = self.git("index");
                status.args(["status", "--porcelain", "--ignore-submodules=none", "--"]);
                status.arg(format!(":(top,literal){path}"));
                if !process::output(&mut status, LIST)
                    .await
                    .unwrap_or(path.clone())
                    .is_empty()
                {
                    found.push(path);
                }
            }
        }
        Ok(found)
    }

    async fn write(&self) -> Result<String> {
        let mut skip: Vec<_> = self
            .nested
            .iter()
            .map(|name| format!(":(top,exclude,literal){}", name.trim_end_matches('/')))
            .collect();
        if !self.apart.is_empty() {
            skip.push(format!(":(top,exclude){SHARED}"));
        }
        let mut add = self.git("index");
        add.args(["add", "-A", "--", ".", OUTPUTS]).args(&skip);
        process::output(&mut add, 1024).await?;
        if !self.apart.is_empty() {
            // Git's own files there, and the new ones that stay part of it.
            let mut tracked = self.git("index");
            tracked.args(["ls-files", "-z", "--", ":(top)shared"]);
            let mut names = list(&mut tracked).await?;
            names.extend(
                self.new_files()
                    .await?
                    .into_iter()
                    .filter(|n| Path::new(n).starts_with(SHARED) && !n.ends_with('/')),
            );
            let names: Vec<_> = names.iter().map(String::as_str).collect();
            let mut update = self.git("index");
            update.args(["update-index", "--add", "--remove", "-z", "--stdin"]);
            fed(&mut update, &names).await?;
        }
        if self.keep_marker && fs::try_exists(self.path.join(git::KEEP)).await? {
            let mut keep = self.git("index");
            keep.args(["add", "-f", "--", git::KEEP]);
            process::output(&mut keep, 1024).await?;
        }
        let tree = process::output(self.git("index").arg("write-tree"), 1024).await?;
        Ok(tree.trim_end().to_owned())
    }

    /// Whether the files are still what was read.
    pub async fn stands(&self) -> Result<bool> {
        Ok(match &self.tree {
            Some(tree) => self.write().await? == *tree,
            None => true,
        })
    }

    /// The binary patch from `from` to its tree, checked: applied to `from` it
    /// gives that very tree. None when it is over the cap.
    pub async fn patch(&self) -> Result<Option<Vec<u8>>> {
        let Some(tree) = &self.tree else {
            return Ok(None);
        };
        if *tree == self.from {
            return Ok(Some(Vec::new()));
        }
        let mut diff = self.git("index");
        diff.args(["diff-tree", "-r", "-p", "--binary", "--full-index"])
            .args(["--no-renames", "--no-ext-diff", "--no-textconv"])
            .args(["--no-color", "--src-prefix=a/", "--dst-prefix=b/"])
            .args([&self.from, tree]);
        let (status, out, _) =
            process::execute(&mut diff, &[], |p| process::capture(p, CAP)).await?;
        ensure!(status.success(), "Git could not write the patch");
        if out.truncated {
            return Ok(None);
        }
        self.check(&out.bytes, tree).await?;
        Ok(Some(out.bytes))
    }

    /// Rebuild the files from `from` and the patch alone.
    async fn check(&self, patch: &[u8], tree: &str) -> Result<()> {
        process::output(self.git("again").args(["read-tree", &self.from]), 1024).await?;
        ensure!(
            applied(|| self.git("again"), patch).await? == tree,
            "The saved patch does not give the same files"
        );
        Ok(())
    }

    /// What differs from `from`, with the sizes on disk.
    pub async fn changes(&self) -> Result<Vec<(String, u64)>> {
        let mut names = match &self.tree {
            Some(tree) => {
                let mut diff = self.git("index");
                diff.args(["diff-tree", "-r", "--name-only", "--no-renames", "-z"])
                    .args([&self.from, tree]);
                list(&mut diff).await?
            }
            None => {
                let mut diff = self.git("index");
                diff.args(["diff-files", "--name-only", "-z", "--ignore-submodules"]);
                let mut names = list(&mut diff).await?;
                names.extend(self.new_files().await?);
                names
            }
        };
        names.extend(self.nested.iter().cloned());
        names.sort();
        names.dedup();
        let mut found = Vec::new();
        for name in names {
            let size = size(self.path.join(&name)).await;
            found.push((name, size));
        }
        Ok(found)
    }
}

/// Apply `patch` to an index and return the tree that gives.
async fn applied(git: impl Fn() -> Command, patch: &[u8]) -> Result<String> {
    if !patch.is_empty() {
        let mut apply = git();
        apply.args(["apply", "--cached", "--binary", "--whitespace=nowarn", "-"]);
        let (status, _, err) =
            process::execute(&mut apply, patch, |p| process::capture(p, 1024)).await?;
        ensure!(
            status.success(),
            "Git could not apply the saved patch: {}",
            err.display()
        );
    }
    let tree = process::output(git().arg("write-tree"), 1024).await?;
    Ok(tree.trim_end().to_owned())
}

/// The commits and notes a worktree rests on.
pub(crate) struct Place {
    pub base: String,
    pub head: String,
    pub brought: String,
}

pub(crate) async fn place_of(path: &Path) -> Result<Place> {
    let commit = async |name: &str| {
        query(
            path,
            &["rev-parse", "--verify", &format!("{name}^{{commit}}")],
        )
        .await
    };
    Ok(Place {
        base: commit(git::BASE).await?,
        head: commit("HEAD").await?,
        brought: fs::read_to_string(git::brought(path).await?)
            .await
            .unwrap_or_default(),
    })
}

/// Every path of a tree under shared/. None when the project has no such tree.
pub(crate) async fn shared_in(repo: &Path, tree: &str) -> Option<HashSet<String>> {
    let mut cmd = git(repo);
    cmd.args(["ls-tree", "-r", "-z", "--name-only", "--full-tree", tree])
        .args(["--", "shared/"]);
    Some(list(&mut cmd).await.ok()?.into_iter().collect())
}

/// The tree of a commit or tree the project has.
pub(crate) async fn tree(repo: &Path, name: &str) -> Option<String> {
    query(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{name}^{{tree}}")],
    )
    .await
    .ok()
}

/// Keep the commits of a chat's worktree while it has none.
pub(crate) async fn hold(repo: &Path, chat: &str, place: &Place) -> Result<()> {
    for (name, commit) in [("base", &place.base), ("head", &place.head)] {
        query(
            repo,
            &["update-ref", &format!("{CHATS}{chat}/{name}"), commit],
        )
        .await?;
    }
    Ok(())
}

/// The server's own refs for chats and sprints: the ref and whose it is.
pub(crate) async fn refs(repo: &Path) -> Result<Vec<(String, bool, String)>> {
    let mut cmd = git(repo);
    cmd.args(["for-each-ref", "--format=%(refname)", CHATS, SPRINTS]);
    let names = process::output(&mut cmd, LIST).await?;
    Ok(names
        .lines()
        .filter_map(|name| {
            let (chat, rest) = match name.strip_prefix(CHATS) {
                Some(rest) => (true, rest),
                None => (false, name.strip_prefix(SPRINTS)?),
            };
            let id = rest.split('/').next()?;
            Some((name.to_owned(), chat, id.to_owned()))
        })
        .collect())
}

pub(crate) async fn release(repo: &Path, name: &str) -> Result<()> {
    ensure!(
        name.starts_with(CHATS) || name.starts_with(SPRINTS),
        "Not a ref of the server's"
    );
    query(repo, &["update-ref", "-d", name]).await?;
    Ok(())
}

/// A chat's two refs, once its worktree holds the commits again.
pub(crate) async fn let_go(repo: &Path, chat: &str) -> Result<()> {
    for name in ["base", "head"] {
        release(repo, &format!("{CHATS}{chat}/{name}")).await?;
    }
    Ok(())
}

/// The commit of the default branch since `base` whose tree is `tree`: work
/// that was merged by hand, whatever its commits became. `heads` are those of
/// `follow::default_heads`, as for the Git icon of a chat. The icon then goes
/// by commit times (`follow::trees`), which is quick for a whole list. That
/// is not enough to remove files by: a clock can be wrong, and work that goes
/// back to an earlier state has the tree of a commit it started from. So this
/// takes only commits that are not behind the work's own base.
pub(crate) async fn landed(
    repo: &Path,
    heads: &[String],
    base: &str,
    tree: &str,
) -> Result<Option<String>> {
    if heads.is_empty() {
        return Ok(None);
    }
    let mut log = git(repo);
    log.args(["log", "--format=%T %H", "--max-count=5000"])
        .args(heads)
        .arg(format!("^{base}"));
    let lines = process::output(&mut log, LIST).await?;
    Ok(lines
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(found, _)| *found == tree)
        .map(|(_, commit)| commit.to_owned()))
}

/// A new worktree for a chat whose work is merged: where new ones start, or
/// further along the default branch when that is still from before the merge.
pub(crate) async fn fresh(repo: &Path, path: &Path, landed: &str) -> Result<()> {
    let mut from = git::start(repo).await?;
    if !follow::ancestor(repo, landed, &from).await.unwrap_or(false) {
        // The furthest of those that have the merge.
        let mut found: Option<String> = None;
        for head in follow::default_heads(repo).await? {
            let behind = found.as_deref().unwrap_or(landed);
            if follow::ancestor(repo, behind, &head).await.unwrap_or(false) {
                found = Some(head);
            }
        }
        from = found.unwrap_or(from);
    }
    git::place(repo, path, &from).await
}

/// Put a worktree back as it was saved.
pub(crate) async fn restore(
    repo: &Path,
    path: &Path,
    place: &Place,
    tree: &str,
    patch: &[u8],
) -> Result<()> {
    git::place(repo, path, &place.head).await?;
    let scratch = process::scratch()?;
    let index = scratch.path().join("index");
    let own = || {
        let mut cmd = git(path);
        cmd.env("GIT_INDEX_FILE", &index);
        cmd
    };
    process::output(own().args(["read-tree", "HEAD"]), 1024).await?;
    ensure!(
        applied(own, patch).await? == tree,
        "The saved files of this chat do not fit together"
    );
    query(path, &["read-tree", "--reset", "-u", tree]).await?;
    query(path, &["reset", "--quiet", "--mixed", "HEAD"]).await?;
    query(path, &["update-ref", git::BASE, &place.base]).await?;
    fs::write(git::brought(path).await?, &place.brought).await?;
    Ok(())
}

/// Take a worktree away: first out of its place in one step, then out of the
/// project's list, then off the disk. Cut off anywhere, a second call ends it.
pub(crate) async fn bury(repo: Option<&Path>, path: &Path) -> Result<()> {
    let grave = grave(path);
    if fs::symlink_metadata(path).await.is_ok() {
        clear(&grave).await?;
        fs::rename(path, &grave)
            .await
            .context("Cannot move the worktree out of its place")?;
    }
    if let Some(repo) = repo {
        forget(repo, path).await?;
    }
    clear(&grave).await
}

/// Take a worktree that is not there off the project's list.
pub(crate) async fn forget(repo: &Path, path: &Path) -> Result<()> {
    let known = git::list_worktrees(repo).await?;
    let line = format!("worktree {}", path.display());
    if !known.split('\0').any(|entry| entry == line) {
        return Ok(());
    }
    let mut remove = git(repo);
    remove
        .args(["worktree", "remove", "--force", "--force", "--"])
        .arg(path);
    process::output(&mut remove, 1024)
        .await
        .context("Cannot take the worktree off the project's list")?;
    Ok(())
}

const GRAVE: &str = ".gone";

fn grave(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(GRAVE);
    name.into()
}

/// The worktree a folder on its way out was, by its name.
pub(crate) fn buried(name: &str) -> Option<&str> {
    name.strip_suffix(GRAVE)
}

pub(crate) async fn clear(path: &Path) -> Result<()> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || scratch::remove(&path))
        .await?
        .context("Cannot remove the worktree's files")
}

/// The project a worktree says it belongs to, when that agrees.
pub(crate) async fn owner(path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(path.join(".git")).await.ok()?;
    let admin = PathBuf::from(text.strip_prefix("gitdir: ")?.trim_end());
    let back = fs::read_to_string(admin.join("gitdir")).await.ok()?;
    let common = admin.parent()?.parent()?;
    (Path::new(back.trim_end()) == path.join(".git")
        && admin.parent()?.file_name()? == "worktrees"
        && common.is_dir())
    .then(|| common.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_patch_that_gives_the_same_files_counts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let (repo, work) = (root.join("repo"), root.join("work"));
        std::fs::create_dir(&repo)?;
        git::initialize(&repo).await?;
        let base = query(&repo, &["rev-parse", "HEAD"]).await?;
        git::place(&repo, &work, &base).await?;
        std::fs::write(work.join("one"), "one\n")?;
        std::fs::write(work.join("two.bin"), [0, 159, 146, 150])?;
        std::fs::create_dir(work.join("shared"))?;
        std::fs::write(work.join("shared/note"), "elsewhere\n")?;

        let from = tree(&repo, "HEAD").await.unwrap();
        let state = State::read(&work, &from, vec!["shared/note".into()]).await?;
        let made = state.tree.clone().unwrap();
        let patch = state.patch().await?.unwrap();
        assert!(!String::from_utf8_lossy(&patch).contains("shared/note"));
        assert_eq!(state.changes().await?.len(), 2);
        // Its objects are nowhere but in scratch.
        assert!(tree(&repo, &made).await.is_none());
        let short = patch.len() / 2;
        assert!(state.check(&patch[..short], &made).await.is_err());
        assert!(state.check(b"", &made).await.is_err());
        assert!(state.stands().await?);
        std::fs::write(work.join("one"), "1\n")?;
        assert!(!state.stands().await?);

        let place = place_of(&work).await?;
        bury(Some(&repo), &work).await?;
        assert!(!work.exists());
        assert!(restore(&repo, &work, &place, &made, b"").await.is_err());
        bury(Some(&repo), &work).await?;
        restore(&repo, &work, &place, &made, &patch).await?;
        assert_eq!(std::fs::read(work.join("one"))?, b"one\n");
        assert_eq!(git::task_tree(&work, true).await?, made);
        Ok(())
    }

    #[tokio::test]
    async fn sync_leaves_the_keep_marker_in_the_checkout() -> Result<()> {
        let repo = tempfile::tempdir()?;
        let repo = repo.path().canonicalize()?;
        git::initialize(&repo).await?;
        let from = tree(&repo, "HEAD").await.unwrap();
        std::fs::create_dir_all(repo.join(".subfloor-outputs"))?;
        std::fs::write(repo.join(git::KEEP), "example.md\n")?;

        assert_eq!(
            State::before_sync(&repo, &from).await?.tree.as_deref(),
            Some(from.as_str())
        );
        let state = State::read(&repo, &from, Vec::new()).await?;
        assert_eq!(state.changes().await?, vec![(git::KEEP.to_owned(), 11)]);
        Ok(())
    }
}
