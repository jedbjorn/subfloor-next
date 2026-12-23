//! OpenCode 2.6.3, one ACP process per assignment. Native session IDs
//! are opaque. The database holds only random, private profile handles. A
//! session is stored under its handle from the start, so a turn the server
//! went down with, or a usage limit paused, goes on in it (src/resume.rs).
mod acp;
mod approve;
mod forms;
pub(crate) mod forward;
mod lead;
mod levels;
mod profile;
mod research;
mod sandbox;
mod sight;

use super::{Job, Progress, Reply, process};
use crate::models::Telemetry;
use anyhow::{Context, Result, ensure};
pub(crate) use levels::levels;
pub(crate) use profile::{
    Executable, Launch, MISSING, UNTRUSTED, check, endpoint, forwarder, locate, models, pin,
    settle, valid_model,
};
pub(crate) use sandbox::{fits, offline};
use serde_json::{Value, json};
pub(crate) use sight::sees;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};
use uuid::Uuid;

fn resume(directory: &Path, scope: &Value) -> Result<String> {
    let binding = directory.join("binding.json");
    ensure!(
        profile::private(directory)
            && profile::private(&directory.join("data"))
            && binding
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.nlink() == 1 && m.len() <= 65536),
        "This chat's OpenCode session is gone. Start a new chat or switch models."
    );
    let record: Value = serde_json::from_slice(&fs::read(binding)?)?;
    ensure!(
        record["scope"] == *scope,
        "This chat's OpenCode setup changed. Start a new chat or switch models."
    );
    Ok(record["session"]
        .as_str()
        .context("Missing OpenCode session ID")?
        .to_owned())
}

/// A new session's private data. Removed when its turn fails or is cancelled,
/// kept when the turn goes on later.
struct Fresh {
    path: std::path::PathBuf,
    keep: bool,
}

impl Drop for Fresh {
    fn drop(&mut self) {
        if !self.keep && !crate::resume::stopping() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) async fn invoke(job: &Job, cwd: &Path, progress: &Progress) -> Result<Reply> {
    if let Some(child) = &job.research {
        return research::invoke(job, child, cwd, progress).await;
    }
    let launch = job
        .opencode
        .as_ref()
        .context("Enable OpenCode on this server")?;
    let model = job
        .model
        .as_deref()
        .context("Choose an OpenCode provider/model")?;
    // A review reads the project's code in the host's copy of it.
    let review = job.kind == "review";
    let copy = cwd.join("candidate");
    let account = launch
        .checked(Some(model), cwd, if review { &copy } else { cwd })
        .await?;
    // Operator messages name the real provider, never the sandbox address.
    let host = acp::host(&account.upstream);
    let handle = job.session.unwrap_or_else(Uuid::new_v4);
    let durable = launch.home.join(handle.to_string());
    let scratch = process::scratch()?;
    let awake = crate::resume::Awake::now();
    let mut fresh = None;
    let ask = job.kind == "ask";
    let scope = json!({
        "model":model, "endpoint":account.upstream, "checkout":cwd,
        "conversation":job.worktree, "readOnly":ask
    });
    let (data, saved) = if job.isolated() {
        // Read-only roles start fresh and nothing of their session is kept.
        ensure!(job.session.is_none(), "Read-only roles need fresh sessions");
        let data = scratch.path().join("data");
        fs::DirBuilder::new().mode(0o700).create(&data)?;
        (data, None)
    } else if job.session.is_some() {
        (durable.join("data"), Some(resume(&durable, &scope)?))
    } else {
        let data = durable.join("data");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&durable)
            .context("Could not store the private OpenCode session")?;
        fresh = Some(Fresh {
            path: durable.clone(),
            keep: false,
        });
        fs::DirBuilder::new().mode(0o700).create(&data)?;
        (data, None)
    };
    // The lead tools for this run only; the lease dies with `daemon`.
    let mut daemon = lead::Daemon::new(job);
    daemon.open(&launch.login, job.timeout)?;
    // `_egress` (Full access only) keeps the run's web lease until it ends.
    let (mut command, _egress) =
        launch.command(cwd, scratch.path(), &data, job, &account, &daemon)?;
    let mut cli = process::Interactive::spawn(&mut command)
        .context("OpenCode did not start. Check Bubblewrap and OpenCode on the server.")?;
    let sid = acp::connect(
        &mut cli,
        saved.as_deref(),
        (model, job.effort.as_deref()),
        progress,
        crate::questions::enabled(job),
    )
    .await?;
    daemon.ready().await?;
    progress.note(if ask || job.isolated() {
        "OpenCode is looking into it"
    } else {
        "OpenCode is working"
    });
    if fresh.is_some() {
        fs::write(
            durable.join("binding.json"),
            serde_json::to_vec(&json!({"scope":scope,"session":sid}))?,
        )?;
    }
    let mut receipt = review.then(|| acp::Receipt::new(cwd));
    let reply = acp::prompt(
        &mut cli,
        (&sid, handle),
        (model, &host),
        job,
        progress,
        &mut daemon,
        receipt.as_mut(),
    )
    .await;
    if let (Some(fresh), Err(error)) = (&mut fresh, &reply) {
        fresh.keep = awake.slept() || error.is::<super::limits::Limited>();
    }
    let (answer, usage) = reply?;
    if let Some(inbox) = &job.inbox {
        inbox.close().await?;
    }
    cli.finish().await?;
    if let Some(fresh) = &mut fresh {
        fresh.keep = true;
    }
    Ok(Reply {
        answer,
        review_read: receipt.is_some_and(|r| r.read),
        compacted: false,
        session: handle,
        telemetry: Telemetry::opencode(model, &usage),
    })
}
