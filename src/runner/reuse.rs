//! Paths and first comments from the exact trees under review. Read Git
//! objects, so untracked files and symlink targets never enter the list.
use super::{Job, git, process};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

pub(crate) async fn changed(
    job: &Job,
    from: &str,
    tree: &str,
    created: bool,
) -> Result<Vec<String>> {
    let mut cmd = git::git(&job.worktree);
    cmd.arg("diff");
    if created {
        cmd.arg("--diff-filter=A");
    }
    cmd.args([
        "--name-only",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        from,
        tree,
        "--",
        ".",
        ":(top,exclude).subfloor-outputs",
    ]);
    let paths = process::output(&mut cmd, crate::scheduler::memory::room()).await?;
    Ok(paths.split_terminator('\0').map(String::from).collect())
}

pub(crate) async fn paths(job: &Job, tree: &str) -> Result<Vec<String>> {
    let mut list = git::git(&job.worktree);
    list.args(["ls-tree", "-r", "-z", "--name-only", tree]);
    let paths = process::output(&mut list, crate::scheduler::memory::room()).await?;
    Ok(paths
        .split_terminator('\0')
        .filter(|p| !p.starts_with(".subfloor-outputs/"))
        .map(String::from)
        .collect())
}

/// One tree listing and one search, including files without comments.
pub(crate) async fn files(job: &Job, tree: &str) -> Result<BTreeMap<String, String>> {
    let mut files: BTreeMap<_, _> = paths(job, tree)
        .await?
        .into_iter()
        .map(|p| (p, String::new()))
        .collect();
    let mut grep = git::git(&job.worktree);
    grep.args([
        "grep",
        "-I",
        "--no-color",
        "--no-textconv",
        "-m1",
        "-z",
        "-E",
        r#"^[[:space:]]*(//|/\*|#([^!]|$)|--|<!--|"""|;|%)"#,
        tree,
        "--",
        ".",
        ":(top,exclude).subfloor-outputs",
    ]);
    let (status, out, _) = process::execute(&mut grep, &[], |p| {
        process::capture(p, crate::scheduler::memory::room())
    })
    .await?;
    ensure!(!out.truncated && matches!(status.code(), Some(0 | 1)));
    let output = String::from_utf8_lossy(&out.bytes);
    let mut rest = output.as_ref();
    while let Some((name, body)) = rest.split_once('\0') {
        let (comment, next) = body.split_once('\n').unwrap_or((body, ""));
        if let Some((_, path)) = name.split_once(':')
            && let Some(line) = files.get_mut(path)
        {
            *line = comment.trim().to_owned();
        }
        rest = next;
    }
    Ok(files)
}
