//! Read only the registered checkout's committed HEAD. Stage the exact tree
//! in a disposable object database for both local and paired checks.
use super::{bundle, dev::Remote, drive, git, process, scratch::Scratch};
use crate::App;
use anyhow::{Context, Result, ensure};
use std::{io::ErrorKind, path::Path, time::Duration};
use tokio::{fs, io::AsyncReadExt, sync::Semaphore, time::timeout};
use uuid::Uuid;

#[derive(Debug)]
pub(crate) struct Head {
    pub commit: String,
    pub tree: String,
    pub parents: Vec<String>,
    pub descendant: bool,
}

fn oid(id: &str, len: usize) -> bool {
    matches!(len, 40 | 64) && id.len() == len && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// Resolve ordinary loose and packed branch refs without asking the project
// to interpret its config. Reject linked checkouts and indirect/special files.
async fn read_ref(path: &Path, limit: u64) -> Result<String> {
    ensure!(fs::canonicalize(path).await? == path);
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .await?;
    ensure!(file.metadata().await?.is_file());
    let mut raw = String::new();
    file.take(limit + 1).read_to_string(&mut raw).await?;
    ensure!(raw.len() as u64 <= limit);
    Ok(raw)
}

pub(super) async fn resolve(path: &Path) -> Result<String> {
    let dir = path.join(".git");
    let raw = read_ref(&dir.join("HEAD"), 4096).await?;
    let head = raw.trim_end();
    let id = if let Some(reference) = head.strip_prefix("ref: ") {
        ensure!(
            reference.starts_with("refs/heads/")
                && reference
                    .split('/')
                    .all(|c| !c.is_empty() && !c.starts_with('.') && !c.ends_with(".lock"))
                && !reference.contains("..")
                && !reference.contains("@{")
                && !reference
                    .chars()
                    .any(|c| c.is_control() || " ~^:?*[\\".contains(c))
        );
        let file = dir.join(reference);
        match fs::symlink_metadata(&file).await {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let packed = read_ref(&dir.join("packed-refs"), 8 * 1024 * 1024).await?;
                packed
                    .lines()
                    .find_map(|line| {
                        let (id, name) = line.split_once(' ')?;
                        (name == reference).then(|| id.to_owned())
                    })
                    .context("Unknown branch")?
            }
            _ => read_ref(&file, 256).await?.trim_end().to_owned(),
        }
    } else {
        head.to_owned()
    };
    ensure!(oid(&id, id.len()));
    Ok(id)
}

// A quick final read after waiting for DB locks closes the gap between
// the isolated Git inspection and publishing an operator-facing receipt.
pub(crate) async fn still_head(path: &str, commit: &str) -> bool {
    matches!(
        timeout(Duration::from_secs(2), resolve(Path::new(path))).await,
        Ok(Ok(actual)) if actual == commit
    )
}

async fn inspect(path: &Path, base: &str) -> Result<Head> {
    ensure!(oid(base, base.len()));
    let commit = resolve(path).await?;
    ensure!(commit.len() == base.len());
    let mut cmd = bundle::object_command(path).await?;
    cmd.args([
        include_str!("acceptance.sh"),
        "integration",
        base,
        "inspect",
        &commit,
    ]);
    let raw = process::output(&mut cmd, 16384).await?;
    let mut fields = raw.split_ascii_whitespace();
    let descendant = fields.next() == Some("descendant");
    let tree = fields.next().context("Missing tree")?.to_owned();
    ensure!(oid(&tree, base.len()) && fields.next() == Some(&commit));
    let parents = fields.map(str::to_string).collect::<Vec<_>>();
    ensure!(parents.iter().all(|p| oid(p, base.len())));
    ensure!(resolve(path).await? == commit);
    Ok(Head {
        commit,
        tree,
        parents,
        descendant,
    })
}

pub(crate) async fn head(path: &str, base: &str) -> Option<Head> {
    static READS: Semaphore = Semaphore::const_new(3);
    timeout(Duration::from_secs(8), async {
        let _slot = READS.acquire().await.ok()?;
        inspect(Path::new(path), base).await.ok()
    })
    .await
    .ok()
    .flatten()
}

pub(crate) struct Snapshot {
    pub(super) checkout: git::Checkout,
    _scratch: Scratch,
    tree: String,
    pub(super) remote: Option<Remote>,
    packs: Vec<String>,
    bot_pr: bool,
    /// What its checks and drive leave: the caller's, who records it however
    /// they end.
    pub(crate) measured: crate::benchmarks::Bench,
    /// The project whose test files its checks get.
    pub(crate) tests: Option<crate::test_files::Project>,
}

impl Snapshot {
    pub async fn stage(
        path: &str,
        base: &str,
        tree: &str,
        packs: Vec<String>,
        remote: Option<Remote>,
        bot_pr: bool,
    ) -> Result<Self> {
        ensure!(
            !bot_pr || remote.is_none(),
            "Dependabot integration requires the local runner."
        );
        ensure!(oid(base, base.len()) && oid(tree, base.len()));
        // Submodules live beside the project's own objects. Each step puts
        // their files in its copy (`git::flat`).
        if git::has_submodules(Path::new(path), tree).await? {
            return Ok(Self {
                checkout: git::Checkout {
                    path: path.into(),
                    base: base.to_owned(),
                },
                _scratch: process::scratch()?,
                tree: tree.into(),
                remote,
                packs,
                bot_pr,
                measured: Default::default(),
                tests: None,
            });
        }
        let mut cmd = bundle::object_command(Path::new(path)).await?;
        cmd.args([
            include_str!("acceptance.sh"),
            "integration",
            base,
            "snapshot",
            tree,
        ]);
        let (status, out, _) =
            process::execute(&mut cmd, &[], |p| process::capture(p, 64 * 1024 * 1024)).await?;
        ensure!(status.success() && !out.truncated);
        let scratch = process::scratch()?;
        let root = scratch.path();
        let git = || process::command(Path::new("/usr/bin/git"), root);
        let format = if base.len() == 40 {
            "--object-format=sha1"
        } else {
            "--object-format=sha256"
        };
        process::output(
            git().env("GIT_CONFIG_NOSYSTEM", "1").args([
                "init",
                "-q",
                "--template=",
                format,
                "--initial-branch=main",
                ".",
            ]),
            1024,
        )
        .await?;
        let mut index = git();
        index.env("GIT_CONFIG_NOSYSTEM", "1").args([
            "index-pack",
            "--strict",
            "--threads=1",
            "--stdin",
        ]);
        process::push_limits(&mut index);
        let (status, _, _) =
            process::execute(&mut index, &out.bytes, |p| process::capture(p, 1024)).await?;
        ensure!(status.success());
        let checkout = git::Checkout {
            path: root.to_owned(),
            base: base.to_owned(),
        };
        Ok(Self {
            checkout,
            _scratch: scratch,
            tree: tree.into(),
            remote,
            packs,
            bot_pr,
            measured: Default::default(),
            tests: None,
        })
    }

    pub async fn verify_named(
        &self,
        app: &App,
        id: Uuid,
        script: &str,
        limit: usize,
    ) -> Result<(bool, String)> {
        self.command(app, id, script, super::dev::Verification::Named, limit)
            .await
    }

    pub async fn verify(&self, app: &App, id: Uuid, script: &str) -> Result<(bool, String)> {
        self.command(
            app,
            id,
            script,
            super::dev::Verification::Reviewed,
            crate::full::WHOLE,
        )
        .await
    }

    async fn command(
        &self,
        app: &App,
        id: Uuid,
        script: &str,
        mode: super::dev::Verification<'_>,
        limit: usize,
    ) -> Result<(bool, String)> {
        let mut keep = super::Keep::loose(self.remote.is_some() || !self.bot_pr);
        keep.bench = Some(&self.measured);
        keep.tests = self.tests.as_ref();
        keep.kept = self.tests.as_ref().filter(|_| !self.bot_pr).map(|t| t.id);
        let result = if let Some(remote) = &self.remote {
            remote
                .verify(&self.checkout, &self.tree, script, &self.packs, mode, &keep)
                .await
        } else {
            let script = super::local_script(script, self.bot_pr);
            super::verify_copy(
                &self.checkout,
                &self.tree,
                &script,
                &self.packs,
                keep,
                async || crate::acceptance::authorized(&app.db, id).await.map(|_| ()),
            )
            .await
        };
        let result = result?;
        Ok(result.report(None, limit).await)
    }

    pub async fn drive(
        &self,
        app: &App,
        run: Uuid,
        id: Uuid,
        script: &str,
    ) -> Result<drive::Receipt> {
        let script = super::local_script(script, self.bot_pr);
        let observed = drive::observe(
            &self.checkout,
            &self.tree,
            &script,
            &self.packs,
            1,
            self.remote.as_ref(),
            Some(drive::Guard::Acceptance(&app.db, id)),
            Some(&self.measured),
            self.tests.as_ref(),
        )
        .await?;
        crate::acceptance::authorized(&app.db, id).await?;
        drive::record(app, run, &self.tree, observed, 1, Some(id)).await
    }
}
