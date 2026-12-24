//! OpenCode 2.6.3, one ACP process per assignment. Native session IDs
//! are opaque. The database holds only random, private profile handles. A
//! session is stored under its handle from the start, so a turn the server
//! went down with, or a usage limit paused, goes on in it (src/resume.rs).
pub(super) mod acp;
mod approve;
mod compact;
pub(crate) mod forward;
mod lead;
mod levels;
mod outside;
mod profile;
mod research;
mod sandbox;
mod sight;

use super::{Job, Progress, Reply, process};
use crate::models::Telemetry;
use anyhow::{Context, Result, bail, ensure};
pub(super) use compact::compact;
pub(crate) use levels::levels;
pub(crate) use profile::{
    Executable, Launch, MISSING, UNTRUSTED, check, endpoint, forwarder, locate, models, pin,
    settle, valid_model,
};
pub(crate) use sandbox::offline;
use serde_json::{Value, json};
pub(crate) use sight::sees;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};
use uuid::Uuid;

/// What was saved with a chat's session: its scope and OpenCode's own ID.
fn binding(directory: &Path) -> Result<Value> {
    let binding = directory.join("binding.json");
    ensure!(
        profile::private(directory)
            && profile::private(&directory.join("data"))
            && binding
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.nlink() == 1 && m.len() <= 65536),
        "This chat's OpenCode session is gone. Start a new chat or switch models."
    );
    Ok(serde_json::from_slice(&fs::read(binding)?)?)
}

fn resume(directory: &Path, scope: &Value) -> Result<String> {
    let record = binding(directory)?;
    ensure!(
        record["scope"] == *scope,
        "This chat's OpenCode setup changed. Start a new chat or switch models."
    );
    Ok(record["session"]
        .as_str()
        .context("Missing OpenCode session ID")?
        .to_owned())
}

/// Copy a session's private folder. Links in it are left out.
fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Unix milliseconds, as OpenCode stamps its messages.
fn now() -> Result<i64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(since.as_millis().try_into()?)
}

/// What OpenCode saved of one session, its token counts included.
async fn export(mut command: tokio::process::Command, session: &str) -> Option<Value> {
    command.args(["session", "export", session, "--standalone"]);
    let limit = std::time::Duration::from_secs(20);
    let text = tokio::time::timeout(limit, process::output(&mut command, 64 << 20)).await;
    serde_json::from_str(&text.ok()?.ok()?).ok()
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
    if job.shell() {
        super::confine::check().await?;
    }
    let account = launch.checked(Some(model), cwd).await?;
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
        "conversation":job.worktree, "readOnly":ask, "host":job.shell()
    });
    let kept = !job.isolated() && !job.closing;
    let (data, saved) = if job.closing {
        // A copy for this turn alone: the chat's session stays as it is.
        let session = resume(&durable, &scope)?;
        let data = scratch.path().join("data");
        copy(&durable.join("data"), &data)?;
        (data, Some(session))
    } else if !kept {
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
    let room = sandbox::Room {
        cwd,
        scratch: scratch.path(),
        chat: kept.then_some(durable.as_path()),
        data: &data,
    };
    let mut command = launch.command(&room, job, &account, &daemon)?;
    let mailbox = job
        .background
        .as_ref()
        .map(|agent| agent.install(&mut command, &room.temp(), &room.runtime()))
        .transpose()?;
    let serve = async {
        match (&job.background, mailbox) {
            (Some(agent), Some(dir)) => agent.serve(dir).await,
            _ => std::future::pending().await,
        }
    };
    command.args(["acp", "--log-level", "error"]);
    let mut cli = process::Interactive::spawn(&mut command)
        .context("OpenCode did not start. Check Bubblewrap and OpenCode on the server.")?;
    let sid = acp::connect(
        &mut cli,
        (cwd, saved.as_deref()),
        (model, job.effort.as_deref()),
        progress,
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
    let mut receipt = (job.kind == "review").then(|| acp::Receipt::new(cwd));
    let mut children = acp::Children::default();
    let mut folders = outside::Folders::new(cwd, room.chat);
    let started = now()?;
    let reply = tokio::select! {
        reply = acp::prompt(
            &mut cli,
            (&sid, handle),
            (model, &host),
            job,
            progress,
            &mut daemon,
            (receipt.as_mut(), &mut children, &mut folders),
        ) => reply,
        () = serve => bail!("Job service stopped"),
    };
    if let (Some(fresh), Err(error)) = (&mut fresh, &reply) {
        fresh.keep = awake.slept() || error.is::<super::limits::Limited>();
    }
    let (answer, mut usage, compacted) = reply?;
    if let Some(inbox) = &job.inbox {
        inbox.close().await?;
    }
    cli.finish().await?;
    if children.any() {
        // The prompt's own count leaves its sub-agents out.
        let mut all = Value::Null;
        for id in children.ids().chain([sid.as_str()]) {
            let command = launch.command(&room, job, &account, &daemon)?;
            let Some(export) = export(command, id).await else {
                progress.note("OpenCode did not report all tokens its sub-agents used");
                if id == sid {
                    acp::spend(&mut all, &usage);
                }
                continue;
            };
            acp::exported(&mut all, &export, started);
        }
        usage = all;
    }
    if let Some(fresh) = &mut fresh {
        fresh.keep = true;
    }
    Ok(Reply {
        answer,
        review_read: receipt.is_some_and(|r| r.read),
        compacted,
        session: handle,
        telemetry: Telemetry::opencode(model, &usage),
    })
}
