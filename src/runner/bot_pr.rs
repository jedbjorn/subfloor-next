//! Reconstruct one update in a private Git database. Only an
//! exact proof can be materialized in a detached conversation worktree.
use super::{Job, Outcome, acceptance, bundle, git, process};
use crate::github::bot_pr::{Entry, File, Source};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, os::unix::fs::MetadataExt, path::Path};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
};

const PROOF: &str = include_str!("bot_pr.sh");
/// The two files whose change can be told as one package and its versions.
pub(crate) const NPM: [&str; 2] = ["package.json", "package-lock.json"];
/// A listing of every file in the base, not its content.
const LISTING: usize = 64 * 1024 * 1024;

pub(crate) struct Base {
    tree: String,
    /// The two files of `NPM` as the base has them, empty where there is none.
    pub npm: [Vec<u8>; 2],
    pub entries: BTreeMap<String, Entry>,
}

fn oid(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

// Never pass imported bytes to a clean/smudge driver. check-attr only
// inspects attributes and does not run the configured drivers.
async fn no_filters(path: &Path, files: &[File]) -> Result<()> {
    for some in files.chunks(200) {
        let raw = process::output(
            git::git(path)
                .args(["check-attr", "--cached", "-z", "--all", "--"])
                .args(some.iter().map(|f| &f.path)),
            1024 * 1024,
        )
        .await?;
        for attribute in raw.split_terminator('\0').skip(1).step_by(3) {
            ensure!(attribute != "filter");
        }
    }
    Ok(())
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) async fn inspect(path: &Path, base: &str) -> Result<Base> {
    ensure!(oid(base) && acceptance::resolve(path).await? == base);
    let mut cmd = bundle::source_command(path).await?;
    cmd.args([PROOF, "source", base, "base"]).args(NPM);
    let (status, out, _) =
        process::execute(&mut cmd, &[], |pipe| process::capture(pipe, LISTING)).await?;
    ensure!(status.success() && !out.truncated);
    let mut rest = out.bytes.as_slice();
    let mut field = || -> Option<&[u8]> {
        let end = rest.iter().position(|&b| b == 0)?;
        let (one, more) = rest.split_at(end);
        rest = &more[1..];
        Some(one)
    };
    let tree = text(field().context("Missing tree")?);
    let mut npm = [vec![], vec![]];
    for file in &mut npm {
        *file = field().context("Missing file")?.into();
    }
    let mut entries = BTreeMap::new();
    while let Some(row) = field() {
        let row = text(row);
        let (details, name) = row.split_once('\t').context("Unknown listing")?;
        let mut details = details.split(' ');
        let mut next = || details.next().context("Unknown listing").map(str::to_owned);
        let entry = Entry {
            mode: next()?,
            kind: next()?,
            sha: next()?,
        };
        entries.insert(name.to_owned(), entry);
    }
    ensure!(oid(&tree) && acceptance::resolve(path).await? == base);
    Ok(Base { tree, npm, entries })
}

/// Write the changed files into the base in a scratch index. Only Git's own
/// ID of the result says that it is the PR's tree, whole and unchanged.
pub(crate) async fn prove(path: &Path, source: &Source, files: &[File]) -> Result<()> {
    ensure!([&source.base, &source.tree].into_iter().all(|s| oid(s)));
    let mut cmd = bundle::object_command(path).await?;
    cmd.args([PROOF, "source", &source.base, "prove", &source.tree]);
    let mut input = vec![];
    for file in files {
        let bytes = file.bytes.as_deref().unwrap_or_default();
        ensure!(file.bytes.is_none() || oid(&file.sha));
        cmd.args([
            &*file.mode,
            &*file.sha,
            &*bytes.len().to_string(),
            &*file.path,
        ]);
        input.extend_from_slice(bytes);
    }
    let (status, ..) =
        process::execute(&mut cmd, &input, |pipe| process::capture(pipe, 16384)).await?;
    ensure!(status.success());
    Ok(())
}

/// The folder a file goes in, made where it is missing. Never through a link.
async fn folder(root: &Path, file: &str) -> Result<()> {
    let mut dir = root.to_path_buf();
    let mut parts: Vec<_> = file.split('/').collect();
    parts.pop();
    for part in parts {
        dir.push(part);
        match fs::symlink_metadata(&dir).await {
            Ok(meta) => ensure!(meta.is_dir()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&dir).await?,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

async fn write(root: &Path, file: &File) -> Result<()> {
    folder(root, &file.path).await?;
    let path = root.join(&file.path);
    let Some(bytes) = &file.bytes else {
        return Ok(fs::remove_file(path).await?);
    };
    // A file that is there may be linked elsewhere. This one is new.
    match fs::symlink_metadata(&path).await {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path).await?,
        Ok(_) => fs::remove_file(&path).await?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mode = if file.mode == "100755" { 0o755 } else { 0o644 };
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .await?;
    out.write_all(bytes).await?;
    Ok(out.flush().await?)
}

async fn same(root: &Path, file: &File) -> Result<()> {
    let path = root.join(&file.path);
    let Some(expected) = &file.bytes else {
        ensure!(!fs::symlink_metadata(&path).await.is_ok_and(|m| !m.is_dir()));
        return Ok(());
    };
    let mut opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .await?;
    let meta = opened.metadata().await?;
    ensure!(meta.is_file() && (meta.mode() & 0o100 != 0) == (file.mode == "100755"));
    let mut bytes = vec![];
    (&mut opened)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes == *expected);
    Ok(())
}

pub(crate) async fn prepare(
    job: &Job,
    source: &Source,
    before: &Base,
    files: &[File],
) -> Result<Outcome> {
    ensure!(job.bot_pr && job.remote.is_none() && job.session.is_none() && job.kind == "build");
    ensure!(acceptance::resolve(&job.repo).await? == source.base);
    no_filters(&job.repo, files).await?;
    let checkout = git::Checkout::prepare(job).await?;
    no_filters(&checkout.path, files).await?;
    ensure!(
        checkout.base == source.base
            && git::validate_repo(&checkout.path).await? == source.base
            && checkout.snapshot().await? == before.tree
    );
    let dir = &checkout.path;
    for file in files {
        write(dir, file).await?;
    }
    let tree = checkout.snapshot().await?;
    ensure!(tree == source.tree);
    // A round trip through a clean filter can hide a different smudged
    // file. Verify the raw bytes that a review or a dev check would see.
    let scratch = process::scratch()?;
    git::task_copy(dir, &tree, scratch.path()).await?;
    for file in files {
        same(scratch.path(), file).await?;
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
