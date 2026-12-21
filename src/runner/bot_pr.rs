//! Reconstruct one two-file update in a private Git database. Only an
//! exact proof can be materialized in a detached conversation worktree.
use super::{Job, Outcome, acceptance, bundle, git, process};
use crate::github::bot_pr::Source;
use anyhow::{Context, Result, ensure};
use std::{os::unix::fs::MetadataExt, path::Path};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
};

const PROOF: &str = include_str!("bot_pr.sh");
const FILES: [&str; 2] = ["package.json", "package-lock.json"];

pub(crate) struct Base {
    tree: String,
    pub manifest: Vec<u8>,
    pub lock: Vec<u8>,
}

fn oid(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

// Never pass imported bytes to a clean/smudge driver. check-attr only
// inspects attributes and does not run the configured drivers.
async fn no_filters(path: &Path) -> Result<()> {
    let raw = process::output(
        git::git(path)
            .args(["check-attr", "--cached", "-z", "--all", "--"])
            .args(FILES),
        16384,
    )
    .await?;
    for attribute in raw.split_terminator('\0').skip(1).step_by(3) {
        ensure!(attribute != "filter");
    }
    Ok(())
}

pub(crate) async fn inspect(path: &Path, base: &str, manifest: usize, lock: usize) -> Result<Base> {
    ensure!(oid(base) && acceptance::resolve(path).await? == base);
    let mut cmd = bundle::source_command(path).await?;
    cmd.args([PROOF, "source", base, "base"])
        .arg(manifest.to_string())
        .arg(lock.to_string());
    let raw = process::output(&mut cmd, manifest + lock + 43).await?;
    let mut fields = raw.split_terminator('\0');
    let tree = fields.next().context("Missing tree")?;
    let old = fields.next().context("Missing manifest")?;
    let prior = fields.next().context("Missing lockfile")?;
    ensure!(oid(tree) && fields.next().is_none() && acceptance::resolve(path).await? == base);
    no_filters(path).await?;
    Ok(Base {
        tree: tree.into(),
        manifest: old.as_bytes().into(),
        lock: prior.as_bytes().into(),
    })
}

pub(crate) async fn prove(path: &Path, source: &Source, files: &[Vec<u8>; 2]) -> Result<String> {
    ensure!(
        [&source.base, &source.tree, &source.manifest, &source.lock]
            .into_iter()
            .all(|s| oid(s))
    );
    let mut cmd = bundle::object_command(path).await?;
    cmd.args([
        PROOF,
        "source",
        &source.base,
        "prove",
        &source.tree,
        &source.manifest,
        &source.lock,
    ])
    .arg(files[0].len().to_string());
    let (status, out, _) = process::execute(&mut cmd, &files.concat(), |pipe| {
        process::capture(pipe, 4 * 1024 * 1024)
    })
    .await?;
    ensure!(status.success() && !out.truncated);
    Ok(String::from_utf8(out.bytes)?)
}

async fn checked_file(path: &Path, expected: &[u8]) -> Result<fs::File> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .await?;
    let meta = file.metadata().await?;
    ensure!(meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o111 == 0);
    let mut bytes = vec![];
    (&mut file)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes == expected);
    file.rewind().await?;
    Ok(file)
}

pub(crate) async fn prepare(
    job: &Job,
    source: &Source,
    before: &Base,
    after: &[Vec<u8>; 2],
) -> Result<Outcome> {
    ensure!(job.bot_pr && job.remote.is_none() && job.session.is_none() && job.kind == "build");
    ensure!(acceptance::resolve(&job.repo).await? == source.base);
    no_filters(&job.repo).await?;
    let checkout = git::Checkout::prepare(job).await?;
    no_filters(&checkout.path).await?;
    ensure!(
        checkout.base == source.base
            && git::validate_repo(&checkout.path).await? == source.base
            && checkout.snapshot().await? == before.tree
    );
    let dir = &checkout.path;
    let handles = [
        checked_file(&dir.join(FILES[0]), &before.manifest).await?,
        checked_file(&dir.join(FILES[1]), &before.lock).await?,
    ];
    for ((mut file, bytes), old) in handles
        .into_iter()
        .zip(after)
        .zip([&before.manifest, &before.lock])
    {
        if bytes == old {
            continue;
        }
        file.set_len(0).await?;
        file.write_all(bytes).await?;
        file.flush().await?;
    }
    let tree = checkout.snapshot().await?;
    ensure!(tree == source.tree);
    // A round trip through a clean filter can hide a different smudged
    // file. Verify the raw bytes that a review or a dev check would see.
    let scratch = process::scratch()?;
    git::task_copy(dir, &tree, scratch.path()).await?;
    for (name, bytes) in FILES.into_iter().zip(after) {
        checked_file(&scratch.path().join(name), bytes).await?;
    }
    let diff = checkout.patch(&tree).await?;
    ensure!(!diff.is_empty() && acceptance::resolve(&job.repo).await? == source.base);
    Ok(Outcome {
        verification: format!("Base commit {}\nCandidate tree {tree}\n", source.base),
        base: checkout.base,
        tree,
        diff,
        ..Outcome::default()
    })
}
