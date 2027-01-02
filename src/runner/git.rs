use super::{Job, process};
use anyhow::{Context, Result, ensure};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tokio::{fs, process::Command};

// refs/worktree/ is private to each linked worktree, so an agent commit
// or a later change to the operator's HEAD doesn't move our starting point.
pub(super) const BASE: &str = "refs/worktree/subfloor-base";

/// Who makes the commits of the host's own.
pub(super) const AUTHOR: [&str; 4] = [
    "-c",
    "user.name=Subfloor Next",
    "-c",
    "user.email=server@subfloornext.local",
];

pub(crate) fn git(path: &Path) -> Command {
    let mut cmd = process::command(Path::new("/usr/bin/git"), path);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        // A commit is what its ID says, whatever a run left in the
        // project's Git folder to stand in for it.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/nonexistent")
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

pub(super) async fn query(dir: &Path, args: &[&str]) -> Result<String> {
    let value = process::output(git(dir).args(args), 16384).await?;
    Ok(value.strip_suffix('\n').unwrap_or(&value).to_owned())
}

/// The tree of a commit.
pub(super) async fn tree(checkout: &Checkout, commit: &str) -> Result<String> {
    query(
        &checkout.path,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
    )
    .await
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
    let mut first = AUTHOR.to_vec();
    first.extend(["commit", "--quiet", "--allow-empty", "--no-gpg-sign"]);
    first.extend(["-m", "Initialize project"]);
    query(dir, &first).await?;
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

pub(crate) struct Checkout {
    pub path: PathBuf,
    pub base: String,
}

/// What harnesses and models keep notes, memory, rules and skills in.
const NOTES: [&str; 10] = [
    ":(top,glob,icase)**/AGENTS.md",
    ":(top,glob,icase)**/AGENTS.override.md",
    ":(top,glob,icase)**/CLAUDE.md",
    ":(top,glob,icase)**/CLAUDE.local.md",
    ":(top,glob)**/.claude/**",
    ":(top,glob)**/.codex/**",
    ":(top,glob)**/.agents/**",
    ":(top,glob)**/.opencode/**",
    ":(top,icase)memory.md",
    ":(top,icase)rules.md",
];
/// New files of those names that the task itself asked for, one path a line.
pub(super) const KEEP: &str = ".subfloor-outputs/keep";
/// The same from the host, in the worktree's own Git folder: what it brought
/// in with a tree, so work that was agreed elsewhere is never left out here.
const BROUGHT: &str = "subfloor-keep";

/// Where this worktree has its `BROUGHT`.
pub(super) async fn brought(path: &Path) -> Result<std::path::PathBuf> {
    let admin = query(path, &["rev-parse", "--absolute-git-dir"]).await?;
    Ok(Path::new(&admin).join(BROUGHT))
}

/// Whether `list` names this path or a folder it lies in.
fn kept(list: &str, path: &str) -> bool {
    list.lines()
        .map(|line| line.trim().trim_start_matches("./").trim_end_matches('/'))
        .filter(|line| !line.is_empty())
        .any(|line| {
            path.strip_prefix(line)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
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
    files(repo, tree, dir).await?;
    fs::File::create_new(dir.join(".git")).await?;
    Ok(())
}

/// The file that marks a folder as a cache its tool can make again
/// (<https://bford.info/cachedir>). Cargo puts it in `target`.
pub(super) const CACHE: &str = "CACHEDIR.TAG";

/// The ignored folders of `dir` that carry the tag. `git` reads its files.
pub(super) async fn tagged(mut git: Command, dir: &Path) -> Result<Vec<String>> {
    git.args(["ls-files", "--others", "--ignored", "--exclude-standard"])
        .args(["--directory", "-z"]);
    let names = process::output(&mut git, 64 << 20).await?;
    Ok(names
        .split_terminator('\0')
        .filter(|name| name.ends_with('/') && dir.join(name).join(CACHE).is_file())
        .map(str::to_owned)
        .collect())
}

/// Bring a copy of an earlier tree to `tree`. Only files that differ are
/// written: the others keep their times, by which a compiler sees what
/// changed. Of everything else in the copy, only tagged folders stay.
pub(super) async fn renew_copy(repo: &Path, tree: &str, dir: &Path) -> Result<()> {
    let scratch = process::scratch()?;
    let index = scratch.path().join("index");
    let run = || {
        let mut cmd = git(repo);
        cmd.env("GIT_INDEX_FILE", &index).env("GIT_WORK_TREE", dir);
        cmd
    };
    process::output(run().args(["read-tree", tree]), 16384).await?;
    // By content, whatever the times say. What differs is written next.
    let mut compare = run();
    compare.args(["update-index", "-q", "--refresh"]);
    process::execute(&mut compare, &[], |p| process::capture(p, 1024)).await?;
    process::output(run().args(["checkout-index", "--all", "--force"]), 16384).await?;
    let mut clean = run();
    clean.args(["clean", "-ffdxq"]);
    for name in tagged(run(), dir).await? {
        clean.args(["-e", &format!("/{name}")]);
    }
    process::output(&mut clean, 16384).await?;
    Ok(())
}

/// A second copy for a review to run things in, with the candidate's history:
/// a repository of its own at the base revision with the candidate staged.
/// It reads the project's objects and has none of its settings, remotes or
/// hooks, so nothing done in it reaches the project.
pub(super) async fn work_copy(from: &Checkout, tree: &str, dir: &Path) -> Result<()> {
    fs::create_dir(dir).await?;
    files(&from.path, tree, dir).await?;
    let format = query(&from.path, &["rev-parse", "--show-object-format"]).await?;
    let format = format!("--object-format={format}");
    query(
        dir,
        &[
            "init",
            "--quiet",
            "--template=",
            "--initial-branch=candidate",
            &format,
        ],
    )
    .await?;
    let objects = objects(&from.path).await?;
    let own = dir.join(".git");
    fs::create_dir_all(own.join("objects/info")).await?;
    fs::write(
        own.join("objects/info/alternates"),
        format!("{}\n", objects.display()),
    )
    .await?;
    let shallow = objects.with_file_name("shallow");
    if fs::try_exists(&shallow).await? {
        fs::copy(&shallow, own.join("shallow")).await?;
    }
    query(dir, &["update-ref", "HEAD", &from.base]).await?;
    query(dir, &["read-tree", tree]).await?;
    query(dir, &["update-index", "-q", "--refresh"]).await?;
    Ok(())
}

/// Where a checkout's repository keeps its objects.
pub(super) async fn objects(path: &Path) -> Result<PathBuf> {
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "objects",
    ];
    Ok(fs::canonicalize(query(path, &args).await?).await?)
}

/// A tree with its submodules' files in place of the links to them, in a
/// private repository of its own. The project is not changed.
pub(super) struct Flat {
    pub checkout: Checkout,
    pub tree: String,
    _scratch: super::scratch::Scratch,
    missing: Vec<String>,
}

impl Flat {
    /// What a person reads when a submodule was not on this computer.
    pub fn note(&self) -> Option<String> {
        (!self.missing.is_empty()).then(|| {
            format!(
                "Submodules not on the server, so left out: {}. Run git submodule update --init in the project.\n",
                self.missing.join(", ")
            )
        })
    }
}

/// The submodule links of a tree: commit and path.
pub(super) async fn links(repo: &Path, tree: &str) -> Result<Vec<(String, String)>> {
    ensure!(object_id(tree), "Invalid tree");
    let mut cmd = git(repo);
    cmd.args(["ls-tree", "-r", "-z", tree]);
    let room = crate::scheduler::memory::room();
    let (status, out, _) = process::execute(&mut cmd, &[], |p| process::capture(p, room)).await?;
    ensure!(status.success() && !out.truncated, "Cannot read the tree");
    Ok(out
        .bytes
        .split(|b| *b == 0)
        .filter_map(|row| row.strip_prefix(b"160000 commit "))
        .filter_map(|row| {
            let (id, path) = std::str::from_utf8(row).ok()?.split_once('\t')?;
            object_id(id).then(|| (id.to_owned(), path.to_owned()))
        })
        .collect())
}

pub(super) fn object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(super) async fn has_submodules(repo: &Path, tree: &str) -> Result<bool> {
    Ok(!links(repo, tree).await?.is_empty())
}

/// The tree with every submodule's files in it. None when it has none.
pub(super) async fn flat(checkout: &Checkout, tree: &str) -> Result<Option<Flat>> {
    let repo = &checkout.path;
    let first = links(repo, tree).await?;
    if first.is_empty() {
        return Ok(None);
    }
    let scratch = process::scratch()?;
    let own = scratch.path().join("flat");
    fs::create_dir(&own).await?;
    let format = query(repo, &["rev-parse", "--show-object-format"]).await?;
    let format = format!("--object-format={format}");
    query(&own, &["init", "--quiet", "--bare", "--template=", &format]).await?;
    let mut stores = vec![objects(repo).await?];
    // Where a repository keeps the submodules it has downloaded.
    let mut homes = Vec::new();
    for of in ["--git-dir", "--git-common-dir"] {
        let dir = query(repo, &["rev-parse", "--path-format=absolute", of]).await?;
        homes.push(PathBuf::from(dir).join("modules"));
    }
    save_stores(&own, &stores).await?;
    let index = own.join("flat-index");
    let edit = async |args: &[&str]| {
        let mut cmd = git(&own);
        // Git edits an index only beside a work tree. No file is written there.
        cmd.env("GIT_INDEX_FILE", &index)
            .env("GIT_DIR", &own)
            .env("GIT_WORK_TREE", &own)
            .args(args);
        process::output(&mut cmd, 16384).await
    };
    edit(&["read-tree", tree]).await?;
    let mut missing = Vec::new();
    // A submodule can have its own: (tree that names it, its path, commit, homes).
    let mut queue: Vec<_> = first
        .into_iter()
        .map(|(id, path)| (tree.to_owned(), String::new(), path, id, homes.clone()))
        .collect();
    while let Some((parent, prefix, path, id, homes)) = queue.pop() {
        let whole = format!("{prefix}{path}");
        edit(&["update-index", "--force-remove", "--", &whole]).await?;
        let mut found = None;
        if let Some(name) = module_name(&own, &parent, &path).await {
            for home in &homes {
                let dir = home.join(&name);
                if !stores.contains(&dir.join("objects")) && dir.join("objects").is_dir() {
                    stores.push(dir.join("objects"));
                    save_stores(&own, &stores).await?;
                }
                if found.is_none()
                    && query(&own, &["cat-file", "-e", &format!("{id}^{{commit}}")])
                        .await
                        .is_ok()
                {
                    found = Some(dir.join("modules"));
                }
            }
        }
        let Some(home) = found else {
            missing.push(whole);
            continue;
        };
        let inner = query(&own, &["rev-parse", "--verify", &format!("{id}^{{tree}}")]).await?;
        edit(&["read-tree", &format!("--prefix={whole}/"), &inner]).await?;
        for (id, path) in links(&own, &inner).await? {
            queue.push((
                inner.clone(),
                format!("{whole}/"),
                path,
                id,
                vec![home.clone()],
            ));
        }
    }
    let tree = edit(&["write-tree"]).await?.trim().to_owned();
    missing.sort();
    Ok(Some(Flat {
        checkout: Checkout {
            path: own,
            base: checkout.base.clone(),
        },
        tree,
        _scratch: scratch,
        missing,
    }))
}

async fn save_stores(own: &Path, stores: &[PathBuf]) -> Result<()> {
    let mut list = String::new();
    for store in stores {
        let path = store.to_str().context("Unsupported path")?;
        ensure!(!path.contains('\n'), "Unsupported path");
        list += path;
        list.push('\n');
    }
    Ok(fs::write(own.join("objects/info/alternates"), list).await?)
}

/// The name `.gitmodules` gives the submodule at `path`: also the folder of
/// its repository, so only a plain relative path counts.
async fn module_name(repo: &Path, tree: &str, path: &str) -> Option<String> {
    let blob = format!("{tree}:.gitmodules");
    let list = query(
        repo,
        &[
            "config",
            "--blob",
            &blob,
            "--get-regexp",
            r"^submodule\..*\.path$",
        ],
    )
    .await
    .ok()?;
    let name = list.lines().find_map(|line| {
        let (key, value) = line.split_once(' ')?;
        (value == path).then_some(key.strip_prefix("submodule.")?.strip_suffix(".path")?)
    })?;
    Path::new(name)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then(|| name.to_owned())
        .filter(|n| !n.is_empty())
}

async fn files(repo: &Path, tree: &str, dir: &Path) -> Result<()> {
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
        .env("GIT_WORK_TREE", dir)
        .args(["checkout-index", "--all"])
        .arg(format!("--prefix={}/", dir.display()));
    process::output(&mut checkout, 16384)
        .await
        .context("Cannot write a copy of the code. Check the server's free disk space")?;
    Ok(())
}

/// Where a new worktree starts. When the checkout is on a branch the host
/// fetched after merging into it (`refs/subfloor/base/<branch>`), and that
/// fetched commit already contains HEAD, so every commit of the operator's
/// is in it: from there. Otherwise HEAD itself, as before any merge. The
/// operator's branch and files are never touched.
pub(super) async fn start(repo: &Path) -> Result<String> {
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

/// A tree merged with a later commit of the default branch.
pub(crate) struct Merged {
    pub tree: String,
    /// Files with conflict markers, or only one side's version.
    pub conflicts: Vec<String>,
    /// Files changed on both sides, and migrations of `tree` whose number a
    /// changed one on the other side has too.
    pub both: Vec<String>,
}

/// The folder and number of a migration: `db/migrations/` and `12` of
/// `db/migrations/0012_name.sql`.
fn migration(path: &str) -> Option<(&str, &str)> {
    let at = path.rfind("migrations/")? + "migrations/".len();
    let (folder, name) = path.split_at(at);
    let digits = name.len() - name.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    (digits > 0).then(|| (folder, name[..digits].trim_start_matches('0')))
}

const NAMES: usize = 1024 * 1024;

/// `tree`, which was made on `from`, merged with `tip`. Writes objects and
/// touches no worktree. None when `tip` already holds all of it.
pub(super) async fn merged_onto(
    repo: &Path,
    from: &str,
    tree: &str,
    tip: &str,
) -> Result<Option<Merged>> {
    // A commit of its own gives Git the history to merge from.
    let mut args = AUTHOR.to_vec();
    args.extend(["commit-tree", "--no-gpg-sign", "-p", from, "-m"]);
    args.extend(["This work", tree]);
    let own = query(repo, &args).await?;
    let mut merge = git(repo);
    merge.args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        tip,
        &own,
    ]);
    let (status, out, _) =
        process::execute(&mut merge, &[], |p| process::capture(p, NAMES)).await?;
    ensure!(
        matches!(status.code(), Some(0 | 1)) && !out.truncated,
        "Git could not merge the default branch"
    );
    let out = String::from_utf8(out.bytes).context("A file name is not UTF-8")?;
    let mut parts = out.split('\0').filter(|p| !p.is_empty());
    let merged = parts.next().context("Git returned no merge")?.to_owned();
    let mut conflicts: Vec<_> = parts.map(str::to_owned).collect();
    conflicts.dedup();
    ensure!(
        status.success() == conflicts.is_empty(),
        "Git named no conflicts"
    );
    if merged == query(repo, &["rev-parse", "--verify", &format!("{tip}^{{tree}}")]).await? {
        return Ok(None);
    }
    let changed = async |to: &str| -> Result<Vec<String>> {
        let mut diff = git(repo);
        diff.args(["diff", "--name-only", "-z", "--no-renames", from, to, "--"]);
        let names = process::output(&mut diff, NAMES).await?;
        Ok(names.split('\0').map(str::to_owned).collect())
    };
    let theirs: std::collections::HashSet<_> = changed(tip).await?.into_iter().collect();
    let numbers: std::collections::HashSet<_> =
        theirs.iter().filter_map(|name| migration(name)).collect();
    let both = changed(tree)
        .await?
        .into_iter()
        .filter(|name| !name.is_empty())
        .filter(|name| {
            theirs.contains(name) || migration(name).is_some_and(|m| numbers.contains(&m))
        })
        .collect();
    Ok(Some(Merged {
        tree: merged,
        conflicts,
        both,
    }))
}

/// Move a conversation's worktree to `tree` on the default branch at `tip`,
/// which becomes its recorded base. `before` is what the worktree must hold;
/// None starts again after a restart cut this off.
pub(super) async fn sync(path: &Path, before: Option<&str>, tip: &str, tree: &str) -> Result<()> {
    let path = fs::canonicalize(path).await?;
    top_level(&path).await?;
    if before.is_some() {
        ensure!(
            query(&path, &["rev-parse", "--symbolic-full-name", "HEAD"]).await? == "HEAD",
            "The conversation workspace is on a branch. Inspect it before resuming"
        );
    }
    let mut add = git(&path);
    add.args(["add", "-A", "--", ".", ":(top,exclude).subfloor-outputs"]);
    process::output(&mut add, 16384).await?;
    // The index holds every file of the work, so this also takes away what
    // the merge took away.
    if let Some(before) = before {
        ensure!(
            query(&path, &["write-tree"]).await? == before,
            "The checkout changed while saving its edits."
        );
        query(&path, &["read-tree", "-m", "-u", before, tree]).await?;
    } else {
        query(&path, &["read-tree", "--reset", "-u", tree]).await?;
    }
    query(&path, &["update-ref", BASE, tip]).await?;
    query(&path, &["reset", "--quiet", "--mixed", tip]).await?;
    let mut list = git(&path);
    list.args(["diff", "--name-only", "-z", "--no-renames"])
        .args(["--diff-filter=A", tip, tree, "--"])
        .args(NOTES);
    let names = process::output(&mut list, 4 << 20).await?;
    fs::write(brought(&path).await?, names).await?;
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

    pub async fn snapshot(&self) -> Result<String> {
        Ok(self.capture().await?.0)
    }

    // Use a throwaway index. Capture all non-ignored changes without staging
    // files in either the source checkout or the conversation worktree.
    /// The tree, and the notes of an agent that stay out of it: new files
    /// under the names harnesses keep instructions and memory in (`NOTES`).
    /// They go with the chat's worktree. A file the repository already has is
    /// ordinary work, and so is a new one the task asked for, which the agent
    /// lists in `KEEP`.
    pub async fn capture(&self) -> Result<(String, Vec<String>)> {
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
        let mut list = git(&self.path);
        list.env("GIT_INDEX_FILE", &index)
            .args(["diff", "--cached", "--name-only", "-z", "--no-renames"])
            .args(["--diff-filter=A", "HEAD", "--"])
            .args(NOTES);
        let keep = fs::read_to_string(self.path.join(KEEP))
            .await
            .unwrap_or_default();
        let host = fs::read_to_string(brought(&self.path).await?)
            .await
            .unwrap_or_default();
        let host: std::collections::HashSet<_> = host.split('\0').collect();
        let notes: Vec<String> = process::output(&mut list, 4 << 20)
            .await?
            .split('\0')
            .filter(|path| !path.is_empty() && !host.contains(path) && !kept(&keep, path))
            .map(str::to_owned)
            .collect();
        if !notes.is_empty() {
            let mut drop = git(&self.path);
            drop.env("GIT_INDEX_FILE", &index).args([
                "update-index",
                "--force-remove",
                "-z",
                "--stdin",
            ]);
            let paths = notes.join("\0") + "\0";
            let (status, _, _) =
                process::execute(&mut drop, paths.as_bytes(), |p| process::capture(p, 1024))
                    .await?;
            ensure!(
                status.success(),
                "Cannot leave the agent's notes out of the change"
            );
        }
        let id = run(&["write-tree"]).await?;
        Ok((id.trim_end().to_owned(), notes))
    }

    // A scratch index alone still lets git add store check output in the
    // project's object database. List new paths without reading their contents,
    // then have Git verify tracked entries against a fresh, stat-free index.
    pub async fn copy_matches(&self, dir: &Path, tree: &str) -> Result<bool> {
        Ok(self
            .copy_changes(dir, tree)
            .await?
            .is_some_and(|paths| paths.is_empty()))
    }

    pub async fn copy_changes(&self, dir: &Path, tree: &str) -> Result<Option<Vec<String>>> {
        Ok(self.check_copy(dir, tree, false).await?.0)
    }

    pub(super) async fn check_copy(
        &self,
        dir: &Path,
        tree: &str,
        allow_new: bool,
    ) -> Result<(Option<Vec<String>>, Vec<String>)> {
        if !fs::symlink_metadata(dir).await?.is_dir() {
            return Ok((None, Vec::new()));
        }
        match fs::symlink_metadata(dir.join(".git")).await {
            Ok(meta) if meta.is_file() && meta.len() == 0 => {}
            Ok(_) => return Ok((None, Vec::new())),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok((None, Vec::new())),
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
            async move { process::execute(&mut cmd, &[], |p| process::capture(p, 8192)).await }
        };
        let (status, _, _) = run(&["read-tree", tree]).await?;
        ensure!(status.success(), "Cannot read the candidate tree");
        // A snapshot removes tracked proof files too. A committed tree with
        // that reserved path would therefore fail the same identity check.
        let mut changed = Vec::new();
        let mut untracked = Vec::new();
        for (i, args) in [
            &["ls-files", "--cached", "-z", "--", ".subfloor-outputs"][..],
            &[
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                ".",
                ":(top,exclude).subfloor-outputs",
            ],
        ].into_iter().enumerate() {
            let list = if i == 1 && allow_new { &mut untracked } else { &mut changed };
            let (status, paths, _) = run(args).await?;
            ensure!(status.success(), "Cannot check candidate paths");
            list.extend(
                paths
                    .bytes
                    .split(|byte| *byte == 0)
                    .filter(|path| !path.is_empty())
                    .take(5)
                    .map(|path| String::from_utf8_lossy(path).into_owned()),
            );
        }
        let (status, _, _) = run(&["update-index", "--really-refresh"]).await?;
        ensure!(
            matches!(status.code(), Some(0 | 1)),
            "Cannot verify tracked files"
        );
        if !status.success() {
            let (diff, paths, _) =
                run(&["diff-files", "--name-only", "-z", "--no-renames"]).await?;
            ensure!(diff.success(), "Cannot name changed files");
            changed.extend(
                paths
                    .bytes
                    .split(|byte| *byte == 0)
                    .filter(|path| !path.is_empty())
                    .take(5)
                    .map(|path| String::from_utf8_lossy(path).into_owned()),
            );
            if changed.is_empty() {
                return Ok((None, untracked));
            }
        }
        changed.truncate(5);
        Ok((Some(changed), untracked))
    }

    // Export only objects reachable from the exact candidate tree. No refs,
    // commit history, ignored files, host paths or provider state are sent.
    pub async fn export(&self, tree: &str, scratch: &Path) -> Result<(tempfile::NamedTempFile, u64)> {
        let mut cmd = git(&self.path);
        cmd.args([
            "pack-objects",
            "--stdout",
            "--revs",
            "--quiet",
            "--threads=1",
        ]);
        let pack = tempfile::NamedTempFile::new_in(scratch)?;
        let output = tokio::fs::File::from_std(pack.reopen()?);
        let (status, bytes, errors) = process::execute(&mut cmd, format!("{tree}\n").as_bytes(), |mut p| async move {
            Ok(tokio::io::copy(&mut p, &mut { output }).await?)
        }).await?;
        ensure!(status.success(), "Cannot package the candidate: {}", crate::vault::detect::box_output(&errors.display()));
        Ok((pack, bytes))
    }

    pub async fn patch(&self, tree: &str) -> Result<String> {
        self.patch_from(&self.base, tree, true).await
    }

    /// Prints what `tree` adds to the base as the check of a push reads it
    /// (`push.sh`): moved files as moved, binary ones as text.
    pub fn added(&self, tree: &str) -> Command {
        let mut cmd = git(&self.path);
        cmd.args([
            "-c",
            "core.quotePath=false",
            "diff",
            "-M",
            "--text",
            "-U3",
            "--full-index",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &self.base,
            tree,
            "--",
            ".",
            ":(top,exclude).subfloor-outputs",
        ]);
        cmd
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
        process::output(&mut cmd, crate::scheduler::memory::room())
            .await
            .context("The computer has too little memory free to export these changes. They remain in the conversation worktree")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[tokio::test]
    async fn what_is_added_is_read_as_a_push_reads_it() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = root.path().join("repo");
        fs::create_dir(&repo)?;
        initialize(&repo).await?;
        query(&repo, &["config", "user.name", "Test"]).await?;
        query(&repo, &["config", "user.email", "test@example.com"]).await?;
        query(&repo, &["config", "diff.noprefix", "true"]).await?;
        let old = "an old line\n".repeat(20);
        fs::write(repo.join("old.py"), &old)?;
        query(&repo, &["add", "."]).await?;
        query(&repo, &["commit", "-qm", "Start"]).await?;
        fs::remove_file(repo.join("old.py"))?;
        fs::create_dir(repo.join("b"))?;
        fs::write(repo.join("b/new.py"), old + "one more\n")?;
        fs::write(repo.join("Über.bin"), b"\0\x01\nin the binary\n")?;
        query(&repo, &["add", "."]).await?;
        let checkout = Checkout {
            path: fs::canonicalize(&repo)?,
            base: query(&repo, &["rev-parse", "HEAD"]).await?,
        };
        let tree = query(&repo, &["write-tree"]).await?;
        let text = process::output(&mut checkout.added(&tree), 1 << 20).await?;
        let added: Vec<_> = text.lines().filter(|l| l.starts_with('+')).collect();
        assert_eq!(
            added,
            [
                "+++ b/b/new.py",
                "+one more",
                "+++ b/Über.bin",
                "+\0\u{1}",
                "+in the binary"
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn an_agents_notes_stay_out_and_asked_for_files_stay_in() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = root.path().join("repo");
        fs::create_dir(&repo)?;
        initialize(&repo).await?;
        query(&repo, &["config", "user.name", "Test"]).await?;
        query(&repo, &["config", "user.email", "test@example.com"]).await?;
        fs::write(repo.join("AGENTS.md"), "By hand.")?;
        fs::write(repo.join("app.py"), "1")?;
        query(&repo, &["add", "."]).await?;
        query(&repo, &["commit", "-qm", "Start"]).await?;
        let checkout = Checkout {
            path: fs::canonicalize(&repo)?,
            base: query(&repo, &["rev-parse", "HEAD"]).await?,
        };
        let names = async |tree: &str| query(&repo, &["ls-tree", "-r", "--name-only", tree]).await;
        // Work under other names, and an edit of a tracked file, always pass.
        fs::write(repo.join("AGENTS.md"), "Changed as asked.")?;
        fs::write(repo.join("app.py"), "2")?;
        fs::create_dir_all(repo.join("docs/.claude/skills/x"))?;
        fs::write(repo.join("docs/rules.md"), "A page.")?;
        let (plain, left) = checkout.capture().await?;
        assert_eq!(names(&plain).await?, "AGENTS.md\napp.py\ndocs/rules.md");
        assert!(left.is_empty());
        for note in [
            "Memory.md",
            "docs/CLAUDE.md",
            "docs/.claude/skills/x/SKILL.md",
        ] {
            fs::write(repo.join(note), "Remember this.")?;
        }
        // Staged or not.
        query(&repo, &["add", "Memory.md"]).await?;
        let (tree, left) = checkout.capture().await?;
        assert_eq!(tree, plain);
        assert_eq!(
            left,
            [
                "Memory.md",
                "docs/.claude/skills/x/SKILL.md",
                "docs/CLAUDE.md"
            ]
        );
        let text = query(&repo, &["show", &format!("{tree}:AGENTS.md")]).await?;
        assert_eq!(text, "Changed as asked.");
        // Nothing is deleted while the chat works.
        assert!(repo.join("Memory.md").exists());
        fs::create_dir(repo.join(".subfloor-outputs"))?;
        fs::write(repo.join(KEEP), "./docs/.claude/\ndocs/CLAUDE.md\n")?;
        let (tree, left) = checkout.capture().await?;
        assert_eq!(left, ["Memory.md"]);
        assert!(names(&tree).await?.contains("docs/CLAUDE.md"));
        assert!(names(&tree).await?.contains("skills/x/SKILL.md"));
        // An asked-for removal passes too.
        fs::remove_file(repo.join("AGENTS.md"))?;
        let (tree, _) = checkout.capture().await?;
        assert!(!names(&tree).await?.lines().any(|name| name == "AGENTS.md"));
        Ok(())
    }

    #[tokio::test]
    async fn submodules_come_with_the_copy_a_check_runs_in() -> Result<()> {
        let root = tempfile::tempdir()?;
        let make = async |name: &str, file: &str| -> Result<PathBuf> {
            let path = root.path().join(name);
            fs::create_dir(&path)?;
            initialize(&path).await?;
            query(&path, &["config", "user.name", "Test"]).await?;
            query(&path, &["config", "user.email", "test@example.com"]).await?;
            fs::write(path.join(file), name)?;
            query(&path, &["add", "."]).await?;
            query(&path, &["commit", "-qm", "Start"]).await?;
            Ok(path)
        };
        let nest = async |outer: &Path, inner: &Path, at: &str| -> Result<()> {
            let allow = ["-c", "protocol.allow=always", "submodule", "--quiet", "add"];
            let from = inner.to_str().unwrap();
            query(outer, &[&allow[..], &[from, at]].concat()).await?;
            query(outer, &["commit", "-qm", "Nest"]).await?;
            Ok(())
        };
        let deep = make("deep", "deep.txt").await?;
        let lib = make("lib", "lib.txt").await?;
        nest(&lib, &deep, "vendor/deep").await?;
        let gone = make("gone", "gone.txt").await?;
        let app = make("app", "app.txt").await?;
        nest(&app, &lib, "libs/lib").await?;
        nest(&app, &gone, "gone").await?;
        let mut deeper = git(&app);
        deeper.args([
            "-c",
            "protocol.allow=always",
            "submodule",
            "--quiet",
            "update",
        ]);
        deeper.args(["--init", "--recursive"]);
        process::output(&mut deeper, 16384).await?;
        fs::remove_dir_all(app.join(".git/modules/gone"))?;
        let checkout = Checkout {
            path: app.clone(),
            base: String::new(),
        };
        let tree = query(&app, &["rev-parse", "HEAD^{tree}"]).await?;
        assert!(has_submodules(&app, &tree).await?);
        let flat = flat(&checkout, &tree).await?.unwrap();
        let copy = root.path().join("copy");
        fs::create_dir(&copy)?;
        task_copy(&flat.checkout.path, &flat.tree, &copy).await?;
        assert_eq!(fs::read_to_string(copy.join("libs/lib/lib.txt"))?, "lib");
        let inner = copy.join("libs/lib/vendor/deep/deep.txt");
        assert_eq!(fs::read_to_string(&inner)?, "deep");
        assert!(flat.checkout.copy_matches(&copy, &flat.tree).await?);
        fs::write(inner, "changed")?;
        assert!(!flat.checkout.copy_matches(&copy, &flat.tree).await?);
        assert!(flat.note().unwrap().contains("left out: gone."));
        assert!(
            super::flat(
                &checkout,
                &query(&deep, &["rev-parse", "HEAD^{tree}"]).await?
            )
            .await
            .is_err()
        );
        Ok(())
    }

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
        assert_eq!(
            checkout.check_copy(&copy, &tree, true).await?,
            (Some(Vec::new()), vec!["-new file\n☃".to_owned()])
        );
        // A new path alone is enough, even for an unreadable build output.
        fs::set_permissions(&extra, fs::Permissions::from_mode(0o000))?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        fs::set_permissions(&extra, fs::Permissions::from_mode(0o644))?;
        fs::rename(&extra, &tracked)?;
        assert!(!checkout.copy_matches(&copy, &tree).await?);
        assert_eq!(
            checkout.check_copy(&copy, &tree, true).await?,
            (Some(vec![name.to_owned()]), Vec::new())
        );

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

#[cfg(test)]
mod sync_tests {
    use super::*;

    #[tokio::test]
    async fn a_reviews_work_copy_has_the_history_and_never_reaches_the_project() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = root.path().join("repo");
        fs::create_dir(&repo).await?;
        initialize(&repo).await?;
        let first = commit(&repo, "sum.py", "a - b").await;
        let base = commit(&repo, "other.py", "1").await;
        query(
            &repo,
            &["remote", "add", "origin", "https://private.example/x"],
        )
        .await?;
        fs::write(repo.join("sum.py"), "a + b").await?;
        fs::write(repo.join("new.py"), "2").await?;
        let checkout = Checkout {
            path: fs::canonicalize(&repo).await?,
            base: base.clone(),
        };
        let tree = checkout.snapshot().await?;
        let before = query(&repo, &["count-objects", "-v"]).await?;
        let work = root.path().join("work");
        work_copy(&checkout, &tree, &work).await?;
        // The candidate is what is staged, on the project's own history.
        let log = query(&work, &["log", "--format=%H"]).await?;
        assert!(log.starts_with(&base) && log.contains(&first));
        assert_eq!(query(&work, &["write-tree"]).await?, tree);
        assert_eq!(
            query(&work, &["status", "--porcelain"]).await?,
            "A  new.py\nM  sum.py"
        );
        assert_eq!(query(&work, &["remote"]).await?, "");
        // Whatever a review does there stays there.
        fs::write(work.join("sum.py"), "untrusted").await?;
        commit(&work, "built.txt", "output").await;
        assert_eq!(query(&repo, &["count-objects", "-v"]).await?, before);
        assert_eq!(checkout.snapshot().await?, tree);
        assert_eq!(query(&repo, &["rev-parse", "HEAD"]).await?, base);
        Ok(())
    }

    async fn commit(repo: &Path, name: &str, text: &str) -> String {
        fs::write(repo.join(name), text).await.unwrap();
        query(repo, &["add", "-A"]).await.unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let args = [&who[..], &["commit", "--quiet", "--no-gpg-sign", "-m", "x"]].concat();
        query(repo, &args).await.unwrap();
        query(repo, &["rev-parse", "HEAD"]).await.unwrap()
    }

    #[tokio::test]
    async fn a_worktree_follows_the_default_branch_and_can_start_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).await.unwrap();
        let (repo, work) = (root.join("repo"), root.join("trees/work"));
        fs::create_dir(&repo).await.unwrap();
        initialize(&repo).await.unwrap();
        commit(&repo, "a", "1\n2\n3\n4\n5\n").await;
        let base = commit(&repo, "gone", "x\n").await;
        place(&repo, &work, &base).await.unwrap();
        fs::write(work.join("a"), "1\n2\n3\n4\nfive\n")
            .await
            .unwrap();
        fs::write(work.join("new"), "n\n").await.unwrap();
        let tree = task_tree(&work, true).await.unwrap();

        // Nothing new for this work, or nothing left of it.
        let merge = async |tip: &str| merged_onto(&repo, &base, &tree, tip).await.unwrap();
        fs::remove_file(repo.join("gone")).await.unwrap();
        let tip = commit(&repo, "b", "b\n").await;
        let clean = merge(&tip).await.unwrap();
        assert!(clean.conflicts.is_empty() && clean.both.is_empty());

        // Edits the review did not see are never moved.
        assert!(sync(&work, Some(&base), &tip, &clean.tree).await.is_err());
        // The second time stands for a restart in between.
        for before in [Some(tree.as_str()), None] {
            sync(&work, before, &tip, &clean.tree).await.unwrap();
            assert_eq!(task_tree(&work, true).await.unwrap(), clean.tree);
            assert_eq!(query(&work, &["rev-parse", "HEAD"]).await.unwrap(), tip);
            assert_eq!(query(&work, &["rev-parse", BASE]).await.unwrap(), tip);
            assert!(work.join("b").is_file() && !work.join("gone").exists());
        }

        let near = commit(&repo, "a", "one\n2\n3\n4\n5\n").await;
        let both = merge(&near).await.unwrap();
        assert!(both.conflicts.is_empty() && both.both == ["a"]);
        let same = commit(&repo, "a", "one\n2\n3\n4\n5!\n").await;
        let conflict = merge(&same).await.unwrap();
        assert_eq!(conflict.conflicts, ["a"]);
        let shown = format!("{}:a", conflict.tree);
        let text = query(&repo, &["show", &shown]).await.unwrap();
        assert!(text.contains("<<<<<<<"));
        fs::write(repo.join("new"), "n\n").await.unwrap();
        let all = commit(&repo, "a", "1\n2\n3\n4\nfive\n").await;
        assert!(merge(&all).await.is_none());
    }

    #[tokio::test]
    async fn two_migrations_with_one_number_are_an_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let repo = fs::canonicalize(dir.path()).await.unwrap();
        initialize(&repo).await.unwrap();
        fs::create_dir_all(repo.join("db/migrations"))
            .await
            .unwrap();
        let base = commit(&repo, "db/migrations/0011_start.sql", "x\n").await;
        let ours = commit(&repo, "db/migrations/0012_ours.sql", "x\n").await;
        let tree = query(&repo, &["rev-parse", &format!("{ours}^{{tree}}")])
            .await
            .unwrap();
        query(&repo, &["checkout", "-q", "--detach", &base])
            .await
            .unwrap();
        let merge = async |tip: &str| merged_onto(&repo, &base, &tree, tip).await.unwrap();
        let other = commit(&repo, "db/migrations/0013_other.sql", "x\n").await;
        assert!(merge(&other).await.unwrap().both.is_empty());
        let same = commit(&repo, "db/migrations/0012_theirs.sql", "x\n").await;
        let clash = merge(&same).await.unwrap();
        assert!(clash.conflicts.is_empty());
        assert_eq!(clash.both, ["db/migrations/0012_ours.sql"]);
        // A number elsewhere is no migration's.
        assert_eq!(migration("docs/0012_note.md"), None);
        assert_eq!(migration("migrations/README.md"), None);
    }
}
