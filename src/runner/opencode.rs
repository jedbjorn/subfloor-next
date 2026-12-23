//! OpenCode 2.6.3, one ACP process per assignment. Native session IDs
//! are opaque. The database holds only random, private profile handles.
mod acp;
mod approve;
mod forms;
pub(crate) mod forward;
mod lead;
mod profile;
mod research;
mod sandbox;

use super::{Job, Progress, Reply, process};
use crate::models::Telemetry;
use anyhow::{Context, Result, ensure};
pub(crate) use profile::{
    Executable, Launch, MISSING, UNTRUSTED, check, endpoint, forwarder, locate, models, pin,
    settle, valid_model,
};
pub(crate) use sandbox::offline;
use serde_json::{Value, json};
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
        "The saved OpenCode session is missing. Restore it or switch leads."
    );
    let record: Value = serde_json::from_slice(&fs::read(binding)?)?;
    ensure!(
        record["scope"] == *scope,
        "The saved OpenCode session scope changed. Restore it or switch leads."
    );
    Ok(record["session"]
        .as_str()
        .context("Missing OpenCode session ID")?
        .to_owned())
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
    let account = launch.checked(Some(model), cwd).await?;
    // Operator messages name the real provider, never the sandbox address.
    let host = acp::host(&account.upstream);
    let handle = job.session.unwrap_or_else(Uuid::new_v4);
    let durable = launch.home.join(handle.to_string());
    let scratch = process::scratch()?;
    let fresh = scratch.path().join("session");
    let ask = job.kind == "ask";
    let scope = json!({
        "model":model, "endpoint":account.upstream, "checkout":cwd,
        "conversation":job.worktree, "readOnly":ask
    });
    let (data, saved) = if job.session.is_some() {
        (durable.join("data"), Some(resume(&durable, &scope)?))
    } else {
        ensure!(
            launch.home.metadata()?.dev() == scratch.path().metadata()?.dev(),
            "Store the private OpenCode profile on the Subfloor state filesystem"
        );
        let data = fresh.join("data");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&data)?;
        (data, None)
    };
    // The lead tools for this run only; the lease dies with `daemon`.
    let mut daemon = lead::Daemon::new(job);
    daemon.open(&launch.login, super::ceiling(job.timeout))?;
    // `_egress` (Full access only) keeps the run's web lease until it ends.
    let (mut command, _egress) =
        launch.command(cwd, scratch.path(), &data, job, &account, &daemon)?;
    let mut cli = process::Interactive::spawn(&mut command)
        .context("Cannot start OpenCode: check Bubblewrap and the OpenCode executable.")?;
    let sid = acp::connect(
        &mut cli,
        saved.as_deref(),
        model,
        progress,
        crate::questions::enabled(job),
    )
    .await?;
    // OpenCode reads the declared server's tools while it opens the session.
    daemon.ready()?;
    progress.note(if ask {
        "OpenCode is investigating with read-only file tools"
    } else {
        "OpenCode is working in the conversation checkout"
    });
    let (answer, usage) =
        acp::prompt(&mut cli, &sid, model, &host, job, progress, &mut daemon).await?;
    if let Some(inbox) = &job.inbox {
        inbox.close().await?;
    }
    cli.finish().await?;
    if job.session.is_none() {
        // Publish the handle only after the CLI has closed its database.
        fs::write(
            fresh.join("binding.json"),
            serde_json::to_vec(&json!({"scope":scope,"session":sid}))?,
        )?;
        ensure!(
            !durable.try_exists()?,
            "OpenCode session handle already exists"
        );
        fs::rename(fresh, durable).context("Could not save the private OpenCode session")?;
    }
    Ok(Reply {
        answer,
        review_read: false,
        compacted: false,
        session: handle,
        telemetry: Telemetry::opencode(model, &usage),
    })
}
