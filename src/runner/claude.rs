//! One Claude Code invocation per assignment. Restricted mode confines
//! file tools to the working directory and ignores settings files. Ask and
//! editing work get the shell (commands.rs): Approve for me runs in auto
//! mode, where Claude Code's own reviewer stops risky commands and the host
//! asks the person; Full access runs with no approvals. An Ask or a review
//! has no edit tools and the project is read-only to its processes
//! (confine.rs). Every turn with a shell has Claude Code's own web tools and
//! sub-agents: those run in the same process, so they have the same mask,
//! the same tools and no more. The review of a Dependabot PR keeps read-only
//! file tools and snapshots have none.

use super::{Job, Progress, Reply, approval, process, reading::Reading, session_id};
use crate::{commands::Mode, models::Telemetry, questions, steering};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

use uuid::Uuid;

pub(crate) const REQUIRED: &[&str] = &[
    "--restricted",
    "--safe-mode",
    "--resume",
    "--verbose",
    "--input-format",
    "--replay-user-messages",
    "stream-json",
    "--disable-slash-commands",
    "--strict-mcp-config",
    "--tools",
    "--permission-prompts",
    "--permission-mode",
    "--settings",
];

mod compact;
mod lead;
mod research;
mod sdk;
pub(super) use compact::compact;

/// `init` did not show the requested posture, or a tool ran before it.
pub(super) const POSTURE: &str =
    "Claude did not confirm the requested directory and tool permissions.";

pub(super) async fn invoke(job: &Job, cwd: &Path, progress: &Progress) -> Result<Reply> {
    super::confine::check().await?;
    if let Some(child) = &job.research {
        return research::invoke(job, child, cwd, progress).await;
    }
    let runtime = process::scratch()?;
    let scratch = process::scratch()?;
    let view = process::ask_view(
        job,
        cwd,
        "CLAUDE_CONFIG_DIR",
        &[runtime.path(), scratch.path()],
    )?;
    let cli = || {
        let mut cmd = process::harness(
            &job.claude,
            cwd,
            "CLAUDE_CONFIG_DIR",
            job.profile.as_deref(),
            view.as_ref(),
        )?;
        cmd.env("XDG_RUNTIME_DIR", runtime.path())
            .env("TMPDIR", scratch.path())
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        if job.shell() {
            // Its sub-agents answer within the turn, so the turn has one
            // end. A long command runs with `sc job`.
            cmd.env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1");
        }
        if view.is_some() {
            process::caches(&mut cmd, scratch.path());
        }
        Ok::<_, anyhow::Error>(cmd)
    };
    let help = process::output(cli()?.arg("--help"), 65536)
        .await
        .context("Cannot start Claude Code. Check the installation and SF_CLAUDE")?;
    for option in REQUIRED {
        ensure!(
            help.contains(option),
            "Update Claude Code to a version with {option} support"
        );
    }
    ensure!(
        !(job.shell() && job.commands == Mode::Approve) || help.contains("\"auto\""),
        "Update Claude Code to a version with auto mode for Approve for me"
    );

    // dontAsk refuses even AskUserQuestion before the host can respond.
    // Only interactive leads get the SDK callback. Their file tools stay
    // identical, and the callback refuses every other prompt.
    let interactive = questions::enabled(job) && help.contains("--permission-prompt-tool");
    let mut tools = match () {
        () if job.snapshot() => vec![],
        () if job.investigates() || job.kind == "review" => vec!["Read", "Glob", "Grep"],
        () => vec!["Read", "Glob", "Grep", "Edit", "Write"],
    };
    if job.shell() {
        tools.extend(["Bash", "WebSearch", "WebFetch", AGENT]);
    }
    progress.note(match () {
        () if job.snapshot() => "Claude Code is reading the snapshot without tools",
        () if job.investigates() || job.kind == "review" => "Claude Code is investigating",
        () if !job.shell() => "Claude Code is working with file tools",
        () if job.commands == Mode::Approve => {
            "Claude Code is working with a shell; its reviewer stops risky commands"
        }
        () => "Claude Code is working with a shell and no command approvals",
    });
    // Rules allow what runs without asking in every mode. Restricted mode
    // refuses bypassPermissions, so Full access allows the shell and edits
    // the same way.
    let allow: Vec<&str> = (tools.iter().copied())
        // A closing turn has the chat's tools in sight and may use none.
        .filter(|_| job.closing.is_none())
        .filter(|tool| match *tool {
            "Bash" | "Edit" | "Write" => job.shell() && job.commands == Mode::Full,
            "WebSearch" | "WebFetch" | AGENT => true,
            _ => false,
        })
        .collect();
    // dontAsk would refuse a question to the person. The callback refuses
    // every other prompt of a manual turn.
    let mode = match () {
        () if job.closing.is_some() => "dontAsk",
        () if job.shell() && job.commands == Mode::Approve => "auto",
        () if job.shell() && interactive => "manual",
        () if job.shell() || job.isolated() => "dontAsk",
        () => "acceptEdits",
    };
    if interactive {
        tools.push("AskUserQuestion");
    }
    // The daemon's own tools, exactly as this job is entitled to them.
    let mut daemon = lead::Daemon::new(job);
    let mut cmd = cli()?;
    cmd.args(["--print", "--verbose", "--output-format", "stream-json"])
        .args(["--input-format", "stream-json", "--replay-user-messages"])
        .args(["--restricted", "--safe-mode"])
        .args([
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--no-chrome",
        ])
        .args(["--settings", &daemon.settings(&allow)])
        .args(["--tools", &tools.join(","), "--permission-mode", mode]);
    if daemon.offered() {
        ensure!(
            help.contains("--mcp-config"),
            "Update Claude Code to a version with --mcp-config support"
        );
        cmd.args(["--mcp-config", &sdk::config(lead::SERVER)]);
    }
    if interactive {
        cmd.args([
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
        ]);
    } else {
        cmd.args(["--permission-prompts", "none"]);
    }
    if matches!(job.kind.as_str(), "ops" | "small") || job.closing.is_some() {
        ensure!(
            help.contains("--no-session-persistence"),
            "Update Claude Code for ephemeral sessions"
        );
        let turns = if job.closing.is_some() {
            CLOSING_TURNS
        } else if daemon.offered() {
            lead::TOOL_TURNS
        } else {
            "1"
        };
        cmd.args(["--no-session-persistence", "--max-turns", turns]);
    }
    if let Some(model) = &job.model {
        cmd.arg(format!("--model={model}"));
    }
    if let Some(effort) = &job.effort {
        cmd.arg(format!("--effort={effort}"));
    }
    cmd.args(super::context::claude_args(job, &help));
    if let Some(rules) = job.system() {
        // A file: other people of this computer can read a command line.
        ensure!(
            help.contains("--append-system-prompt"),
            "Update Claude Code to a version with --append-system-prompt-file support"
        );
        let file = scratch.path().join("project-rules.md");
        std::fs::write(&file, rules)?;
        cmd.arg("--append-system-prompt-file").arg(file);
    }
    if let Some(id) = job.session {
        cmd.arg("--resume").arg(id.to_string());
    }
    let mailbox = (job.background.as_ref())
        .map(|agent| agent.install(&mut cmd, scratch.path(), runtime.path()))
        .transpose()?;
    let mut session = process::Interactive::spawn(&mut cmd)?;
    if daemon.offered() {
        // The CLI connects the server before it answers initialize.
        let mut early = lead::Early {
            daemon: &mut daemon,
            progress,
        };
        let server = Some(lead::SERVER);
        sdk::initialize(&mut session, server, &mut early, || {
            anyhow::anyhow!(lead::UNCONNECTED)
        })
        .await?;
    }
    let work = stream(&mut session, job, cwd, progress, &tools, mode, &mut daemon);
    let Ended {
        event,
        compacted,
        review_read,
        fault,
        before,
        model,
    } = if let (Some(agent), Some(dir)) = (&job.background, mailbox) {
        tokio::select! {
            ended = work => ended?,
            _ = agent.serve(dir) => bail!("Job service stopped"),
        }
    } else {
        work.await?
    };
    if let Some(inbox) = &job.inbox {
        inbox.close().await?;
    }
    // Error text, usage metadata and permission failures may include prompt
    // or tool data. Expose only fixed messages and allowlisted metric fields.
    let unchecked = job.kind == "review" && unchecked(&event);
    if event["type"] != "result"
        || event["subtype"] != "success"
        || (event["is_error"] != false && !unchecked)
    {
        // The CLI reports API and sign-in failures, then exits non-zero. The
        // reported cause is more useful than the exit status.
        let _ = session.close().await;
        let reason = failure(&fault, &event, job.model.as_deref());
        // A usage limit is not a failure: the caller pauses or switches.
        if reason == LIMITED {
            return Err(progress.limited("claude"));
        }
        bail!(reason);
    }
    if unchecked {
        // That exits non-zero too.
        let _ = session.close().await;
    } else {
        session.finish().await?;
    }
    let answer = event["result"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("Claude Code completed without a final answer")?;
    let mut telemetry = Telemetry::default();
    telemetry.observe_claude(&event, before.as_ref(), model.as_deref());
    Ok(Reply {
        review_read,
        answer: answer.to_owned(),
        telemetry,
        session: session_id(&event["session_id"], job.session)?,
        compacted,
    })
}

pub(super) const SIGNED_OUT: &str =
    "Claude Code is signed out. Sign in under Settings → Connections.";
/// The start of the typed usage-limit ending's message.
pub(super) const LIMITED: &str = "Claude Code hit a usage limit";
pub(super) const BILLING: &str = "The Claude account has a billing problem or no credits left.";
pub(super) const OVERLOADED: &str = "Anthropic's API is overloaded. Retry in a few minutes.";
pub(super) const DENIED: &str =
    "The Claude account isn't allowed to make this request. Check the model.";
pub(super) const UNAVAILABLE: &str =
    "Anthropic's API reported a server error. Retry in a few minutes.";
pub(super) const INCOMPLETE: &str =
    "Claude Code did not finish. Check the model, effort and sign-in.";

// Keep only the machine-readable codes of an API error frame. Never its text.
fn fault_fields(event: &Value) -> Value {
    json!({
        "error": event["error"],
        "api_error": event["api_error"],
        "api_error_status": event["api_error_status"],
        "api_error_type": event["api_error_type"],
    })
}

// Choose a fixed message from allowlisted codes only. Provider text can echo
// prompt or tool data. The model ID comes from this host's own request.
fn failure(fault: &Value, result: &Value, model: Option<&str>) -> String {
    let field = |name: &str| {
        Some(&fault[name])
            .filter(|v| !v.is_null())
            .unwrap_or(&result[name])
    };
    let code = fault["error"].as_str().unwrap_or_default();
    let status = field("api_error_status").as_u64().unwrap_or_default();
    let kind = field("api_error_type").as_str().unwrap_or_default();
    let cause = field("api_error").as_str().unwrap_or_default();
    if code == "authentication_failed" || cause == "no_credential" || status == 401 {
        SIGNED_OUT.into()
    } else if code == "model_not_found" || (status == 404 && kind == "not_found_error") {
        let name = model
            .filter(|m| {
                m.len() <= 128
                    && m.bytes().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(c, b'.' | b'-' | b'_' | b':' | b'/' | b'[' | b']' | b'@')
                    })
            })
            .map_or("the default model".into(), |m| format!("the model {m}"));
        format!("Claude Code cannot use {name}. Pick another model.")
    } else if code == "billing_error" || status == 402 {
        BILLING.into()
    } else if status == 529 || kind == "overloaded_error" {
        OVERLOADED.into()
    } else if code == "rate_limit" || status == 429 || kind == "rate_limit_error" {
        LIMITED.into()
    } else if status == 403 || kind == "permission_error" {
        DENIED.into()
    } else if code == "server_error" || (500..600).contains(&status) || kind == "api_error" {
        UNAVAILABLE.into()
    } else {
        INCOMPLETE.into()
    }
}

async fn user(session: &mut process::Interactive, id: Uuid, body: impl Into<Value>) -> Result<()> {
    session
        .send(
            &json!({"type":"user","uuid":id,"session_id":"","parent_tool_use_id":null,
        "message":{"role":"user","content":body.into()}}),
        )
        .await
}

/// A message, with its pictures when it has any.
fn message(text: &str, pictures: &[String]) -> Value {
    if pictures.is_empty() {
        return json!(text);
    }
    let mut parts = vec![json!({"type":"text","text":text})];
    parts.extend(pictures.iter().map(|data| {
        json!({"type":"image","source":{"type":"base64","media_type":crate::relay::kind(data),"data":data}})
    }));
    json!(parts)
}

/// A closing turn answers at once; one that tries a tool gets to try again.
const CLOSING_TURNS: &str = "4";

/// Claude Code's sub-agent tool, and the name `init` lists it under.
const AGENT: &str = "Agent";
const AGENT_LISTED: &str = "Task";

/// How a turn ended.
struct Ended {
    event: Value,
    compacted: bool,
    review_read: bool,
    fault: Value,
    /// What a resumed session had used before this turn, by model.
    before: Option<Value>,
    /// The lead's model, as Claude Code reports it.
    model: Option<String>,
}

async fn stream(
    server: &mut process::Interactive,
    job: &Job,
    cwd: &Path,
    progress: &Progress,
    tools: &[&str],
    mode: &str,
    daemon: &mut lead::Daemon,
) -> Result<Ended> {
    let mut seen = job.session;
    let mut fault = Value::Null;
    let mut compacted = false;
    let mut review_read = false;
    let reading = (job.kind == "review" && job.shell()).then(|| Reading::new(cwd));
    let mut open = false;
    let mut interrupt: Option<steering::Input> = None;
    let mut awaiting = None;
    let inbox = job.inbox.as_ref();
    let initial = Uuid::new_v4();
    let mut current = initial.to_string();
    let interactive = tools.contains(&"AskUserQuestion");
    let mut requests = Requests::default();
    let mut question: Option<Waiting<'_>> = None;
    // Approve for me: commands Claude Code's reviewer stopped, put to the
    // person one at a time. A held permission prompt waits for the answer;
    // a reviewer's denial is answered after the result, in this session.
    let mut stopped = Stopped::default();
    let mut taps = super::taps::Taps::default();
    let mut held: Option<Held<'_>> = None;
    // A result counts a session's whole use, so ask what came before.
    let usage = Uuid::new_v4().to_string();
    let (mut before, mut model) = (job.session.is_none().then(|| json!({})), None);
    if job.session.is_some() && job.shell() {
        server
            .send(&json!({"type":"control_request","request_id":usage,
                "request":{"subtype":"get_usage","skip_behaviors":true}}))
            .await?;
    }
    user(server, initial, message(&job.opening(), &job.pictures)).await?;
    loop {
        let event = tokio::select! {
            frame=server.recv()=>frame?,
            reply=async { (&mut question.as_mut().unwrap().reply).await }, if question.is_some()=>{
                question.take().unwrap().send(job, server, reply?).await?;
                continue;
            }
            reply=async { (&mut held.as_mut().unwrap().reply).await }, if held.is_some()=>{
                held.take().unwrap().send(job, server, reply?).await?;
                continue;
            }
            reply=async { (&mut stopped.pending.as_mut().unwrap().1).await }, if stopped.pending.is_some()=>{
                let (what, _) = stopped.pending.take().unwrap();
                stopped.decided = Some((what, reply?));
                continue;
            }
            answer=daemon.finished(), if daemon.busy()=>{
                server.send(&answer).await?;
                continue;
            }
            _=steering::notified(inbox),if open && interrupt.is_none() && awaiting.is_none() && question.is_none()=>{
                if let Some(update)=inbox.unwrap().take().await? {
                    requests.offer = None;
                    // Streaming another prompt alone queues it behind a full
                    // response. Interrupt first, then redirect this session.
                    server.send(&json!({"type":"control_request","request_id":update.native_id,
                        "request":{"subtype":"interrupt"}})).await?;
                    interrupt=Some(update);
                }
                continue;
            }
        };
        // The SDK control envelope has no session or user-message tag.
        // Answer only a matching tool use observed in this active message.
        // Always respond to other permission requests, including child calls.
        if event["type"] == "control_request" {
            let id = &event["request_id"];
            ensure!(
                question.as_ref().is_none_or(|q| q.id != *id)
                    && held.as_ref().is_none_or(|h| h.id != *id)
                    && !daemon.opened(id),
                "Claude reused a pending request ID"
            );
            if daemon.control(server, &event, open, progress).await? {
                continue;
            }
            if requests.matches(&event)?
                && question.is_none()
                && interrupt.is_none()
                && awaiting.is_none()
                && let Some(session) = seen
                && let Some(waiting) = Waiting::open(job, session, &event).await?
            {
                question = Some(waiting);
            } else if question.is_none()
                && held.is_none()
                && interrupt.is_none()
                && awaiting.is_none()
                && let Some(session) = seen
                && let Some(waiting) = Held::open(job, session, &event, &mut stopped.asked).await?
            {
                held = Some(waiting);
            } else {
                let response = if event["request"]["subtype"] == "can_use_tool" {
                    deny(id, REFUSED)
                } else {
                    json!({"type":"control_response","response":{"request_id":id,
                        "subtype":"error","error":"Unsupported control request."}})
                };
                server.send(&response).await?;
            }
            continue;
        }
        if event["type"] == "control_cancel_request" {
            daemon.cancel(&event["request_id"]);
            if question
                .as_ref()
                .is_some_and(|q| q.id == event["request_id"])
            {
                drop(question.take());
                questions::withdraw(job).await?;
            }
            if held.as_ref().is_some_and(|h| h.id == event["request_id"]) {
                drop(held.take());
                questions::withdraw(job).await?;
            }
            continue;
        }
        taps.claude(&event, progress);
        // A resumed CLI can emit prior results. Only the current top-level
        // message can confirm an update, interrupt the lead or finish a run.
        if !event["parent_tool_use_id"].is_null() {
            continue;
        }
        let tagged = event["user_message_uuids"].as_array();
        if tagged.is_some_and(|ids| !ids.iter().any(|id| id == &current)) {
            continue;
        }
        if let Some(id) = event
            .get("session_id")
            .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            seen = Some(session_id(id, seen)?);
        }
        if (question.is_some() || requests.offer.is_some())
            && event["type"] == "user"
            && event["isReplay"] != true
            && let Some(parts) = event["message"]["content"].as_array()
        {
            for part in parts.iter().filter(|p| p["type"] == "tool_result") {
                if requests
                    .offer
                    .as_ref()
                    .is_some_and(|t| t["id"] == part["tool_use_id"])
                {
                    requests.offer = None;
                }
                if question
                    .as_ref()
                    .is_some_and(|q| q.tool == part["tool_use_id"])
                {
                    drop(question.take());
                    questions::withdraw(job).await?;
                }
            }
        }
        if let Some(id) = awaiting
            && (tagged.is_some()
                || (event["type"] == "user"
                    && event["isReplay"] == true
                    && event["uuid"] == current))
        {
            inbox.unwrap().settle(id, true).await?;
            progress.note("Claude accepted your update");
            awaiting = None;
        }
        progress.claude_context(&event);
        match event["type"].as_str() {
            Some("rate_limit_event") => progress.limits(crate::models::reserve::claude(&event)),
            Some("system") if event["subtype"] == "init" => {
                ensure!(seen.is_some(), "Claude did not identify this session");
                if job.isolated() || interactive || job.shell() {
                    let mut allowed: Vec<_> = (tools.iter())
                        .map(|t| if *t == AGENT { AGENT_LISTED } else { t })
                        .collect();
                    allowed.extend(daemon.names().iter().map(String::as_str));
                    ensure!(
                        event["cwd"].as_str().is_some_and(|s| Path::new(s) == cwd)
                            && event["permissionMode"]
                                == if mode == "manual" { "default" } else { mode }
                            && event["additional_directories"] == json!([])
                            && event["mcp_servers"] == daemon.servers()
                            && event["tools"].as_array().is_some_and(|tools| {
                                tools.len() == allowed.len()
                                    && allowed.iter().all(|tool| tools.iter().any(|v| v == tool))
                            }),
                        POSTURE
                    );
                } else if daemon.offered() {
                    // Exactly the daemon's server and tools, beside the
                    // file tools this mode has always had.
                    ensure!(daemon.listed(&event), POSTURE);
                }
                if !open && let Some(input) = inbox {
                    input.open().await?;
                }
                model = event["model"].as_str().map(str::to_owned);
                open = true;
            }
            Some("system") if event["subtype"] == "compact_boundary" => compacted = true,
            Some("system")
                if event["subtype"] == "permission_denied"
                    && event["decision_reason_type"] == "classifier" =>
            {
                progress.note("Claude Code's reviewer stopped a command");
                if let Some(session) = seen {
                    stopped.open(job, session, &event).await?;
                }
            }
            Some("user") if job.kind == "review" && open => {
                review_read |=
                    read_patch(&event, cwd) || reading.as_ref().is_some_and(|r| ran(&event, r));
            }
            Some("assistant") if event["error"].is_null() => {
                if let Some(input) = inbox {
                    input.began(seen).await?;
                }
                // The CLI recovered. A later, unrelated failure has its own cause.
                fault = Value::Null;
                let lead = interactive
                    && open
                    && question.is_none()
                    && interrupt.is_none()
                    && awaiting.is_none()
                    && requests.current(&event, &current, seen);
                if let Some(parts) = event["message"]["content"].as_array() {
                    for part in parts {
                        match part["type"].as_str() {
                            Some("text") if !job.isolated() => {
                                progress.message(part["text"].as_str().unwrap_or_default())
                            }
                            Some("tool_use") => {
                                stopped.observe(part);
                                if part["name"] == "AskUserQuestion" {
                                    if lead {
                                        requests.record(part)?;
                                    }
                                } else if daemon.names().iter().any(|n| part["name"] == **n) {
                                    // Noted when the host answers the call.
                                } else {
                                    progress.note("Claude Code is working with project files")
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some("assistant") => fault = fault_fields(&event),
            Some("control_response") if event["response"]["request_id"] == usage => {
                before = event
                    .pointer("/response/response/session/model_usage")
                    .cloned();
            }
            Some("control_response") => {
                let response = &event["response"];
                if let Some(input) = &interrupt
                    && response["request_id"] == input.native_id.to_string()
                    && response["subtype"] != "success"
                {
                    inbox.unwrap().settle(input.id, false).await?;
                    interrupt = None;
                }
            }
            Some("result") => {
                if job.session.is_some()
                    && event["num_turns"] == 0
                    && event["stop_reason"].is_null()
                    && event["is_error"] == false
                    && event["subtype"] == "success"
                {
                    continue;
                }
                ensure!(
                    (!job.isolated() && !interactive) || open,
                    "Claude did not confirm its permissions"
                );
                if let Some(update) = interrupt.take() {
                    // A normal result can win the race with interrupt. In
                    // either case send the correction exactly once in this
                    // same session, before verification or another turn.
                    ensure!(
                        event["subtype"] == "error_during_execution"
                            || event["subtype"] == "success",
                        "Claude stopped before the update could be delivered"
                    );
                    // A research call of the interrupted message is over
                    // for the CLI; its run keeps going.
                    daemon.abandon();
                    let content = message(&update.body, &update.pictures);
                    user(server, update.native_id, content).await?;
                    fault = Value::Null;
                    requests.active_message = false;
                    current = update.native_id.to_string();
                    awaiting = Some(update.id);
                    continue;
                }
                ensure!(
                    awaiting.is_none(),
                    "Claude did not acknowledge the live update. Inspect the conversation before retrying."
                );
                // The run keeps its place until the person answers a
                // stopped command, then continues in this same session.
                if let Some(id) = stopped.settle(job, server).await? {
                    fault = Value::Null;
                    requests.active_message = false;
                    current = id.to_string();
                    continue;
                }
                return Ok(Ended {
                    event,
                    compacted,
                    review_read,
                    fault,
                    before,
                    model,
                });
            }
            _ => {}
        }
    }
}

// Only the current top-level assistant message can offer a question. SDK
// controls are separate frames and the CLI may normalize or strip extra
// fields. Require exact agreement so hidden fields cannot become a prompt.
#[derive(Default)]
struct Requests {
    active_message: bool,
    ids: HashSet<Uuid>,
    tools: HashSet<String>,
    offer: Option<Value>,
}

impl Requests {
    // Claude tags only the first assistant frame of a command. Later
    // tool continuations belong to that same, uninterrupted session.
    fn current(&mut self, event: &Value, message: &str, session: Option<Uuid>) -> bool {
        if !session.is_some_and(|id| event["session_id"] == id.to_string())
            || event.get("parent_tool_use_id") != Some(&Value::Null)
            || event.get("agent_id").is_some()
            || event["message"]["role"] != "assistant"
            || event["isReplay"] == true
        {
            return false;
        }
        if event["user_message_uuid"] == message && event["user_message_uuids"] == json!([message])
        {
            self.active_message = true;
            return true;
        }
        self.active_message
            && event.get("user_message_uuid").is_none()
            && event.get("user_message_uuids").is_none()
    }

    fn record(&mut self, part: &Value) -> Result<()> {
        self.offer = None;
        if let Some(id) = part["id"].as_str()
            && !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            && self.tools.insert(id.to_owned())
        {
            ensure!(
                self.tools.len() <= 1000,
                "Too many Claude question requests"
            );
            self.offer = Some(part.clone());
        }
        Ok(())
    }

    fn matches(&mut self, event: &Value) -> Result<bool> {
        let Some(id) = event["request_id"]
            .as_str()
            .and_then(|id| id.parse::<Uuid>().ok())
        else {
            return Ok(false);
        };
        let fresh = self.ids.insert(id);
        ensure!(self.ids.len() <= 2000, "Too many Claude control requests");
        let request = &event["request"];
        if self
            .offer
            .as_ref()
            .is_none_or(|part| part["id"] != request["tool_use_id"])
        {
            return Ok(false);
        }
        let part = self.offer.take().unwrap();
        Ok(fresh
            && !id.is_nil()
            && event["request_id"] == id.to_string()
            && event.as_object().is_some_and(|obj| obj.len() == 3)
            && request.as_object().is_some_and(|obj| obj.len() == 6)
            && request["subtype"] == "can_use_tool"
            && request["tool_name"] == "AskUserQuestion"
            && request["display_name"] == "AskUserQuestion"
            && request["requires_user_interaction"] == true
            && request["input"] == part["input"])
    }
}

fn fields(input: &Value) -> Option<Vec<questions::Field>> {
    let rows = input["questions"].as_array()?;
    if input.as_object()?.len() != 1 || !(1..=4).contains(&rows.len()) {
        return None;
    }
    let mut fields = Vec::new();
    for row in rows {
        let multiple = row["multiSelect"].as_bool()?;
        let choices = row["options"].as_array()?;
        if row.as_object()?.len() != 4 || !(2..=4).contains(&choices.len()) {
            return None;
        }
        let mut options = Vec::new();
        for choice in choices {
            if choice.as_object()?.len() != 2 {
                return None;
            }
            options.push(questions::Choice {
                label: choice["label"].as_str()?.to_owned(),
                description: choice["description"].as_str()?.to_owned(),
            });
        }
        fields.push(questions::Field {
            header: row["header"].as_str()?.to_owned(),
            question: row["question"].as_str()?.to_owned(),
            options,
            multiple,
            custom: true,
            min: 1,
            max: if multiple { choices.len() + 1 } else { 1 },
            command: None,
        });
    }
    Some(fields)
}

fn deny(id: &Value, message: &str) -> Value {
    json!({"type":"control_response","response":{"request_id":id,"subtype":"success",
        "response":{"behavior":"deny","message":message}}})
}

const REFUSED: &str = "No answer or permission was provided.";

struct Waiting<'a> {
    id: Value,
    tool: Value,
    input: Value,
    fields: Vec<questions::Field>,
    reply: questions::Pending<'a>,
}

impl<'a> Waiting<'a> {
    async fn open(job: &'a Job, session: Uuid, event: &Value) -> Result<Option<Self>> {
        let input = &event["request"]["input"];
        let Some(fields) = fields(input) else {
            return Ok(None);
        };
        let id = &event["request_id"];
        let reply = questions::open(
            job,
            &session.to_string(),
            id.as_str().context("Missing Claude request ID")?,
            fields.clone(),
            None,
        )
        .await?;
        Ok(reply.map(|reply| Waiting {
            id: id.clone(),
            tool: event["request"]["tool_use_id"].clone(),
            input: input.clone(),
            fields,
            reply,
        }))
    }

    async fn send(
        mut self,
        job: &Job,
        server: &mut process::Interactive,
        reply: questions::Reply,
    ) -> Result<()> {
        let response = if let Some(values) = &reply.answers {
            ensure!(
                values.len() == self.fields.len(),
                "Unexpected Claude answer count"
            );
            let mut answers = serde_json::Map::new();
            for (field, value) in self.fields.into_iter().zip(values) {
                let mut selected = Vec::new();
                for index in &value.choices {
                    selected.push(
                        field
                            .options
                            .get(*index)
                            .context("Unknown Claude option")?
                            .label
                            .as_str(),
                    );
                }
                if !value.text.is_empty() {
                    selected.push(&value.text);
                }
                answers.insert(field.question, json!(selected.join(", ")));
            }
            self.input["answers"] = Value::Object(answers);
            json!({"type":"control_response","response":{"request_id":self.id,"subtype":"success",
                  "response":{"behavior":"allow","updatedInput":self.input}}})
        } else {
            deny(&self.id, reply.missed().as_deref().unwrap_or(REFUSED))
        };
        server.send(&response).await?;
        reply.sent(job).await
    }
}

/// What a stopped tool use wanted, as the person sees it: the shell
/// command, or the file an edit would change.
fn wanted(tool: Option<&str>, input: &Value) -> Option<String> {
    match tool? {
        "Bash" => input["command"].as_str().map(str::to_owned),
        "Edit" | "Write" => input["file_path"].as_str().map(|f| format!("edit {f}")),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

/// The reviewer's short label, such as "Untrusted content", never its text.
fn label(reason: Option<&str>) -> Option<&str> {
    let rest = reason?.strip_prefix('[')?;
    rest.split_once(']').map(|(label, _)| label.trim())
}

/// Most stopped commands put to the person in one turn.
const MOST_ASKED: usize = 1000;

/// Commands Claude Code's auto-mode reviewer stopped (Approve for me). In
/// print mode its denial goes to the model, not to a permission prompt, so
/// the host asks the person and gives Claude the answer after the result in
/// the same session: the reviewer lets a command the person allowed run.
#[derive(Default)]
struct Stopped<'a> {
    wanted: std::collections::HashMap<String, String>,
    pending: Option<(String, questions::Pending<'a>)>,
    decided: Option<(String, questions::Reply)>,
    asked: usize,
}

impl<'a> Stopped<'a> {
    fn observe(&mut self, part: &Value) {
        if self.wanted.len() < 256
            && let Some(id) = part["id"].as_str()
            && let Some(what) = wanted(part["name"].as_str(), &part["input"])
        {
            self.wanted.insert(id.to_owned(), what);
        }
    }

    async fn open(&mut self, job: &'a Job, session: Uuid, event: &Value) -> Result<()> {
        if self.pending.is_some() || self.decided.is_some() || self.asked >= MOST_ASKED {
            return Ok(());
        }
        let Some(tool) = event["tool_use_id"].as_str() else {
            return Ok(());
        };
        let Some(what) = self.wanted.get(tool).cloned() else {
            return Ok(());
        };
        let why = label(event["decision_reason"].as_str());
        let session = session.to_string();
        if let Some(reply) = approval::ask(job, &session, tool, "Claude Code", &what, why).await? {
            self.asked += 1;
            self.pending = Some((what, reply));
        }
        Ok(())
    }

    /// After a result: wait for an open question, then give Claude the
    /// person's answer as the next message. Returns that message's ID.
    async fn settle(
        &mut self,
        job: &Job,
        server: &mut process::Interactive,
    ) -> Result<Option<Uuid>> {
        if let Some((what, reply)) = self.pending.take() {
            self.decided = Some((what, reply.await?));
        }
        let Some((what, reply)) = self.decided.take() else {
            return Ok(None);
        };
        let body = if approval::allowed(&reply) {
            format!(
                "The person allowed this command in Check in: {what}\nRun it now and continue the task."
            )
        } else {
            format!(
                "The person did not allow this command in Check in: {what}\nDo not run it or work around it. Finish what you can without it and say what is left."
            )
        };
        let id = Uuid::new_v4();
        user(server, id, body.as_str()).await?;
        reply.sent(job).await?;
        Ok(Some(id))
    }
}

/// A permission prompt Claude Code sent the host for the shell or an edit
/// (restricted mode asks before writes to settings, Git and tool files).
/// The CLI waits for the answer.
struct Held<'a> {
    id: Value,
    input: Value,
    reply: questions::Pending<'a>,
}

impl<'a> Held<'a> {
    async fn open(
        job: &'a Job,
        session: Uuid,
        event: &Value,
        asked: &mut usize,
    ) -> Result<Option<Self>> {
        let request = &event["request"];
        let Some(id) = event["request_id"].as_str() else {
            return Ok(None);
        };
        if request["subtype"] != "can_use_tool" || *asked >= MOST_ASKED {
            return Ok(None);
        }
        let Some(what) = wanted(request["tool_name"].as_str(), &request["input"]) else {
            return Ok(None);
        };
        let session = session.to_string();
        let Some(reply) = approval::ask(job, &session, id, "Claude Code", &what, None).await?
        else {
            return Ok(None);
        };
        *asked += 1;
        Ok(Some(Held {
            id: event["request_id"].clone(),
            input: request["input"].clone(),
            reply,
        }))
    }

    async fn send(
        self,
        job: &Job,
        server: &mut process::Interactive,
        reply: questions::Reply,
    ) -> Result<()> {
        let response = if approval::allowed(&reply) {
            json!({"type":"control_response","response":{"request_id":self.id,"subtype":"success",
                "response":{"behavior":"allow","updatedInput":self.input}}})
        } else {
            deny(&self.id, REFUSED)
        };
        server.send(&response).await?;
        reply.sent(job).await
    }
}

// Use the CLI's actual text read and matching, successful tool result. A
// requested path, a denial, or an assistant message is not a read receipt.
fn read_patch(event: &Value, cwd: &Path) -> bool {
    let result = &event["tool_use_result"];
    let file = &result["file"];
    event["isReplay"] != true
        && result["type"] == "text"
        && file["filePath"].as_str().is_some_and(|path| {
            let patch = cwd.join("changes.patch");
            let path = cwd.join(path);
            if !std::fs::metadata(&patch).is_ok_and(|m| m.len() == 0) {
                return path == patch;
            }
            // With no changes, only a real text file under the isolated
            // source directory can demonstrate implementation access.
            path.canonicalize().is_ok_and(|file| {
                (file.starts_with(cwd.join("candidate")) || file.starts_with(cwd.join(super::WORK)))
                    && file.is_file()
            })
        })
        && file["content"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && event["message"]["content"].as_array().is_some_and(|parts| {
            parts.iter().any(|part| {
                part["type"] == "tool_result"
                    && part["is_error"] != true
                    && part["content"].as_str().is_some_and(|s| !s.is_empty())
            })
        })
}

/// A finished answer that Claude Code marks as an error only because its
/// reviewer could not be reached for some command, which then did not run. A
/// review does without that command.
fn unchecked(result: &Value) -> bool {
    result["terminal_reason"] == "completed"
        && result["api_error_status"].is_null()
        && result["errors"].as_array().is_some_and(|errors| {
            !errors.is_empty()
                && errors.iter().all(|e| {
                    e.as_str()
                        .is_some_and(|e| e.ends_with("[auto_mode_unchecked]"))
                })
        })
}

#[test]
fn a_command_nobody_could_check_does_not_discard_a_review() {
    // As Claude Code 2.1.357 reports it.
    let result = json!({"type":"result","subtype":"success","is_error":true,"terminal_reason":"completed",
        "api_error_status":null,"errors":["Auto mode could not check some actions Claude tried, so they did not run: Bash. To run them, use another permission mode. [auto_mode_unchecked]"]});
    assert!(unchecked(&result));
    for (key, value) in [
        ("terminal_reason", json!("max_turns")),
        ("api_error_status", json!(529)),
        ("errors", json!([])),
        ("errors", json!(["Overloaded"])),
        ("errors", json!(["a [auto_mode_unchecked]", "Overloaded"])),
    ] {
        let mut other = result.clone();
        other[key] = value;
        assert!(!unchecked(&other), "{key}");
    }
}

/// The same through the shell: a command that succeeded and what it printed.
fn ran(event: &Value, reading: &Reading) -> bool {
    event["isReplay"] != true
        && event["message"]["content"].as_array().is_some_and(|parts| {
            parts
                .iter()
                .any(|p| p["type"] == "tool_result" && p["is_error"] != true)
        })
        && event["tool_use_result"]["stdout"]
            .as_str()
            .is_some_and(|text| reading.shown(text))
}

#[test]
fn questions_require_the_active_command_and_an_exact_tool_callback() {
    let mut requests = Requests::default();
    let session = Uuid::new_v4();
    let current = Uuid::new_v4().to_string();
    let follow = json!({"session_id":session,"parent_tool_use_id":null,
                        "message":{"role":"assistant"}});
    assert!(!requests.current(&follow, &current, Some(session)));
    let mut first = follow.clone();
    first["user_message_uuid"] = json!(current);
    first["user_message_uuids"] = json!([current]);
    assert!(!requests.current(&first, "old", Some(session)));
    assert!(!requests.current(&first, &current, Some(Uuid::new_v4())));
    assert!(requests.current(&first, &current, Some(session)));
    assert!(requests.current(&follow, &current, Some(session)));
    for (field, value) in [
        ("parent_tool_use_id", json!("child")),
        ("agent_id", json!("helper")),
        ("isReplay", json!(true)),
        ("user_message_uuid", json!("old")),
    ] {
        let mut stale = follow.clone();
        stale[field] = value;
        assert!(!requests.current(&stale, &current, Some(session)));
    }

    let input = json!({"questions":[{"header":"Team","question":"Which team?",
        "options":[{"label":"Red","description":"Warm"},{"label":"Blue","description":"Cool"}],
        "multiSelect":false}]});
    assert_eq!(fields(&input).unwrap()[0].max, 1);
    for path in ["/questions/0", "/questions/0/options/0", ""] {
        let mut hidden = input.clone();
        hidden.pointer_mut(path).unwrap()["isSecret"] = json!(true);
        assert!(fields(&hidden).is_none());
    }

    let tool = json!({"id":"toolu_once","input":input});
    let event = json!({"type":"control_request","request_id":Uuid::new_v4(),
        "request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
        "display_name":"AskUserQuestion","tool_use_id":tool["id"],
        "input":input,"requires_user_interaction":true}});
    for (name, value) in [
        ("agent_id", json!("child")),
        ("tool_name", json!("Read")),
        ("tool_use_id", json!("toolu_unknown")),
        ("input", json!({"questions":[]})),
        ("requires_user_interaction", json!(false)),
        ("permission_suggestions", json!([])),
    ] {
        let mut state = Requests::default();
        state.record(&tool).unwrap();
        let mut other = event.clone();
        other["request"][name] = value;
        assert!(!state.matches(&other).unwrap());
    }
    requests.record(&tool).unwrap();
    assert!(requests.matches(&event).unwrap());
    assert!(!requests.matches(&event).unwrap());
    requests.record(&tool).unwrap();
    assert!(requests.offer.is_none());
    let mut next = tool;
    next["id"] = json!("toolu_next");
    requests.record(&next).unwrap();
    let mut repeated = event;
    repeated["request"]["tool_use_id"] = next["id"].clone();
    assert!(!requests.matches(&repeated).unwrap());
}

#[test]
fn patch_receipt_requires_cli_content_and_a_successful_tool_result() {
    let cwd = Path::new("/workspace");
    let event = json!({
        "message":{"content":[{"type":"tool_result","content":"1\t+line"}]},
        "tool_use_result":{"type":"text","file":{"filePath":"/workspace/changes.patch","content":"+line"}}
    });
    assert!(read_patch(&event, cwd));
    let scratch = process::scratch().unwrap();
    let root = scratch.path();
    std::fs::create_dir(root.join("candidate")).unwrap();
    std::fs::write(root.join("candidate/calculator.py"), "a+b").unwrap();
    std::fs::write(root.join("changes.patch"), "").unwrap();
    let mut unchanged = event.clone();
    unchanged["tool_use_result"]["file"]["filePath"] = json!(root.join("candidate/calculator.py"));
    assert!(read_patch(&unchanged, root));
    unchanged["tool_use_result"]["file"]["filePath"] = json!("changes.patch");
    assert!(!read_patch(&unchanged, root));
    let mut denied = event.clone();
    denied["message"]["content"][0]["is_error"] = json!(true);
    assert!(!read_patch(&denied, cwd));
    for (field, value) in [("filePath", "candidate/changes.patch"), ("content", "")] {
        let mut unrelated = event.clone();
        unrelated["tool_use_result"]["file"][field] = json!(value);
        assert!(!read_patch(&unrelated, cwd));
    }
}
