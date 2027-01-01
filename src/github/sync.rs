//! After a merge: the host fetches the default branch in two hops, so the
//! token never reaches a process that reads the project's Git config.
//! 1. A sandboxed child like the push (network for it alone, token on a
//!    pipe, project objects read-only) fetches GitHub into a scratch bare
//!    repository the server made.
//! 2. A local fetch in the project, with no token, copies that one commit
//!    from the scratch repository into `refs/subfloor/base/<branch>`.
use super::{credential, push};
use crate::runner::{follow, process};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::time::timeout;
use uuid::Uuid;

/// One fetch per project at a time: both hops write the same refs.
static FETCHING: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Mutex::default);

fn slot(project: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    FETCHING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(project)
        .or_default()
        .clone()
}

/// Everything the repository shows, into an empty folder of the caller's: every
/// branch, tag and head of a pull request, which also keeps the commits of a
/// deleted branch. For the Release audit.
pub(crate) async fn mirror(project: Uuid, repository: &str, into: &Path) -> Result<()> {
    const LIMIT: u64 = 30 * 60;
    let remote = push::remote(repository).context("Invalid repository")?;
    // The script's own objects, of which there are none here.
    let none = process::scratch()?;
    std::fs::create_dir(none.path().join("info"))?;
    let token = credential::token(project)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let pipe = push::token_pipe(&token.value)?;
    let mut cmd = push::child(&pipe, LIMIT);
    let mut binds = vec![into];
    binds.extend(remote.bind.as_deref());
    cmd.args(push::sandbox_with(none.path(), &binds))
        .args(["--", "/bin/sh", "-eu", "-c"])
        .args([include_str!("../runner/fetch.sh"), "fetch"])
        .arg(into)
        .args(["*", "", &remote.url, remote.protocol]);
    let run = process::execute(&mut cmd, &[], |pipe| process::capture(pipe, 4096));
    let result = timeout(Duration::from_secs(LIMIT), run).await;
    drop(cmd);
    drop(pipe);
    token.used().await;
    let (status, ..) = result.context("The fetch timed out")??;
    ensure!(
        status.success(),
        "Couldn't fetch the repository from GitHub"
    );
    Ok(())
}

/// Fetch `default` from the bound repository into its `refs/subfloor/base/` ref.
/// `have` is a commit the project already has. Returns the fetched commit.
pub(crate) async fn fetch(
    project: Uuid,
    path: &Path,
    repository: &str,
    default: &str,
    have: &str,
) -> Result<String> {
    ensure!(super::broker::valid_base(default), "Invalid default branch");
    let slot = slot(project);
    let _one = slot.lock().await;
    ensure!(
        matches!(have.len(), 40 | 64) && have.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid base commit"
    );
    let remote = push::remote(repository).context("Invalid repository")?;
    let objects = path.join(".git/objects");
    let info = objects.join("info");
    ensure!(
        tokio::fs::canonicalize(&info).await.ok().as_ref() == Some(&info),
        "The project's Git objects moved"
    );
    let scratch = process::scratch()?;
    let token = credential::token(project)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let pipe = push::token_pipe(&token.value)?;
    let mut cmd = push::child(&pipe, process::PROCESSOR);
    let mut binds = vec![scratch.path()];
    binds.extend(remote.bind.as_deref());
    cmd.args(push::sandbox_with(&objects, &binds))
        .args([
            "--",
            "/bin/sh",
            "-eu",
            "-c",
            include_str!("../runner/fetch.sh"),
            "fetch",
        ])
        .arg(scratch.path())
        .args([default, have, &remote.url, remote.protocol]);
    let run = process::execute(&mut cmd, &[], |pipe| process::capture(pipe, 4096));
    let result = timeout(Duration::from_secs(180), run).await;
    drop(cmd);
    drop(pipe);
    token.used().await;
    let (status, out, _) = result.context("The fetch timed out")??;
    ensure!(
        status.success(),
        "Couldn't fetch the default branch from GitHub"
    );
    let text = String::from_utf8_lossy(&out.bytes);
    let commit = text.lines().last().unwrap_or_default().trim().to_owned();
    ensure!(
        commit.len() == have.len()
            && commit
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')),
        "The fetch returned no commit"
    );
    // The second hop runs outside the sandbox: point the scratch repository's
    // alternates at the project's objects where the host sees them.
    let alternates = scratch.path().join("objects/info/alternates");
    tokio::fs::write(&alternates, format!("{}\n", objects.display())).await?;
    follow::import(path, scratch.path(), default, &commit).await?;
    Ok(commit)
}
