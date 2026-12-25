//! The project checkout follows a merge, without a credential in sight. The
//! second hop of the host fetch copies the new default branch from the host's
//! scratch repository into `refs/subfloor/base/<branch>`, a ref the server owns. Then
//! a clean checkout on the default branch is fast-forwarded; anything else is
//! left exactly as it is. Nothing here rewrites, resets or deletes a commit.
use super::{git::git, process};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, path::Path};

/// The ref new worktrees on `branch` start from once a merge into it has
/// been fetched: `refs/subfloor/base/<branch>`, a ref only the server writes.
pub(crate) fn base_ref(branch: &str) -> String {
    format!("refs/subfloor/base/{branch}")
}

fn oid(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

async fn query(dir: &Path, args: &[&str]) -> Result<String> {
    let value = process::output(git(dir).args(args), 16384).await?;
    Ok(value.trim_end().to_owned())
}

/// The default branch as the project's clone recorded it, without the network.
pub(crate) async fn default_branch(repo: &Path) -> Option<String> {
    let head = ["symbolic-ref", "-q", "refs/remotes/origin/HEAD"];
    let name = query(repo, &head).await.ok()?;
    Some(name.strip_prefix("refs/remotes/origin/")?.to_owned())
}

/// Where the project's default branch is, as this clone knows it: its own
/// branch, GitHub's when last fetched, and what the host fetched after a
/// merge. Without a remote it is `main`, `master` or the branch checked out.
pub(crate) async fn default_heads(repo: &Path) -> Result<Vec<String>> {
    let mut name = default_branch(repo).await;
    for usual in ["main", "master"] {
        let known = format!("refs/heads/{usual}");
        if name.is_none()
            && query(repo, &["rev-parse", "-q", "--verify", &known])
                .await
                .is_ok()
        {
            name = Some(usual.into());
        }
    }
    let name = match name {
        Some(name) => name,
        None => query(repo, &["symbolic-ref", "-q", "--short", "HEAD"]).await?,
    };
    let refs = [
        format!("refs/heads/{name}"),
        format!("refs/remotes/origin/{name}"),
        base_ref(&name),
    ];
    let mut args = vec!["for-each-ref", "--format=%(objectname)", "--"];
    args.extend(refs.iter().map(String::as_str));
    let mut heads: Vec<String> = query(repo, &args)
        .await?
        .lines()
        .map(str::to_owned)
        .collect();
    heads.retain(|id| oid(id));
    heads.sort();
    heads.dedup();
    Ok(heads)
}

/// The trees of the last commits behind these, each with the time in
/// milliseconds of the newest commit that has it.
pub(crate) async fn trees(repo: &Path, heads: &[String]) -> Result<HashMap<String, i64>> {
    let mut found = HashMap::new();
    if heads.is_empty() {
        return Ok(found);
    }
    let mut log = git(repo);
    log.args(["log", "--format=%T %ct", "--max-count=2000"])
        .args(heads)
        .arg("--");
    for line in process::output(&mut log, 512 * 1024).await?.lines() {
        if let Some((tree, at)) = line.split_once(' ')
            && let Ok(at) = at.parse::<i64>()
        {
            let newest = found.entry(tree.to_owned()).or_insert(0);
            *newest = at.saturating_mul(1000).max(*newest);
        }
    }
    Ok(found)
}

/// Copy `expect` from the scratch repository into the base ref of `branch`.
/// The fetch runs in the project without any token; the ref is only set
/// when it names exactly the commit the first hop fetched.
pub(crate) async fn import(repo: &Path, scratch: &Path, branch: &str, expect: &str) -> Result<()> {
    ensure!(oid(expect), "Invalid fetched commit");
    let incoming = "refs/subfloor/incoming";
    let mut fetch = git(repo);
    fetch
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "fetch.recurseSubmodules=no",
        ])
        .args([
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--",
        ])
        .arg(scratch)
        .arg(format!("+refs/heads/subfloor-base:{incoming}"));
    process::output(&mut fetch, 16384)
        .await
        .context("Couldn't copy the fetched branch into the project")?;
    let found = query(
        repo,
        &["rev-parse", "--verify", &format!("{incoming}^{{commit}}")],
    )
    .await;
    let _ = query(repo, &["update-ref", "-d", incoming]).await;
    ensure!(
        found.as_deref().ok() == Some(expect),
        "The fetched branch changed on the way in"
    );
    query(repo, &["update-ref", &base_ref(branch), expect]).await?;
    Ok(())
}

/// What happened to the operator's own checkout after a merge.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Checkout {
    /// Fast-forwarded to the new default branch.
    Updated,
    /// Already at the new default branch.
    Current,
    /// Tracked files have uncommitted changes, or the fast-forward would
    /// overwrite local files: left alone.
    Dirty,
    /// On another branch or a detached HEAD: left alone.
    OtherBranch,
    /// Local commits the default branch doesn't have: left alone.
    Diverged,
    /// The checkout uses Git filters (LFS, smudge or clean drivers). The
    /// server's Git runs without the operator's own settings, so it would
    /// write different files: left alone.
    Filters,
    /// The project turned this off.
    Off,
}

impl Checkout {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Checkout::Updated => "updated",
            Checkout::Current => "current",
            Checkout::Dirty => "dirty",
            Checkout::OtherBranch => "other_branch",
            Checkout::Diverged => "diverged",
            Checkout::Filters => "filters",
            Checkout::Off => "off",
        }
    }
}

/// Is `older` an ancestor of (or equal to) `newer`?
pub(crate) async fn ancestor(repo: &Path, older: &str, newer: &str) -> Result<bool> {
    let mut cmd = git(repo);
    cmd.args(["merge-base", "--is-ancestor", older, newer]);
    let (status, _, _) = process::execute(&mut cmd, &[], |p| process::capture(p, 1024)).await?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => anyhow::bail!("Couldn't compare commits"),
    }
}

/// Whether updating files here could run or need a Git filter driver: one
/// named in the project's own config, in `.git/info/attributes`, in an
/// attributes file the config points at, or in any `.gitattributes` of
/// `base`. Unsure counts as yes.
async fn filtered(repo: &Path, base: &str) -> bool {
    let config = query(
        repo,
        &[
            "config",
            "--local",
            "--get-regexp",
            r"^filter\.|^core\.attributesfile$",
        ],
    )
    .await;
    if config.is_ok_and(|c| !c.is_empty()) {
        return true;
    }
    let info = query(repo, &["rev-parse", "--git-path", "info/attributes"]).await;
    match info {
        Ok(path) => match tokio::fs::read_to_string(repo.join(path)).await {
            Ok(text) if text.contains("filter") => return true,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return true,
        },
        Err(_) => return true,
    }
    let mut grep = git(repo);
    grep.args([
        "grep",
        "-q",
        "-I",
        "-e",
        "filter",
        base,
        "--",
        ":(glob)**/.gitattributes",
    ]);
    match process::execute(&mut grep, &[], |p| process::capture(p, 1024)).await {
        Ok((status, _, _)) => status.code() != Some(1),
        Err(_) => true,
    }
}

/// Fast-forward the checkout to `base` when it is clean, on `default` and
/// behind it. The decision is made from Git's own answers each time.
pub(crate) async fn follow(
    repo: &Path,
    default: &str,
    base: &str,
    enabled: bool,
) -> Result<Checkout> {
    ensure!(oid(base), "Invalid base commit");
    if !enabled {
        return Ok(Checkout::Off);
    }
    let branch = query(repo, &["symbolic-ref", "-q", "HEAD"])
        .await
        .unwrap_or_default();
    if branch != format!("refs/heads/{default}") {
        return Ok(Checkout::OtherBranch);
    }
    let head = query(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    if head == base {
        return Ok(Checkout::Current);
    }
    if !ancestor(repo, &head, base).await? {
        return Ok(if ancestor(repo, base, &head).await? {
            Checkout::Current
        } else {
            Checkout::Diverged
        });
    }
    if filtered(repo, base).await {
        return Ok(Checkout::Filters);
    }
    let status = query(repo, &["status", "--porcelain", "--untracked-files=no"]).await?;
    if !status.is_empty() {
        return Ok(Checkout::Dirty);
    }
    // --ff-only refuses anything but a fast-forward, and Git refuses to
    // overwrite local changes or untracked files: then it is left alone.
    let mut merge = git(repo);
    merge.args(["merge", "--ff-only", "--quiet", "--no-stat", base]);
    let (status, _, _) = process::execute(&mut merge, &[], |p| process::capture(p, 16384)).await?;
    if !status.success() {
        return Ok(Checkout::Dirty);
    }
    let now = query(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    ensure!(now == base, "The checkout moved during the update");
    Ok(Checkout::Updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    async fn run(dir: &Path, args: &[&str]) -> String {
        let mut cmd = git(dir);
        cmd.args(["-c", "user.name=T", "-c", "user.email=t@example.test"])
            .args(args);
        process::output(&mut cmd, 16384)
            .await
            .unwrap()
            .trim_end()
            .to_owned()
    }

    async fn commit(dir: &Path, file: &str, text: &str) -> String {
        fs::write(dir.join(file), text).unwrap();
        run(dir, &["add", "--", file]).await;
        run(dir, &["commit", "-q", "--no-gpg-sign", "-m", file]).await;
        run(dir, &["rev-parse", "HEAD"]).await
    }

    #[tokio::test]
    async fn the_checkout_only_moves_forward_when_clean_and_on_the_default_branch() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        run(
            repo,
            &["init", "-q", "--template=", "--initial-branch=main"],
        )
        .await;
        let first = commit(repo, "a", "1").await;
        let second = commit(repo, "a", "2").await;
        run(repo, &["reset", "-q", "--hard", &first]).await;

        assert_eq!(
            follow(repo, "main", &second, false).await.unwrap(),
            Checkout::Off
        );
        // Dirty: a tracked change stays, HEAD stays.
        fs::write(repo.join("a"), "local").unwrap();
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Dirty
        );
        assert_eq!(fs::read_to_string(repo.join("a")).unwrap(), "local");
        assert_eq!(run(repo, &["rev-parse", "HEAD"]).await, first);
        run(repo, &["checkout", "-q", "--", "a"]).await;
        // Another branch: left alone.
        run(repo, &["checkout", "-q", "-b", "feature"]).await;
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::OtherBranch
        );
        run(repo, &["checkout", "-q", "main"]).await;
        // A local commit the default branch lacks: never lost.
        let local = commit(repo, "b", "mine").await;
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Diverged
        );
        assert_eq!(run(repo, &["rev-parse", "HEAD"]).await, local);
        run(repo, &["reset", "-q", "--hard", &first]).await;
        // Clean and behind: fast-forwarded; again: current.
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Updated
        );
        assert_eq!(run(repo, &["rev-parse", "HEAD"]).await, second);
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Current
        );
        // Ahead of the base: current, nothing moves.
        let ahead = commit(repo, "c", "more").await;
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Current
        );
        assert_eq!(run(repo, &["rev-parse", "HEAD"]).await, ahead);
        // A filter driver anywhere: left alone, it would write other files.
        run(repo, &["reset", "-q", "--hard", &first]).await;
        run(
            repo,
            &["config", "filter.x.smudge", "touch /nonexistent/ran"],
        )
        .await;
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Filters
        );
        run(repo, &["config", "--unset", "filter.x.smudge"]).await;
        fs::write(repo.join(".git/info/attributes"), "* filter=x\n").unwrap_or_else(|_| {
            fs::create_dir_all(repo.join(".git/info")).unwrap();
            fs::write(repo.join(".git/info/attributes"), "* filter=x\n").unwrap();
        });
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Filters
        );
        fs::remove_file(repo.join(".git/info/attributes")).unwrap();
        run(repo, &["checkout", "-q", "-b", "lfs"]).await;
        let lfs = commit(repo, ".gitattributes", "*.bin filter=lfs\n").await;
        run(repo, &["checkout", "-q", "main"]).await;
        assert_eq!(
            follow(repo, "main", &lfs, true).await.unwrap(),
            Checkout::Filters
        );
        assert_eq!(run(repo, &["rev-parse", "HEAD"]).await, first);
        assert_eq!(
            follow(repo, "main", &second, true).await.unwrap(),
            Checkout::Updated
        );
    }
}
