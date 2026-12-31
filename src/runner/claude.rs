//! One Claude Code invocation per assignment. Restricted mode confines
//! file tools to the working directory and ignores settings files. Ask and
//! editing work get the shell (commands.rs): Approve for me runs in auto
//! mode, where Claude Code's own reviewer stops risky commands and the host
//! asks the person; Full access runs with no approvals. An Ask or a review
//! has no edit tools and the project is read-only to its processes
//! (confine.rs). Every turn with a shell has Claude Code's own web tools.
//! Subagents run separately after host admission, with at most the lead's
//! access. The review of a Dependabot PR keeps read-only
//! file tools and snapshots have none.

use super::{Job, Progress, Reply, approval, process, reading::Reading, session_id};
use crate::{commands::Mode, held, models::Telemetry, steering};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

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
            job.test_files(),
        )?;
        cmd.env("XDG_RUNTIME_DIR", runtime.path())
            .env("TMPDIR", scratch.path())
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        crate::attribution::commits(&mut cmd, scratch.path(), job)?;
        if job.shell() {
            // Long commands belong to `sc job`. Subfloor admits subagents
            // separately and ends them with the turn.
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

    // Only a turn that can put a stopped command to the person gets the SDK
    // callback. Claude Code's own question tool is in no turn's list: agents
    // ask with the daemon's (`questions`), which never holds them.
    let prompts = approval::offered(job) && help.contains("--permission-prompt-tool");
    let mut tools = match () {
        () if job.snapshot() => vec![],
        () if job.investigates() || job.kind == "review" => vec!["Read", "Glob", "Grep"],
        () => vec!["Read", "Glob", "Grep", "Edit", "Write"],
    };
    if job.shell() {
        tools.extend(["Bash", "WebSearch", "WebFetch"]);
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
        .filter(|_| !job.closing)
        .filter(|tool| match *tool {
            "Bash" | "Edit" | "Write" => job.shell() && job.commands == Mode::Full,
            "WebSearch" | "WebFetch" => true,
            _ => false,
        })
        .collect();
    let mode = match () {
        () if job.closing => "dontAsk",
        () if job.shell() && job.commands == Mode::Approve => "auto",
        () if job.shell() || job.isolated() => "dontAsk",
        () => "acceptEdits",
    };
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
    if prompts {
        cmd.args([
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
        ]);
    } else {
        cmd.args(["--permission-prompts", "none"]);
    }
    if matches!(job.kind.as_str(), "ops" | "small") || job.closing {
        ensure!(
            help.contains("--no-session-persistence"),
            "Update Claude Code for ephemeral sessions"
        );
        let turns = if job.closing {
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
        echoed,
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
    if !echoed {
        progress.answer(answer);
    }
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

/// How a turn ended.
struct Ended {
    event: Value,
    echoed: bool,
    compacted: bool,
    review_read: bool,
    fault: Value,
    /// What a resumed session had used before this turn, by model.
    before: Option<Value>,
    /// The lead's model, as Claude Code reports it.
    model: Option<String>,
}

fn init_directory(event: &Value, cwd: &Path, confirmed: bool) -> bool {
    let Some(dir) = event["cwd"].as_str().map(Path::new) else {
        return false;
    };
    if !confirmed {
        return dir == cwd;
    }
    // Claude keeps Bash's cwd across live updates. Resolve it before
    // accepting a subfolder so a symlink or `..` cannot escape the root.
    dir == cwd
        || (dir.starts_with(cwd)
            && dir
                .canonicalize()
                .is_ok_and(|dir| dir.starts_with(cwd) && dir.is_dir()))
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
    // The result can repeat the last assistant text. Compare only within
    // this prompt, without keeping an extra copy of the unredacted message.
    let mut last_text = None;
    let mut compacted = false;
    let mut review_read = false;
    let reading = (job.kind == "review" && job.shell()).then(|| Reading::new(cwd));
    let mut open = false;
    let mut interrupt: Option<steering::Input> = None;
    let mut awaiting = None;
    let inbox = job.inbox.as_ref();
    let initial = Uuid::new_v4();
    let mut current = initial.to_string();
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
            _=steering::notified(inbox),if open && interrupt.is_none() && awaiting.is_none()=>{
                if let Some(update)=inbox.unwrap().next().await? {
                    // Streaming another prompt alone queues it behind a full
                    // response. Interrupt first, then redirect this session.
                    server.send(&json!({"type":"control_request","request_id":update.native_id,
                        "request":{"subtype":"interrupt"}})).await?;
                    interrupt=Some(update);
                }
                continue;
            }
        };
        // Always respond to a permission request, including a child's.
        if event["type"] == "control_request" {
            let id = &event["request_id"];
            ensure!(
                held.as_ref().is_none_or(|h| h.id != *id) && !daemon.opened(id),
                "Claude reused a pending request ID"
            );
            if daemon.control(server, &event, open, progress).await? {
                continue;
            }
            if held.is_none()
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
            if held.as_ref().is_some_and(|h| h.id == event["request_id"]) {
                drop(held.take());
                held::withdraw(job).await?;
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
        // A missing resume can fail before init, sometimes with a new
        // session ID on the error frame. Never infer loss from an API 404.
        if let Some(id) = job.session
            && event["type"] == "result"
            && event["is_error"] == true
            && event["errors"].as_array().is_some_and(|errors| {
                errors
                    .iter()
                    .any(|e| e == &format!("No conversation found with session ID: {id}"))
            })
        {
            return Err(crate::history::SessionGone.into());
        }
        if let Some(id) = event
            .get("session_id")
            .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            seen = Some(session_id(id, seen)?);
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
                if job.isolated() || job.shell() {
                    let mut allowed = tools.to_vec();
                    allowed.extend(daemon.names().iter().map(String::as_str));
                    ensure!(
                        init_directory(&event, cwd, open)
                            && event["permissionMode"] == mode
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
                if let Some(parts) = event["message"]["content"].as_array() {
                    for part in parts {
                        match part["type"].as_str() {
                            Some("text") if !job.isolated() => {
                                let text = part["text"].as_str().unwrap_or_default();
                                progress.answer(text);
                                last_text = Some(Sha256::digest(text.trim()));
                                progress.preview(text);
                            }
                            Some("tool_use") => {
                                stopped.observe(part);
                                if daemon.names().iter().any(|n| part["name"] == **n) {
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
                    !job.isolated() || open,
                    "Claude did not confirm its permissions"
                );
                let echoed = last_text.take().is_some_and(|last| {
                    event["result"]
                        .as_str()
                        .is_some_and(|s| Sha256::digest(s.trim()) == last)
                });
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
                    let update = inbox.unwrap().dispatch(update).await?;
                    let content = message(&update.body, &update.pictures);
                    user(server, update.native_id, content).await?;
                    fault = Value::Null;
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
                    current = id.to_string();
                    continue;
                }
                if event["subtype"] == "success"
                    && (event["is_error"] == false || unchecked(&event))
                    && let (Some(session), Some(answer)) = (seen, event["result"].as_str())
                    && let Some(prompt) = progress.request_read(session, answer, review_read)
                {
                    if !echoed {
                        progress.answer(answer);
                    }
                    let id = Uuid::new_v4();
                    user(server, id, prompt).await?;
                    fault = Value::Null;
                    current = id.to_string();
                    continue;
                }
                return Ok(Ended {
                    event,
                    echoed,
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

fn deny(id: &Value, message: &str) -> Value {
    json!({"type":"control_response","response":{"request_id":id,"subtype":"success",
        "response":{"behavior":"deny","message":message}}})
}

const REFUSED: &str = "No answer or permission was provided.";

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
    pending: Option<(String, held::Pending<'a>)>,
    decided: Option<(String, held::Reply)>,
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
    reply: held::Pending<'a>,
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
        reply: held::Reply,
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
fn subsequent_init_only_allows_directories_under_the_start() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let cwd = root.join("work");
    let sub = cwd.join("sub");
    let sibling = root.join("work-other");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir(&sibling).unwrap();
    std::fs::write(cwd.join("file"), "").unwrap();
    std::os::unix::fs::symlink(&sibling, cwd.join("link")).unwrap();

    assert!(init_directory(&json!({"cwd":cwd}), &cwd, false));
    assert!(init_directory(&json!({"cwd":cwd}), &cwd, true));
    assert!(!init_directory(&json!({"cwd":sub}), &cwd, false));
    assert!(init_directory(&json!({"cwd":sub}), &cwd, true));
    for rejected in [
        json!(sibling),
        json!(sub.join("../..")),
        json!(cwd.join("link")),
        json!(cwd.join("file")),
        json!("sub"),
        Value::Null,
    ] {
        assert!(!init_directory(&json!({"cwd":rejected}), &cwd, true));
    }
}

#[test]
fn subsequent_init_accepts_the_noncanonical_start_directory() {
    let scratch = tempfile::tempdir().unwrap();
    let work = scratch.path().join("work");
    let cwd = scratch.path().join("work-link");
    std::fs::create_dir(&work).unwrap();
    std::os::unix::fs::symlink(&work, &cwd).unwrap();

    assert!(init_directory(&json!({"cwd":cwd}), &cwd, true));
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
