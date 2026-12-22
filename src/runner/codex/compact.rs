//! A host-issued compaction of a saved Codex thread: resume the thread on a
//! read-only app-server, then `thread/compact/start`. The app-server answers
//! `{}` at once and runs the compaction as a turn of its own: `turn/started`,
//! the `contextCompaction` item with token-usage updates around it, then
//! `turn/completed` (codex-cli 0.167.1 in v1; methods and fields confirmed
//! in the 0.178.0 app-server schema).
use super::super::{
    context::{self, Compact, Compaction},
    process::{self, Interactive},
    session_id,
};
use super::{Policy, decline, posture, rpc, settings};
use crate::models::Telemetry;
use crate::vault::detect::{self, At, Direction};
use anyhow::{Context, Result};
use serde_json::json;

pub(in crate::runner) async fn compact(spec: &Compaction) -> Result<Compact> {
    let runtime = process::scratch()?;
    let scratch = process::scratch()?;
    let mut cmd = process::harness(
        &spec.executable,
        &spec.cwd,
        "CODEX_HOME",
        spec.profile.as_deref(),
        // A compaction runs no commands: no shell, so no SSH agent.
        false,
        None,
    )?;
    cmd.env("XDG_RUNTIME_DIR", runtime.path())
        .env("TMPDIR", scratch.path())
        .args(["app-server", "--listen", "stdio://"]);
    for setting in settings(false, false, Policy::ReadOnly) {
        cmd.args(["-c", setting]);
    }
    let mut server = Interactive::spawn(&mut cmd).context("Cannot start the Codex app-server")?;
    let initialize = json!({
        "clientInfo":{"name":"subfloor","title":"Subfloor","version":env!("CARGO_PKG_VERSION")},
        "capabilities":{"experimentalApi":true}
    });
    rpc(&mut server, 1, "initialize", initialize).await?;
    server.send(&json!({"method":"initialized"})).await?;
    let config = rpc(
        &mut server,
        2,
        "config/read",
        json!({"includeLayers":false,"cwd":spec.cwd}),
    )
    .await?;
    posture(&config["config"], false)?;
    let mut disabled = serde_json::Map::new();
    if let Some(entries) = config["config"]["mcp_servers"].as_object() {
        for name in entries.keys() {
            disabled.insert(name.clone(), json!({"enabled":false}));
        }
    }
    let mut params = json!({"threadId":spec.session,"excludeTurns":true,"cwd":spec.cwd,
        "approvalPolicy":"never","sandbox":"read-only","config":{"mcp_servers":disabled}});
    if let Some(model) = &spec.model {
        params["model"] = json!(model);
    }
    context::codex_config(&mut params);
    let thread = rpc(&mut server, 3, "thread/resume", params).await?;
    let session = session_id(&thread["thread"]["id"], Some(spec.session))?;
    let refused = match rpc(
        &mut server,
        4,
        "thread/compact/start",
        json!({"threadId":session}),
    )
    .await
    {
        Ok(_) => None,
        Err(error) => Some(detect::scrub_owned(
            At::new("compaction", Direction::Host),
            format!("{error:#}"),
        )),
    };
    let mut out = Compact {
        refused,
        ..Compact::default()
    };
    if out.refused.is_some() {
        return Ok(out);
    }
    let thread = session.to_string();
    let mut reading = crate::compaction::Reading {
        context: spec.before,
        ..Default::default()
    };
    let mut spent = Telemetry::default();
    let mut turn: Option<String> = None;
    loop {
        let frame = server.recv().await?;
        if decline(&mut server, &frame).await? {
            continue;
        }
        let params = &frame["params"];
        if params["threadId"] != thread {
            continue;
        }
        match frame["method"].as_str() {
            Some("turn/started") => {
                turn = params["turn"]["id"].as_str().map(str::to_owned);
            }
            Some("thread/tokenUsage/updated") => spent.codex_request(&params["tokenUsage"]),
            Some("turn/completed")
                if turn.is_none() || params["turn"]["id"].as_str() == turn.as_deref() =>
            {
                context::codex(&mut reading, &frame);
                let status = &params["turn"]["status"];
                if status != "completed" {
                    out.refused = Some("Codex stopped the compaction.".into());
                }
                break;
            }
            _ => {}
        }
        context::codex(&mut reading, &frame);
    }
    let _ = server.close().await;
    if let Some(done) = reading.compactions.pop() {
        out.before = done.before;
        out.after = done.after;
    } else if out.refused.is_none() {
        out.refused = Some("Codex did not report a compaction.".into());
    }
    out.window = reading.window;
    out.usage = spent;
    Ok(out)
}
