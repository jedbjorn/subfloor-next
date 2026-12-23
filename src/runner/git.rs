use super::{Job, process};
use anyhow::{Context, Result, ensure};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tokio::{fs, process::Command};

// refs/worktree/ is private to each linked worktree, so an agent commit
// or a later change to the operator's HEAD doesn't move our starting point.
const BASE: &str = "refs/worktree/subfloor-base";
const PATCH_LIMIT: usize = 2 * 1024 * 1024;

pub(super) fn git(path: &Path) -> Command {
    let mut cmd = process::command(Path::new("/usr/bin/git"), path);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "protocol.allow=never",
        ]);
    cmd
}

async fn query(dir: &Path, args: &[&str]) -> Result<String> {
    let value = process::output(git(dir).args(args), 16384).await?;
    Ok(value.strip_suffix('\n').unwrap_or(&value).to_owned())
}

async fn top_level(dir: &Path) -> Result<()> {
    let root = query(dir, &["rev-parse", "--show-toplevel"])
        .await
        .context("Open a Git checkout to run this assignment")?;
    ensure!(
        Path::new(&root) == dir,
        "Choose the root of the Git checkout"
    );
    Ok(())
}

// The API has atomically created an empty, private directory. No git
// templates, account-wide hooks, or edits to the operator's Git config.
pub(super) async fn initialize(dir: &Path) -> Result<()> {
    query(
        dir,
        &["init", "--quiet", "--template=", "--initial-branch=main"],
    )
    .await?;
    query(
        dir,
        &[
            "-c",
            "user.name=Subfloor",
            "-c",
            "user.email=subfloor@localhost",
            "commit",
            "--quiet",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            "Initialize project",
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn validate_repo(path: &Path) -> Result<String> {
    let path = fs::canonicalize(path).await?;
    top_level(&path).await?;
    query(&path, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await
        .context("Choose a Git repository with an initial commit")
}

pub(super) async fn origin(path: &Path) -> Result<String> {
    ensure!(
        fs::canonicalize(path).await? == path,
        "Project location changed"
    );
    // Never discover a parent checkout if the registered repository moved.
    top_level(path).await?;
    // Git fetches from the first URL. NUL separates values without
    // concealing a newline embedded in a malformed URL.
    let values = process::output(
        git(path).args([
            "config",
            "--local",
            "--no-includes",
            "--get-all",
            "--null",
            "remote.origin.url",
        ]),
        16384,
    )
    .await?;
    let (first, _) = values.split_once('\0').context("Missing origin URL")?;
    Ok(first.to_owned())
}

// Read the local registry in one pass. No checkout, index refresh, fetch or
// clean filters. The caller must filter records to authorized worktrees.
pub(super) async fn list_worktrees(repo: &Path) -> Result<String> {
    process::output(
        git(repo).args(["worktree", "list", "--porcelain", "-z"]),
        1024 * 1024,
    )
    .await
}

pub(super) struct Checkout {
    pub path: PathBuf,
    pub base: String,
}

pub(super) async fn task_tree(dir: &Path, edits: bool) -> Result<String> {
    let path = fs::canonicalize(dir).await?;
    top_level(&path).await?;
    if edits {
        Checkout {
            path,
            base: String::new(),
        }
        .snapshot()
        .await
    } else {
        query(&path, &["rev-parse", "--verify", "HEAD^{tree}"]).await
    }
}

// Materialize just this tree in a disposable directory. An agent's job can
// generate build files without racing the next turn or mutating its candidate.
pub(super) async fn task_copy(repo: &Path, tree: &str, dir: &Path) -> Result<()> {
    ensure!(
        matches!(tree.len(), 40 | 64) && tree.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid job tree"
    );
    let scratch = process::scratch()?;
    let index = scratch.path().join("index");
    let mut read = git(repo);
    read.env("GIT_INDEX_FILE", &index).args(["read-tree", tree]);
    process::output(&mut read, 16384).await?;
    let mut checkout = git(repo);
    checkout
        .env("GIT_INDEX_FILE", index)
        .args(["checkout-index", "--all"])
        .arg(format!("--prefix={}/", dir.display()));
    process::output(&mut checkout, 16384).await?;
    fs::File::create_new(dir.join(".git")).await?;
    Ok(())
}

/// Where a new worktree starts. When the checkout is on a branch the host
/// fetched after merging into it (`refs/subfloor/base/<branch>`), and that
/// fetched commit already contains HEAD, so every commit of the operator's
/// is in it: from there. Otherwise HEAD itself, as before any merge. The
/// operator's branch and files are never touched.
async fn start(repo: &Path) -> Result<String> {
    let head = query(repo, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await
        .context("Create an initial commit before building a candidate")?;
    let branch = query(repo, &["symbolic-ref", "-q", "HEAD"]).await;
    let Some(branch) = branch
        .as_deref()
        .ok()
        .and_then(|b| b.strip_prefix("refs/heads/"))
    else {
        return Ok(head);
    };
    let base = super::follow::base_ref(branch);
    let Ok(fetched) = query(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")],
    )
    .await
    else {
        return Ok(head);
    };
    let mut contains = git(repo);
    contains.args(["merge-base", "--is-ancestor", &head, &fetched]);
    let (status, _, _) =
        process::execute(&mut contains, &[], |p| process::capture(p, 1024)).await?;
    Ok(if status.success() { fetched } else { head })
}

/// The revision a conversation's work is measured from: its worktree's
/// recorded base, or where a new worktree would start.
pub(super) async fn base_revision(repo: &Path, worktree: &Path) -> Result<String> {
    if worktree.is_dir() {
        return query(
            worktree,
            &["rev-parse", "--verify", &format!("{BASE}^{{commit}}")],
        )
        .await
        .context("Missing original revision. Check the conversation worktree");
    }
    start(repo).await
}

/// Create a conversation's worktree at `commit`, a commit of the default
/// branch the host fetched, whatever the operator's checkout is on.
pub(super) async fn place(repo: &Path, path: &Path, commit: &str) -> Result<()> {
    let repo = fs::canonicalize(repo).await?;
    top_level(&repo).await?;
    let parent = path.parent().context("Missing workspace parent")?;
    fs::create_dir_all(parent).await?;
    ensure!(
        !fs::canonicalize(parent).await?.starts_with(&repo),
        "Keep Subfloor data outside the project checkout"
    );
    let mut add = git(&repo);
    add.args(["worktree", "add", "--detach", "--quiet", "--"])
        .arg(path)
        .arg(commit);
    process::output(&mut add, 16384)
        .await
        .context("Cannot create a detached conversation worktree")?;
    query(path, &["update-ref", BASE, commit])
        .await
        .context("Cannot record the worktree's base revision")?;
    Ok(())
}

/// Take back a worktree that was placed and never used.
pub(super) async fn unplace(repo: &Path, path: &Path) -> Result<()> {
    let mut remove = git(repo);
    remove
        .args(["worktree", "remove", "--force", "--"])
        .arg(path);
    process::output(&mut remove, 16384).await?;
    Ok(())
}

/// Move a conversation's worktree without edits of its own to `commit`. Its
/// recorded base stays, so its changes are everything since then.
pub(super) async fn move_to(path: &Path, commit: &str) -> Result<()> {
    let path = fs::canonicalize(path).await?;
    top_level(&path).await?;
    let clean = query(&path, &["rev-parse", "--verify", "HEAD^{tree}"]).await?;
    ensure!(
        query(&path, &["rev-parse", "--symbolic-full-name", "HEAD"]).await? == "HEAD"
            && task_tree(&path, true).await? == clean,
        "The sprint's own worktree has edits"
    );
    query(&path, &["checkout", "--detach", "--quiet", commit]).await?;
    Ok(())
}

/// The work until here is on the default branch: later work in this
/// conversation is measured from where its worktree is now.
pub(super) async fn settle_base(path: &Path) -> Result<()> {
    query(path, &["update-ref", BASE, "HEAD"]).await?;
    Ok(())
}

/// A text file of a revision, following links that stay inside the
/// repository. None when it is absent or a link leaves it.
pub(super) async fn file_at(
    repo: &Path,
    revision: &str,
    name: &str,
    limit: usize,
) -> Result<Option<String>> {
    let mut cmd = git(repo);
    cmd.args(["cat-file", "--batch", "--follow-symlinks"]);
    let ask = format!("{revision}:{name}\n");
    let (status, out, _) = process::execute(&mut cmd, ask.as_bytes(), |pipe| {
        process::capture(pipe, limit + 256)
    })
    .await?;
    // "<object> blob <size>", then the content and a newline.
    let Some(line) = out.bytes.iter().position(|b| *b == b'\n') else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&out.bytes[..line]);
    let parts: Vec<_> = head.split(' ').collect();
    let [_, "blob", size] = parts[..] else {
        return Ok(None);
    };
    let size: usize = size.parse()?;
    if size > limit {
        return Ok(Some(format!(
            "{name} is {} KiB, too long to include. Read the file.",
            size / 1024
        )));
    }
    ensure!(
        status.success() && out.bytes.len() > line + size,
        "Cannot read {name} from the base revision"
    );
    let text = &out.bytes[line + 1..line + 1 + size];
    Ok(Some(String::from_utf8_lossy(text).into_owned()))
}

impl Checkout {
    pub async fn prepare(job: &Job) -> Result<Self> {
        let repo = fs::canonicalize(&job.repo)
            .await
            .context("Project directory unavailable")?;
        top_level(&repo).await?;
        let exists = match fs::symlink_metadata(&job.worktree).await {
            Ok(meta) => {
                ensure!(meta.is_dir(), "Conversation workspace is not a directory");
                true
            }
            Err(err) if err.kind() == ErrorKind::NotFound => false,
            Err(err) => return Err(err.into()),
        };
        ensure!(
            exists || job.kind != "review",
            "Review workspace is missing"
        );
        if !exists && job.kind == "ask" {
            return Ok(Self {
                path: repo,
                base: String::new(),
            });
        }

        let path = &job.worktree;
        if !exists {
            ensure!(
                job.session.is_none(),
                "The saved conversation checkout is missing. Restore it before resuming the editing session"
            );
            let parent = path.parent().context("Missing workspace parent")?;
            fs::create_dir_all(parent).await?;
            let parent = fs::canonicalize(parent).await?;
            ensure!(
                !parent.starts_with(&repo),
                "Keep Subfloor data outside the project checkout"
            );
            let head = start(&repo).await?;
            let mut add = git(&repo);
            add.args(["worktree", "add", "--detach", "--quiet", "--"])
                .arg(path)
                .arg(&head);
            process::output(&mut add, 16384)
                .await
                .context("Cannot create a detached conversation worktree")?;
            query(path, &["update-ref", BASE, &head])
                .await
                .context("Cannot record the worktree's base revision")?;
        }

        let path = fs::canonicalize(path).await?;
        top_level(&path).await?;
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let original = query(&repo, &common).await?;
        let linked = query(&path, &common).await?;
        let admin = query(&path, &["rev-parse", "--absolute-git-dir"]).await?;
        ensure!(
            original == linked
                && path != repo
                && Path::new(&admin).parent()
                    == Some(Path::new(&original).join("worktrees").as_path())
                && fs::symlink_metadata(path.join(".git")).await?.is_file(),
            "The conversation workspace does not belong to this project"
        );
        let admin = Path::new(&admin);
        let backlink = fs::read_to_string(admin.join("gitdir")).await?;
        ensure!(
            fs::canonicalize(admin.join(backlink.trim_end())).await? == path.join(".git"),
            "Git worktree registration changed. Check the conversation workspace"
        );
        ensure!(
            query(&path, &["rev-parse", "--symbolic-full-name", "HEAD"]).await? == "HEAD",
            "The conversation workspace is on a branch. Inspect it before resuming"
        );
        let base = query(
            &path,
            &["rev-parse", "--verify", &format!("{BASE}^{{commit}}")],
        )
        .await
        .context("Missing original revision. Check the conversation worktree")?;
        Ok(Self { path, base })
    }

    // Use a throwaway index. Capture all non-ignored changes without staging
    // files in either the source checkout or the conversation worktree.
    pub async fn snapshot(&self) -> Result<String> {
        let scratch = process::scratch()?;
        let index = scratch.path().join("index");
        let run = |args: &[&str]| {
            let mut cmd = git(&self.path);
            cmd.env("GIT_INDEX_FILE", &index)
                .env("GIT_WORK_TREE", &self.path)
                .args(args);
            async move { process::output(&mut cmd, 16384).await }
        };
        run(&["read-tree", "HEAD"]).await?;
        run(&["add", "-A", "--", ".", ":(top,exclude).subfloor-outputs"]).await?;
        run(&[
            "rm",
            "--cached",
            "-rq",
            "--ignore-unmatch",
            "--",
            ".subfloor-outputs",
        ])
        .await?;
        let id = run(&["write-tree"]).await?;
        Ok(id.trim_end().to_owned())
    }

    // A scratch index alone still lets git add store check output in the
    // project's object database. List new paths without reading their contents,
    // then have Git verify tracked entries against a fresh, stat-free index.
    pub async fn copy_matches(&self, dir: &Path, tree: &str) -> Result<bool> {
        if !fs::symlink_metadata(dir).await?.is_dir() {
            return Ok(false);
        }
        match fs::symlink_metadata(dir.join(".git")).await {
            Ok(meta) if meta.is_file() && meta.len() == 0 => {}
            Ok(_) => return Ok(false),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err.into()),
        }
        let scratch = process::scratch()?;
        let index = scratch.path().join("index");
        let run = |args: &[&str]| {
            let mut cmd = git(&self.path);
            cmd.env("GIT_INDEX_FILE", &index)
                .env("GIT_WORK_TREE", dir)
                .args(["-c", "core.splitIndex=false"])
                .args(args);
            async move { process::execute(&mut cmd, &[], |p| process::capture(p, 1)).await }
        };
        let (status, _, _) = run(&["read-tree", tree]).await?;
        ensure!(status.success(), "Cannot read the candidate tree");
        // A snapshot removes tracked proof files too. A committed tree with
        // that reserved path would therefore fail the same identity check.
        for args in [
            &["ls-files", "--cached", "--", ".subfloor-outputs"][..],
            &[
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                ".",
                ":(top,exclude).subfloor-outputs",
            ],
        ] {
            let (status, paths, _) = run(args).await?;
            ensure!(status.success(), "Cannot check candidate paths");
            if !paths.bytes.is_empty() {
                return Ok(false);
            }
        }
        let (status, _, _) = run(&["update-index", "--really-refresh"]).await?;
        ensure!(
            matches!(status.code(), Some(0 | 1)),
            "Cannot verify tracked files"
        );
        Ok(status.success())
    }

    // Export only objects reachable from the exact candidate tree. No refs,
    // commit history, ignored files, host paths or provider state are sent.
    pub async fn export(&self, tree: &str) -> Result<Vec<u8>> {
        let mut cmd = git(&self.path);
        cmd.args([
            "pack-objects",
            "--stdout",
            "--revs",
            "--quiet",
            "--threads=1",
        ]);
        let (status, out, _) = process::execute(&mut cmd, format!("{tree}\n").as_bytes(), |p| {
            process::capture(p, 64 * 1024 * 1024)
        })
        .await?;
        ensure!(
            status.success() && !out.truncated,
            "Cannot package this candidate for remote verification (64 MiB limit)"
        );
        Ok(out.bytes)
    }

    pub async fn patch(&self, tree: &str) -> Result<String> {
        self.patch_from(&self.base, tree, true).await
    }

    pub async fn patch_from(&self, base: &str, tree: &str, binary: bool) -> Result<String> {
        let mut cmd = git(&self.path);
        cmd.arg("diff");
        if binary {
            cmd.arg("--binary");
        }
        cmd.args([
            "--full-index",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            base,
            tree,
            "--",
            ".",
            ":(top,exclude).subfloor-outputs",
        ]);
        process::output(&mut cmd, PATCH_LIMIT).await.context(
            "Cannot export a complete patch (2 MiB limit). Changes remain in the conversation worktree"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[tokio::test]
    async fn a_candidate_tree_cannot_include_tracked_proofs() -> Result<()> {
        let repo = tempfile::tempdir()?;
        let copy = tempfile::tempdir()?;
        initialize(repo.path()).await?;
        let checkout = Checkout {
            path: repo.path().to_owned(),
            base: String::new(),
        };
        fs::create_dir(repo.path().join(".subfloor-outputs"))?;
        fs::write(repo.path().join(".subfloor-outputs/proof"), "proof")?;
        query(repo.path(), &["add", "--", ".subfloor-outputs"]).await?;
        let tree = query(repo.path(), &["write-tree"]).await?;
        task_copy(repo.path(), &tree, copy.path()).await?;
        assert!(!checkout.copy_matches(copy.path(), &tree).await?);
        assert_ne!(checkout.snapshot().await?, tree);
        Ok(())
    }

    #[tokio::test]
    async fn disposable_checks_leave_objects_index_and_worktree_unchanged() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let repo = fixture.path().join("project: \"test\"");
        let copy = fixture.path().join("check copy");
        fs::create_dir(&repo)?;
        fs::create_dir(&copy)?;
        initialize(&repo).await?;
        let name = "résumé and notes";
        fs::write(repo.join(name), "staged")?;
        query(&repo, &["add", "--", name]).await?;
        fs::write(repo.join(name), "candidate")?;
        fs::write(repo.join(".gitignore"), "target/\n")?;
        std::os::unix::fs::symlink(name, repo.join("link"))?;
        let index = fs::read(repo.join(".git/index"))?;
        let checkout = Checkout {
            path: repo.clone(),
            base: String::new(),
        };
        let tree = checkout.snapshot().await?;
        // Include unreachable blobs and trees, even if the refs stay put.
        let list = [
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ];
        let objects = query(&repo, &list).await?;
        task_copy(&repo, &tree, &copy).await?;
        let tracked = copy.join(name);
        assert_eq!(fs::read_to_string(&tracked)?, "candidate");
        assert!(checkout.copy_matches(&copy, &tree).await?);
        for dir in ["target", ".subfloor-outputs"] {
            fs::create_dir(copy.join(dir))?;
            fs::write(copy.join(dir).join("result"), "allowed")?;
        }
        assert!(checkout.copy_matches(&copy, &tree).await?);

        let extra = copy.join("-new file\n☃");
        fs::write(&extra, "temporary")?;
        let marker = query(&repo, &["hash-object", "--", extra.to_str().unwrap()]).await?;
        assert!(!objects.lines().any(|id| id == marker));
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        // A new path alone is enough, even for an unreadable build output.
        fs::set_permissions(&extra, fs::Permissions::from_mode(0o000))?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::set_permissions(&extra, fs::Permissions::from_mode(0o644))?;
        fs::rename(&extra, &tracked)?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);

        fs::write(&tracked, "candidate")?;
        fs::set_permissions(&tracked, fs::Permissions::from_mode(0o755))?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::set_permissions(&tracked, fs::Permissions::from_mode(0o644))?;
        fs::rename(&tracked, &extra)?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::remove_file(&extra)?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::write(&tracked, "candidate")?;
        let link = copy.join("link");
        fs::remove_file(&link)?;
        std::os::unix::fs::symlink(".gitignore", &link)?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::remove_file(&link)?;
        std::os::unix::fs::symlink(name, &link)?;
        assert!(checkout.copy_matches(&copy, &tree).await?);
        fs::remove_file(copy.join(".git"))?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);

        assert_eq!(query(&repo, &list).await?, objects);
        assert_eq!(fs::read(repo.join(".git/index"))?, index);
        assert_eq!(fs::read_to_string(repo.join(name))?, "candidate");
        assert_eq!(checkout.snapshot().await?, tree);
        Ok(())
    }
}
