//! The local branch of a sprint: its units' approved trees, one commit each
//! on top of the last. Only the server writes `refs/subfloor/sprint/<run>`;
//! no agent and no push ever sees it.
use super::{
    git::{self, git},
    process,
};
use anyhow::{Result, ensure};
use std::path::Path;
use uuid::Uuid;

async fn query(dir: &Path, args: &[&str]) -> Result<String> {
    let value = process::output(git(dir).args(args), 16384).await?;
    Ok(value.trim_end().to_owned())
}

pub(crate) async fn tree_of(repo: &Path, commit: &str) -> Result<String> {
    query(
        repo,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
    )
    .await
}

/// `tree` as a commit on `parent`, or `parent` itself where nothing changed.
pub(crate) async fn commit(repo: &Path, parent: &str, tree: &str, message: &str) -> Result<String> {
    if tree_of(repo, parent).await? == tree {
        return Ok(parent.to_owned());
    }
    let mut args = git::AUTHOR.to_vec();
    args.extend(["commit-tree", "--no-gpg-sign", "-p", parent, "-m"]);
    args.extend([message, tree]);
    query(repo, &args).await
}

/// Keep the branch at `tip`, so Git never collects what it holds.
pub(crate) async fn keep(repo: &Path, sprint: Uuid, tip: &str) -> Result<()> {
    let name = format!("refs/subfloor/sprint/{sprint}");
    query(repo, &["update-ref", &name, tip]).await?;
    Ok(())
}

/// Show the branch at `tip` in the sprint's own worktree. Its recorded base
/// stays. It may hold only what the host put there: the files PLN planned
/// on, or the branch at an earlier commit.
pub(crate) async fn show(path: &Path, base: &str, tip: &str) -> Result<()> {
    let held = git::task_tree(path, true).await?;
    let known = query(path, &["log", "--format=%T", &format!("{base}..{tip}")]).await?;
    ensure!(
        known.lines().any(|tree| tree == held) || held == tree_of(path, base).await?,
        "The sprint's own worktree has edits"
    );
    git::sync(path, None, base, &tree_of(path, tip).await?).await
}

/// Put the branch another sprint left at `tip` in a fresh worktree, on the
/// commit of the default branch it was built on. Nothing changes the second
/// time.
pub(crate) async fn take_up(path: &Path, tip: &str) -> Result<()> {
    let base = query(path, &["merge-base", "HEAD", tip]).await?;
    let tree = tree_of(path, tip).await?;
    let held = git::task_tree(path, true).await?;
    ensure!(
        held == tree || held == tree_of(path, "HEAD").await?,
        "The sprint's own worktree has edits"
    );
    git::sync(path, None, &base, &tree).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_branch_grows_by_one_commit_a_unit_and_shows_in_the_worktree() {
        let home = tempfile::tempdir().unwrap();
        let repo = home.path().join("repo");
        let own = home.path().join("own");
        std::fs::create_dir(&repo).unwrap();
        crate::runner::init_repo(&repo).await.unwrap();
        let base = query(&repo, &["rev-parse", "HEAD"]).await.unwrap();
        crate::runner::place(&repo, &own, &base).await.unwrap();
        std::fs::write(own.join("a.txt"), "one\n").unwrap();
        let planned = git::task_tree(&own, true).await.unwrap();
        // Edits PLN planned on open the branch.
        let first = commit(&repo, &base, &planned, "Start").await.unwrap();
        assert_ne!(first, base);
        assert_eq!(
            commit(&repo, &first, &planned, "Nothing").await.unwrap(),
            first
        );
        let unit = home.path().join("unit");
        crate::runner::place(&repo, &unit, &first).await.unwrap();
        std::fs::write(unit.join("b.txt"), "two\n").unwrap();
        // An instruction file the task asked for is work like any other.
        std::fs::write(unit.join("CLAUDE.md"), "Asked for.\n").unwrap();
        std::fs::create_dir(unit.join(".subfloor-outputs")).unwrap();
        std::fs::write(unit.join(".subfloor-outputs/keep"), "CLAUDE.md\n").unwrap();
        let made = git::task_tree(&unit, true).await.unwrap();
        let tip = commit(&repo, &first, &made, "Unit 1").await.unwrap();
        keep(&repo, Uuid::nil(), &tip).await.unwrap();
        show(&own, &base, &tip).await.unwrap();
        assert_eq!(std::fs::read_to_string(own.join("b.txt")).unwrap(), "two\n");
        assert_eq!(git::task_tree(&own, true).await.unwrap(), made);
        // A note of an agent's own there still stays out.
        std::fs::write(own.join("AGENTS.md"), "Mine.\n").unwrap();
        assert_eq!(git::task_tree(&own, true).await.unwrap(), made);
        std::fs::remove_file(own.join("AGENTS.md")).unwrap();
        assert_eq!(
            crate::runner::base_revision(&repo, &own).await.unwrap(),
            base
        );
        // Shown twice changes nothing; someone's own edit is never lost.
        show(&own, &base, &tip).await.unwrap();
        // Another sprint takes it up, also when the default branch moved on.
        std::fs::write(repo.join("later.txt"), "later\n").unwrap();
        let later = git::task_tree(&repo, true).await.unwrap();
        let moved = commit(&repo, &base, &later, "Later").await.unwrap();
        let next = home.path().join("next");
        crate::runner::place(&repo, &next, &moved).await.unwrap();
        for _ in 0..2 {
            take_up(&next, &tip).await.unwrap();
            assert_eq!(query(&next, &["rev-parse", "HEAD"]).await.unwrap(), base);
            assert_eq!(git::task_tree(&next, true).await.unwrap(), made);
            assert!(!next.join("later.txt").exists());
        }
        std::fs::write(next.join("mine.txt"), "mine\n").unwrap();
        assert!(take_up(&next, &tip).await.is_err());
        std::fs::write(own.join("mine.txt"), "mine\n").unwrap();
        assert!(show(&own, &base, &tip).await.is_err());
        assert!(own.join("mine.txt").is_file());
    }
}
