//! A host-issued compaction of a saved OpenCode session: the session resumed
//! without tools, files or network, and `/compact` as its whole prompt. No
//! text from the operator or a model reaches this prompt.
use super::{acp, binding, export, now, sandbox::Room};
use crate::{
    models::Telemetry,
    runner::{
        context::{Compact, Compaction},
        process,
    },
};
use anyhow::{Context, Result};
use serde_json::{Value, json};

const PROMPT: &str = "/compact";

pub(in crate::runner) async fn compact(spec: &Compaction) -> Result<Compact> {
    let launch = (spec.opencode.as_ref()).context("Enable OpenCode on this server")?;
    let model = (spec.model.as_deref()).context("Choose an OpenCode provider/model")?;
    let account = launch.checked(Some(model), &spec.cwd).await?;
    let chat = launch.home.join(spec.session.to_string());
    let saved = binding(&chat)?;
    let sid = saved["session"]
        .as_str()
        .context("Missing OpenCode session ID")?;
    let scratch = process::scratch()?;
    let data = chat.join("data");
    let room = Room {
        cwd: &spec.cwd,
        scratch: scratch.path(),
        chat: Some(&chat),
        data: &data,
    };
    let started = now()?;
    let mut command = launch.bare(&room, model, &account)?;
    command.args(["acp", "--log-level", "error"]);
    let mut cli = process::Interactive::spawn(&mut command)
        .context("OpenCode did not start. Check Bubblewrap and OpenCode on the server.")?;
    let next = acp::reopen(&mut cli, &spec.cwd, sid, model).await?;
    acp::send(
        &mut cli,
        next,
        "session/prompt",
        json!({"sessionId":sid,"prompt":[{"type":"text","text":PROMPT}]}),
    )
    .await?;
    let host = acp::host(&account.upstream);
    let mut done = false;
    loop {
        let frame = cli.recv().await?;
        let known = acp::provider_error(&frame, next, model, &host);
        let failed = known
            .as_deref()
            .unwrap_or("OpenCode could not compact this chat.");
        if acp::result(&frame, next, failed)?.is_some() {
            break;
        }
        done |= acp::compaction(&frame) == Some("completed");
    }
    cli.finish().await?;
    let mut spent = Value::Null;
    if let Some(export) = export(launch.bare(&room, model, &account)?, sid).await {
        acp::exported(&mut spent, &export, started);
    }
    Ok(Compact {
        before: spec.before,
        refused: (!done).then(|| "OpenCode did not compact this chat.".into()),
        usage: Telemetry::compaction(&json!({
            "input":spent["inputTokens"],"cached":spent["cachedReadTokens"],
            "output":spent["outputTokens"],
        })),
        ..Default::default()
    })
}
