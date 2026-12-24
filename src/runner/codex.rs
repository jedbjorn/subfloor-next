//! One stdio app-server per active assignment. Resume the exact native thread,
//! accept input only for its current turn, and of Codex's own helpers' threads
//! take only their usage and approval requests.
//! Editing work follows the
//! command mode (commands.rs): Approve for me runs in Codex's workspace-write
//! sandbox, asks for approval on request and routes requests to Codex's
//! auto reviewer; one that reaches this host goes to the person in Check in.
//! Full access runs with no sandbox and no approvals. An Ask and a review do
//! the same on a host whose files stay read-only (confine.rs), a review in a
//! fresh thread. No turn takes the account's or the repository's own skills,
//! instructions or agent roles (inspection.rs). In an Ask Codex's
//! sandbox writes only the temporary folder: workspace-write would first
//! create files in the checkout, which no Ask can.
use super::approval;
use super::{
    Job, Progress, Reply,
    lead_tools::{Answer, LeadTools, Open},
    process::{self, Interactive},
    reading::Reading,
    session_id,
};
use crate::{commands::Mode, models::Telemetry, questions, steering};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};
use tokio::{process::Command, time::timeout};
use uuid::Uuid;

mod compact;
mod input;
mod inspection;
mod research;
pub(super) use compact::compact;

fn cli(job: &Job, cwd: &Path, view: Option<&super::confine::ReadOnly>) -> Result<Command> {
    process::harness(&job.codex, cwd, "CODEX_HOME", job.profile.as_deref(), view)
}

async fn capabilities(job: &Job, cwd: &Path) -> Result<Option<&'static str>> {
    let features = process::output(cli(job, cwd, None)?.args(["features", "list"]), 65536)
        .await
        .context("Cannot inspect Codex. Check the CLI and SF_CODEX.")?;
    Ok(["multi_agent_v2", "multi_agent"].into_iter().find(|name| {
        features
            .lines()
            .any(|line| line.split_whitespace().next() == Some(*name) && !line.contains("removed"))
    }))
}

// Current catalog models run every tool, dynamic tools included, through
// the code-mode host. With the host off, no tool call can succeed. The
// feature flags no longer withhold delegation or question tools from these
// models, so close those with their own switches.
/// What a turn asks of Codex's sandbox and approvals.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Policy {
    /// Snapshots, and the review of a Dependabot PR.
    ReadOnly,
    /// A Dependabot repair: its own permission profile (inspection.rs) edits
    /// the private checkout only, with no shell, network or approvals.
    Repair,
    /// An Ask, Approve for me: reads everything, writes its temporary folder.
    Ask,
    /// Editing work and review, Approve for me.
    Approve,
    /// Any turn with a shell, Full access.
    Full,
    /// A chat's closing turn: reads, and asks for nothing.
    Closing,
}

impl Policy {
    fn of(job: &Job) -> Self {
        if job.closing.is_some() {
            Self::Closing
        } else if job.isolated() && !job.shell() {
            Self::ReadOnly
        } else if job.bot_pr {
            Self::Repair
        } else if job.commands == Mode::Full {
            Self::Full
        } else if job.kind == "ask" {
            Self::Ask
        } else {
            Self::Approve
        }
    }

    /// Codex may ask, and its own reviewer answers first.
    fn asks(self) -> bool {
        matches!(self, Self::Approve | Self::Ask)
    }

    fn approval(self) -> &'static str {
        if self.asks() { "on-request" } else { "never" }
    }
}

fn settings(questions: bool, delegation: bool, policy: Policy) -> Vec<&'static str> {
    let mut settings = vec![
        if policy.asks() {
            "approval_policy=\"on-request\""
        } else {
            "approval_policy=\"never\""
        },
        "allow_login_shell=false",
        // The web is open; only a Dependabot PR's repair stays offline.
        if policy == Policy::Approve {
            "sandbox_workspace_write.network_access=true"
        } else {
            "sandbox_workspace_write.network_access=false"
        },
        "sandbox_workspace_write.writable_roots=[]",
        "sandbox_workspace_write.exclude_slash_tmp=true",
        "sandbox_workspace_write.exclude_tmpdir_env_var=false",
        // A closing turn keeps the chat's tools, for the prompt cache.
        if policy.asks() || matches!(policy, Policy::Full | Policy::Closing) {
            "web_search=\"live\""
        } else {
            "web_search=\"disabled\""
        },
        // The app writes everything an agent starts with.
        "project_doc_max_bytes=0",
        "features.code_mode_host=true",
        "features.shell_snapshot=false",
        "features.hooks=false",
        "features.apps=false",
        "features.plugins=false",
        "features.remote_control=false",
        "features.memories=false",
        "features.remote_plugin=false",
        // Codex's own default stops at three sub-agents.
        "agents.max_threads=16",
    ];
    settings.extend(if questions {
        [
            "features.default_mode_request_user_input=true",
            "tools.experimental_request_user_input.enabled=true",
        ]
    } else {
        [
            "features.default_mode_request_user_input=false",
            "tools.experimental_request_user_input.enabled=false",
        ]
    });
    if !delegation {
        settings.extend([
            "features.multi_agent=false",
            "features.multi_agent_v2=false",
            "agents.enabled=false",
        ]);
    }
    settings
}

// config/read reflects the merged launch settings. Fail closed if a profile
// or CLI change leaves tools unreachable or delegation open.
fn posture(config: &Value, delegation: bool) -> Result<()> {
    ensure!(
        config["features"]["code_mode_host"] != false
            && (delegation || config["agents"]["enabled"] == false),
        "Codex did not confirm the requested tool settings. Prompt withheld."
    );
    Ok(())
}

pub(super) async fn invoke(job: &Job, cwd: &Path, progress: &Progress) -> Result<Reply> {
    super::confine::check().await?;
    if let Some(child) = &job.research {
        return research::invoke(job, child, cwd, progress).await;
    }
    let feature = if !job.shell() {
        None
    } else {
        capabilities(job, cwd).await?
    };
    let runtime = process::scratch()?;
    let scratch = process::scratch()?;
    let view = process::ask_view(job, cwd, "CODEX_HOME", &[runtime.path(), scratch.path()])?;
    let mut cmd = cli(job, cwd, view.as_ref())?;
    cmd.env("XDG_RUNTIME_DIR", runtime.path())
        .env("TMPDIR", scratch.path())
        .args(["app-server", "--listen", "stdio://"]);
    if view.is_some() {
        process::caches(&mut cmd, scratch.path());
    }
    for setting in settings(questions::enabled(job), feature.is_some(), Policy::of(job)) {
        cmd.args(["-c", setting]);
    }
    inspection::plain(&mut cmd, cwd);
    if let Some(name) = feature {
        cmd.args(["--enable", name]);
        progress.note("Codex started with native delegation available");
    } else {
        progress.note("Codex started without native delegation");
    }
    if job.isolated() || job.bot_pr {
        inspection::fresh(&mut cmd);
    }
    if !job.shell() {
        inspection::restrict(&mut cmd);
        if job.kind == "review" {
            inspection::probe(cwd).await?;
        } else if job.bot_pr {
            ensure!(
                job.kind == "build"
                    && job.session.is_none()
                    && job.inbox.is_none()
                    && job.background.is_none()
                    && job.mixed.is_none()
                    && job.remote.is_none(),
                "A Dependabot repair requires a fresh local editing session."
            );
            inspection::probe_repair(cwd).await?;
        }
    }
    let mailbox = job
        .background
        .as_ref()
        .map(|agent| agent.install(&mut cmd, scratch.path(), runtime.path()))
        .transpose()?;
    let session = Interactive::spawn(&mut cmd).context("Cannot start the Codex app-server")?;
    let invocation = run(session, job, cwd, progress, feature.is_some());
    if let (Some(agent), Some(dir)) = (&job.background, mailbox) {
        tokio::select! {
            result=invocation=>result,
            _=agent.serve(dir)=>bail!("Job service stopped"),
        }
    } else {
        invocation.await
    }
}

// This host does not grant supplemental network, tools or write access.
async fn decline(server: &mut Interactive, frame: &Value) -> Result<bool> {
    if frame.get("method").is_some()
        && let Some(id) = frame.get("id")
    {
        server.send(&json!({"id":id,"error":{"code":-32601,"message":"Operation unavailable in Subfloor"}})).await?;
        return Ok(true);
    }
    Ok(false)
}

async fn rpc(server: &mut Interactive, id: i64, method: &str, params: Value) -> Result<Value> {
    exchange(server, id, method, params, None).await
}

struct Start {
    session: Uuid,
    early: Option<(Instant, Value)>,
}

async fn exchange(
    server: &mut Interactive,
    id: i64,
    method: &str,
    params: Value,
    start: Option<&mut Start>,
) -> Result<Value> {
    let response = async {
        server
            .send(&json!({"id":id,"method":method,"params":params}))
            .await?;
        response(server, id, start).await
    };
    let mut frame = timeout(Duration::from_secs(30), response)
        .await
        .with_context(|| format!("Codex did not answer {method} in 30 seconds"))??;
    if frame["result"].is_object() {
        return Ok(frame["result"].take());
    }
    let message = frame["error"]["message"].as_str().unwrap_or_default();
    // A limit at the start of a turn ends it like one in the middle.
    if usage_limited(message, &frame["error"]["data"]) {
        return Err(super::limits::Limited::error("codex", None));
    }
    bail!(
        "Codex {method} failed. {}",
        error_hint(message).unwrap_or("Check the installed model, CLI and login.")
    )
}

async fn response(
    server: &mut Interactive,
    id: i64,
    mut start: Option<&mut Start>,
) -> Result<Value> {
    loop {
        let frame = server.recv().await?;
        // A server request can race the turn/start receipt. Keep at most
        // one until we know the actual turn, without starting a human wait.
        if let Some(start) = start.as_deref_mut()
            && frame["params"]["threadId"] == start.session.to_string()
        {
            if frame["method"] == input::METHOD
                && request_id(&frame).is_some()
                && start.early.is_none()
            {
                start.early = Some((Instant::now(), frame));
                continue;
            }
            if let Some((_, early)) = &start.early {
                if frame["method"] == "serverRequest/resolved"
                    && frame["params"]["requestId"] == early["id"]
                {
                    start.early = None;
                } else if frame["method"] == "turn/completed"
                    && frame["params"]["turn"]["id"] == early["params"]["turnId"]
                {
                    bail!("Codex closed the turn before confirming its start");
                } else if frame.get("method").is_some() && frame["id"] == early["id"] {
                    bail!("Codex reused a pending request ID");
                }
            }
        }
        if !decline(server, &frame).await? && frame["id"] == id {
            return Ok(frame);
        }
    }
}

fn receipt(frame: &Value, turn: &str) -> Result<bool> {
    let accepted = frame["result"]["turnId"] == turn;
    ensure!(
        accepted && frame["error"].is_null()
            || frame["result"].is_null() && frame["error"]["code"].is_i64(),
        "Codex returned an unexpected steering receipt. Check the conversation before retrying."
    );
    Ok(accepted)
}

// The prompt is withheld unless Codex confirms the requested sandbox,
// approval policy and checkout. A reviewer of "user" is accepted for Approve
// for me: every request then reaches this host and the person, never fewer.
fn sandbox(response: &Value, cwd: &Path, policy: Policy, profile: Option<&str>) -> Result<()> {
    let sandbox = &response["sandbox"];
    let reviewed = matches!(
        response["approvalsReviewer"].as_str(),
        Some("auto_review" | "guardian_subagent" | "user")
    );
    let valid = match policy {
        Policy::ReadOnly | Policy::Closing => {
            sandbox["type"] == "readOnly" && sandbox["networkAccess"] == false
        }
        // The older sandbox names cannot say this one; the profile's name does.
        Policy::Ask => {
            reviewed
                && sandbox["type"] != "dangerFullAccess"
                && response["activePermissionProfile"]["id"]
                    .as_str()
                    .is_some_and(|id| Some(id) == profile)
                && response["activePermissionProfile"]["extends"].is_null()
        }
        Policy::Repair | Policy::Approve => {
            sandbox["type"] == "workspaceWrite"
                && sandbox["excludeSlashTmp"] == true
                && sandbox["writableRoots"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
                && sandbox["networkAccess"] == (policy == Policy::Approve)
                && (policy == Policy::Repair || reviewed)
        }
        Policy::Full => sandbox["type"] == "dangerFullAccess",
    };
    ensure!(
        valid
            && response["approvalPolicy"] == policy.approval()
            && response["cwd"]
                .as_str()
                .is_some_and(|s| Path::new(s) == cwd),
        "Codex did not confirm the requested sandbox and checkout. Prompt withheld."
    );
    Ok(())
}

async fn run(
    mut server: Interactive,
    job: &Job,
    cwd: &Path,
    progress: &Progress,
    delegation: bool,
) -> Result<Reply> {
    let isolated = job.isolated();
    // Without a shell of its own a turn gets a permission profile instead.
    let restricted = !job.shell();
    let fresh = isolated || job.bot_pr;
    let initialize = json!({
        "clientInfo":{"name":"subfloor","title":"Subfloor","version":env!("CARGO_PKG_VERSION")},
        "capabilities":{"experimentalApi":true}
    });
    rpc(&mut server, 1, "initialize", initialize).await?;
    server.send(&json!({"method":"initialized"})).await?;
    // Config tables merge by key, so an empty mcp_servers table would still
    // inherit user-configured integrations. Never log any config values.
    let mut disabled = serde_json::Map::new();
    {
        let config = rpc(
            &mut server,
            2,
            "config/read",
            json!({"includeLayers":false,"cwd":cwd}),
        )
        .await?;
        ensure!(
            config["config"].is_object(),
            "Cannot inspect Codex tool configuration"
        );
        posture(&config["config"], delegation)?;
        if fresh {
            ensure!(
                config["config"]["mcp_servers"].is_object(),
                "Cannot verify Codex integrations. Prompt withheld."
            );
            ensure!(
                config["config"]["model_instructions_file"].is_null()
                    && config["config"]["experimental_compact_prompt_file"].is_null(),
                "Codex is configured to read custom prompt files. Use a dedicated Codex profile or choose another provider. Prompt withheld."
            );
        }
        if let Some(entries) = config["config"]["mcp_servers"].as_object() {
            for name in entries.keys() {
                disabled.insert(name.clone(), json!({"enabled":false}));
            }
        }
    }
    let policy = Policy::of(job);
    let mut params =
        json!({"cwd":cwd,"approvalPolicy":policy.approval(),"config":{"mcp_servers":disabled}});
    let mut tools = Vec::new();
    let profile = if restricted {
        Some(inspection::configure(&mut server, cwd, &mut params, &job.kind, &mut tools).await?)
    } else {
        let mut profile = None;
        match policy {
            Policy::Ask => {
                profile = Some(inspection::permit(
                    &mut params,
                    json!({":root":"read",":tmpdir":"write"}),
                    true,
                ));
            }
            Policy::ReadOnly | Policy::Closing => params["sandbox"] = json!("read-only"),
            Policy::Repair | Policy::Approve => params["sandbox"] = json!("workspace-write"),
            Policy::Full => params["sandbox"] = json!("danger-full-access"),
        }
        if policy.asks() {
            // Codex's own reviewer decides most requests.
            params["approvalsReviewer"] = json!("auto_review");
        }
        inspection::without_skills(&mut server, cwd, &mut params).await?;
        if fresh {
            inspection::proofs(cwd, &mut tools).await;
        }
        profile
    };
    if let Some(model) = &job.model {
        params["model"] = json!(model);
    }
    if let Some(effort) = &job.effort {
        params["config"]["model_reasoning_effort"] = json!(effort);
    }
    super::context::codex_config(&mut params);
    if let Some(rules) = job.system() {
        // Codex puts these back after a compaction.
        params["developerInstructions"] = json!(rules);
    }
    let method = if let Some(id) = job.session {
        // Codex persists the tool definitions with the native thread.
        // thread/resume accepts no dynamicTools override.
        params["threadId"] = json!(id);
        params["excludeTurns"] = json!(true);
        if job.closing.is_some() {
            // A copy in memory: the chat's own thread stays as it is.
            params["ephemeral"] = json!(true);
            "thread/fork"
        } else {
            "thread/resume"
        }
    } else {
        tools.extend(daemon_tools(&LeadTools::new(job)));
        params["dynamicTools"] = Value::Array(tools);
        params["ephemeral"] = json!(fresh);
        "thread/start"
    };
    let thread = rpc(&mut server, 3, method, params).await;
    let thread = if let (true, Some(profile)) = (restricted, &profile) {
        let thread = thread.context("Codex could not start an isolated session. Check app-server support for permission profiles and dynamic tools.")?;
        inspection::confirm(&thread, profile, (!isolated).then_some(cwd))?;
        thread
    } else {
        thread?
    };
    if fresh {
        inspection::without_instructions(&thread)?;
    }
    ensure!(
        !(fresh || job.closing.is_some()) || thread["thread"]["ephemeral"] == true,
        "Codex did not confirm an ephemeral session. Prompt withheld."
    );
    let known = job.session.filter(|_| job.closing.is_none());
    let session = session_id(&thread["thread"]["id"], known)?;
    sandbox(&thread, cwd, policy, profile.as_deref())?;
    let telemetry = Telemetry::codex_session(&thread);
    let mut params = json!({"threadId":session,"input":message(&job.opening(), &job.pictures)});
    if let Some(effort) = &job.effort {
        params["effort"] = json!(effort);
    }
    let mut start = Start {
        session,
        early: None,
    };
    let started = exchange(
        &mut server,
        4,
        "turn/start",
        params,
        questions::enabled(job).then_some(&mut start),
    )
    .await
    .map_err(|e| match e.downcast_ref::<super::limits::Limited>() {
        Some(_) => progress.limited("codex"),
        None => e,
    })?;
    let turn = started["turn"]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Codex did not identify the active turn")?;
    if let Some(input) = &job.inbox {
        input.open().await?;
    }
    progress.stage("Codex is working on your request");
    listen(server, job, cwd, progress, start, turn, telemetry).await
}

/// The daemon's lead tools as Codex dynamic tools.
fn daemon_tools(tools: &LeadTools) -> Vec<Value> {
    tools
        .specs()
        .into_iter()
        .map(|spec| {
            json!({"name":spec.name,"type":"function","deferLoading":false,
                "description":spec.description,"inputSchema":spec.schema})
        })
        .collect()
}

/// A message and its pictures.
fn message(text: &str, pictures: &[String]) -> Value {
    let mut parts = vec![json!({"type":"text","text":text})];
    parts.extend(pictures.iter().map(
        |data| json!({"type":"image","url":format!("data:{};base64,{data}", crate::relay::kind(data))}),
    ));
    json!(parts)
}

/// A lead tool's answer: its text, then its pictures.
fn lead_reply(reply: &crate::research::tool::Reply) -> Value {
    let mut value =
        json!({"success":reply.ok,"contentItems":[{"type":"inputText","text":reply.text}]});
    if let Some(items) = value["contentItems"].as_array_mut() {
        items.extend(reply.images.iter().map(
            |data| json!({"type":"inputImage","imageUrl":format!("data:{};base64,{data}", crate::relay::kind(data))}),
        ));
    }
    value
}

async fn listen(
    mut server: Interactive,
    job: &Job,
    cwd: &Path,
    progress: &Progress,
    start: Start,
    turn: &str,
    mut telemetry: Telemetry,
) -> Result<Reply> {
    let mut in_flight: Option<Uuid> = None;
    let mut serial = 4i64;
    let mut answer = String::new();
    let mut review_read = false;
    let reading = (job.kind == "review" && job.shell()).then(|| Reading::new(cwd));
    let mut streaming: Option<(String, bool)> = None;
    let mut compacted = false;
    let mut issue = None;
    let Start { session, mut early } = start;
    let thread = session.to_string();
    let inbox = job.inbox.as_ref();
    // The open tool calls by request ID, polled alongside provider events.
    let mut open: Open<Value> = Open::default();
    // What Codex's own helpers used, by thread.
    let mut helpers: HashMap<String, Telemetry> = HashMap::new();
    let mut question: Option<input::Waiting<'_>> = None;
    let mut question_requests = 0;
    // Approve for me: one approval request at a time, put to the person.
    let mut approval: Option<(Value, questions::Pending<'_>)> = None;
    let mut approvals = 0;
    let mut seen_calls = HashSet::new();
    let mut seen_ids = HashSet::new();
    // A started research run outlives this turn; only the wait is dropped.
    let mut daemon = LeadTools::new(job);
    loop {
        let (received, frame) = if let Some(first) = early.take() {
            first
        } else {
            tokio::select! {
                frame=server.recv()=>(Instant::now(),frame?),
                (id, reply)=open.next(), if !open.is_empty()=>{
                    server.send(&json!({"id":id,"result":lead_reply(&reply)})).await?;
                    continue;
                }
                reply=async { (&mut question.as_mut().unwrap().reply).await }, if question.is_some()=>{
                    question.take().unwrap().send(job, &mut server, reply?).await?;
                    continue;
                }
                reply=async { (&mut approval.as_mut().unwrap().1).await }, if approval.is_some()=>{
                    let (id, _) = approval.take().unwrap();
                    let reply = reply?;
                    let decision = if approval::allowed(&reply) { "accept" } else { "decline" };
                    server.send(&json!({"id":id,"result":{"decision":decision}})).await?;
                    reply.sent(job).await?;
                    continue;
                }
                _=steering::notified(inbox),if in_flight.is_none() && question.is_none() && approval.is_none()=>{
                    if let Some(input)=inbox.unwrap().take().await? {
                        serial+=1;
                        server.send(&json!({"id":serial,"method":"turn/steer","params":{
                            "threadId":session,"expectedTurnId":turn,"clientUserMessageId":input.native_id,
                            "input":message(&input.body, &input.pictures)
                        }})).await?;
                        in_flight=Some(input.id);
                    }
                    continue;
                }
            }
        };
        let params = &frame["params"];
        // The person's own message is an item too.
        if matches!(
            frame["method"].as_str(),
            Some(
                "item/started"
                    | "item/completed"
                    | input::METHOD
                    | COMMAND_APPROVAL
                    | FILE_APPROVAL
            )
        ) && params["threadId"] == thread
            && params["item"]["type"] != "userMessage"
            && let Some(input) = inbox
        {
            input.began(Some(session)).await?;
        }
        let rpc_id = request_id(&frame);
        if frame.get("method").is_some()
            && let Some(id) = rpc_id
        {
            ensure!(
                question.as_ref().is_none_or(|q| q.id != *id)
                    && approval.as_ref().is_none_or(|(a, _)| a != id)
                    && !open.any(|open| open == id),
                "Codex reused a pending request ID"
            );
        }
        if let Some(method @ (COMMAND_APPROVAL | FILE_APPROVAL)) = frame["method"].as_str()
            && let Some(id) = rpc_id
        {
            approvals += 1;
            ensure!(approvals <= 1000, "Too many Codex approval requests");
            let what = if method == COMMAND_APPROVAL {
                params["command"].as_str().map(str::to_owned)
            } else {
                Some(params["grantRoot"].as_str().map_or_else(
                    || "change files".to_owned(),
                    |root| format!("change files under {root}"),
                ))
            };
            let key = format!(
                "{}/{}",
                params["itemId"].as_str().unwrap_or_default(),
                params["approvalId"].as_str().unwrap_or_default()
            );
            // A helper of Codex's own asks the same person.
            if (params["threadId"] != thread || params["turnId"] == turn)
                && valid_id(&key, 512)
                && seen_ids.insert(id.clone())
                && approval.is_none()
                && question.is_none()
                && in_flight.is_none()
                && let Some(what) = what
                && let Some(reply) = open
                    .alongside(approval::ask(
                        job,
                        &thread,
                        &key,
                        "Codex",
                        &what,
                        params["reason"].as_str(),
                    ))
                    .await?
            {
                progress.note("Codex is waiting for your answer on a command");
                approval = Some((id.clone(), reply));
            } else {
                server
                    .send(&json!({"id":id,"result":{"decision":"decline"}}))
                    .await?;
            }
            continue;
        }
        if frame["method"] == input::METHOD && questions::enabled(job) {
            question_requests += 1;
            ensure!(
                question_requests <= 1000,
                "Too many Codex question requests"
            );
            if params["threadId"] == thread
                && params["turnId"] == turn
                && let Some(key) = params["itemId"].as_str().filter(|s| valid_id(s, 256))
                && let Some(id) = rpc_id
                && (seen_calls.insert(key.to_owned()) & seen_ids.insert(id.clone()))
                && frame.get("result").is_none()
                && frame.get("error").is_none()
                && question.is_none()
                && in_flight.is_none()
                && let Some(waiting) = open
                    .alongside(input::open(job, &thread, id, params, received))
                    .await?
            {
                question = Some(waiting);
                continue;
            }
        }
        if let Some(tool) = params["tool"].as_str().filter(|t| daemon.handles(t))
            && frame["method"] == "item/tool/call"
            && params["threadId"] == thread
            && params["turnId"] == turn
            && params["namespace"].is_null()
            && let Some(key) = params["callId"].as_str().filter(|s| valid_id(s, 256))
            && let Some(id) = rpc_id
        {
            let fresh = seen_calls.insert(key.to_owned()) & seen_ids.insert(id.clone());
            match daemon.call(tool, key, params["arguments"].clone(), fresh, progress)? {
                Answer::Ready(reply) => {
                    server
                        .send(&json!({"id":id,"result":lead_reply(&reply)}))
                        .await?;
                }
                Answer::Pending(call) => open.push(id.clone(), call),
            }
            continue;
        }
        let repair = job.bot_pr && job.kind == "build";
        if (job.kind == "review" || repair)
            && frame["method"] == "item/tool/call"
            && frame.get("id").is_some()
            && params["threadId"] == thread
            && params["turnId"] == turn
            && params["namespace"].is_null()
            && ((params["tool"] == "shell" && !job.shell())
                || (!repair && params["tool"] == "inspect_proof"))
        {
            progress.note(if repair {
                "Inspecting the candidate for repair"
            } else {
                "Inspecting files in the read-only review copy"
            });
            review_read |= inspection::respond(&mut server, &frame, cwd, repair, progress).await?;
            continue;
        }
        if decline(&mut server, &frame).await? {
            continue;
        }
        if let Some(id) = in_flight
            && frame["id"] == serial
        {
            let accepted = receipt(&frame, turn)?;
            open.alongside(inbox.unwrap().settle(id, accepted)).await?;
            in_flight = None;
            if accepted {
                // A response produced before this correction cannot be the
                // final answer, even if the CLI closes immediately afterward.
                answer.clear();
                if let Some((_, stale)) = &mut streaming {
                    *stale = true;
                }
                progress.note("Codex accepted your update");
            }
            continue;
        }
        if frame["method"] == "account/rateLimits/updated" {
            progress.limits(crate::models::reserve::codex(params));
            continue;
        }
        super::taps::codex(&frame, progress);
        if params["threadId"] != thread {
            if frame["method"] == "thread/tokenUsage/updated"
                && let Some(helper) = params["threadId"].as_str()
            {
                let used = helpers.entry(helper.to_owned()).or_default();
                used.codex_request(&params["tokenUsage"]);
            }
            continue;
        }
        if (params.get("turnId").is_some() || params.get("item").is_some())
            && params["turnId"] != turn
        {
            continue;
        }
        progress.codex_context(&frame);
        let item = &params["item"];
        match frame["method"].as_str().unwrap_or_default() {
            "serverRequest/resolved"
                if question
                    .as_ref()
                    .is_some_and(|q| q.id == params["requestId"]) =>
            {
                drop(question.take());
                questions::withdraw(job).await?;
            }
            "serverRequest/resolved"
                if approval
                    .as_ref()
                    .is_some_and(|(id, _)| *id == params["requestId"]) =>
            {
                drop(approval.take());
                questions::withdraw(job).await?;
            }
            "item/autoApprovalReview/completed" if params["review"]["status"] == "denied" => {
                progress.note("Codex's reviewer stopped a command");
            }
            "item/started" => match item["type"].as_str() {
                Some("agentMessage") => {
                    streaming = item["id"].as_str().map(|id| (id.to_owned(), false));
                }
                Some("commandExecution") => progress.note("Running a project command"),
                Some("fileChange") => progress.note("Updating project files"),
                Some("collabAgentToolCall") => progress.note("Coordinating native helpers"),
                _ => {}
            },
            "item/completed" => match item["type"].as_str() {
                Some("agentMessage") => {
                    if let Some((id, true)) = streaming.take()
                        && item["id"] == id
                    {
                        continue;
                    }
                    if item["phase"] == "commentary" && !job.isolated() {
                        progress.message(item["text"].as_str().unwrap_or_default());
                    } else if item["phase"].is_null() || item["phase"] == "final_answer" {
                        let text = item["text"].as_str().unwrap_or_default();
                        answer = text.to_string();
                    }
                }
                Some("commandExecution") if item["status"] == "failed" => {
                    issue = sandbox_error(item["aggregatedOutput"].as_str().unwrap_or_default())
                        .or(issue);
                }
                Some("commandExecution") if item["exitCode"] == 0 => {
                    review_read |= reading
                        .as_ref()
                        .zip(item["aggregatedOutput"].as_str())
                        .is_some_and(|(reading, output)| reading.shown(output));
                }
                Some("contextCompaction") => compacted = true,
                _ => {}
            },
            "thread/compacted" => compacted = true,
            "thread/tokenUsage/updated" => telemetry.codex_request(&params["tokenUsage"]),
            "error" => {
                let msg = params["error"]["message"].as_str().unwrap_or_default();
                issue = sandbox_error(msg).or(issue);
            }
            "turn/completed" if params["turn"]["id"] == turn => {
                open.clear();
                if let Some(input) = inbox {
                    if let Some(id) = in_flight {
                        // The terminal notification can precede the reply to
                        // turn/steer. A rejection leaves the answer valid.
                        // Never verify a stale answer on a late or lost ACK.
                        let reply =
                            timeout(Duration::from_secs(2), response(&mut server, serial, None))
                                .await
                                .context("Codex completed without confirming the live update")??;
                        let accepted = receipt(&reply, turn)?;
                        input.settle(id, accepted).await?;
                        ensure!(
                            !accepted,
                            "Codex accepted the update after its final answer. Inspect the conversation before retrying."
                        );
                    }
                    input.close().await?;
                }
                if let Some(reason) = issue {
                    bail!(reason);
                }
                let data = &params["turn"];
                if data["status"] != "completed"
                    && usage_limited(
                        data["error"]["message"].as_str().unwrap_or_default(),
                        &data["error"],
                    )
                {
                    return Err(progress.limited("codex"));
                }
                ensure!(
                    data["status"] == "completed",
                    "Codex failed. {}",
                    error_hint(data["error"]["message"].as_str().unwrap_or_default()).unwrap_or(
                        "Check the installed model, local Codex login and sandbox support."
                    )
                );
                break;
            }
            _ => {}
        }
    }
    ensure!(
        !answer.trim().is_empty(),
        "Codex completed without an answer"
    );
    server.finish().await?;
    for used in helpers.into_values() {
        telemetry.after(used);
    }
    Ok(Reply {
        review_read,
        answer,
        telemetry,
        session,
        compacted,
    })
}
const COMMAND_APPROVAL: &str = "item/commandExecution/requestApproval";
const FILE_APPROVAL: &str = "item/fileChange/requestApproval";

fn valid_id(id: &str, limit: usize) -> bool {
    id.len() <= limit && !id.trim().is_empty() && !id.chars().any(char::is_control)
}

fn request_id(frame: &Value) -> Option<&Value> {
    frame
        .get("id")
        .filter(|id| id.is_i64() || id.as_str().is_some_and(|s| valid_id(s, 128)))
}

// A model may still return a final answer after every command was rejected by
// the host sandbox. Never treat that as a completed investigation or build.
fn sandbox_error(message: &str) -> Option<&'static str> {
    if message.contains("app-server socket directory must be a user-owned directory") {
        Some(
            "Codex requires a private app-server socket directory (mode 0700). Run the host outside nested Codex sandboxes.",
        )
    } else if message.contains("error building bubblewrap command")
        || message.contains("failed to initialize sandbox")
        || message.contains("bwrap: Creating new namespace failed")
    {
        Some(
            "Codex could not start its command sandbox. Check Bubblewrap and Linux user namespace support.",
        )
    } else {
        None
    }
}

/// Codex marks a usage limit with `codexErrorInfo`; older builds only say so
/// in the message.
fn usage_limited(message: &str, info: &Value) -> bool {
    let code = info["codexErrorInfo"]
        .as_str()
        .or_else(|| {
            info["codexErrorInfo"]
                .as_object()
                .and_then(|o| o.keys().next().map(String::as_str))
        })
        .unwrap_or_default();
    matches!(code, "usageLimitExceeded" | "UsageLimitExceeded")
        || error_hint(message) == Some(USAGE)
}

const USAGE: &str = "Codex reported a usage or rate limit.";

fn error_hint(message: &str) -> Option<&'static str> {
    let message = message.to_ascii_lowercase();
    if ["login", "unauthorized", "401", "authentication"]
        .iter()
        .any(|key| message.contains(key))
    {
        Some("Sign in with codex login under the runtime account.")
    } else if ["usage limit", "rate limit", "429"]
        .iter()
        .any(|key| message.contains(key))
    {
        Some(USAGE)
    } else if message.contains("model") && message.contains("supported") {
        Some("Check the model and effort settings for this Codex account.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Codex 0.178 catalog models are code_mode_only. A disabled host made
    // every tool fail, including the guide, helper and review tools.
    #[test]
    fn tools_stay_reachable_and_delegation_closes_when_off() {
        for (questions, delegation) in [(false, false), (true, false), (false, true), (true, true)]
        {
            let launch = settings(questions, delegation, Policy::ReadOnly);
            let mut cmd = Command::new("codex");
            cmd.args(&launch);
            inspection::restrict(&mut cmd);
            let args: Vec<_> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_str().unwrap().to_owned())
                .collect();
            assert!(args.iter().any(|a| a == "features.code_mode_host=true"));
            assert!(!args.iter().any(|a| a == "features.code_mode_host=false"));
            assert_eq!(launch.contains(&"agents.enabled=false"), !delegation);
            assert_eq!(
                launch.contains(&"tools.experimental_request_user_input.enabled=false"),
                !questions
            );
        }
        let read = |host: Value, agents: Value| json!({"features":{"code_mode_host":host},"agents":{"enabled":agents}});
        posture(&read(json!(true), json!(false)), false).unwrap();
        posture(&read(json!(true), Value::Null), true).unwrap();
        assert!(posture(&read(json!(false), json!(false)), false).is_err());
        assert!(posture(&read(json!(true), Value::Null), false).is_err());
        assert!(posture(&read(json!(true), json!(true)), false).is_err());
    }

    // A review runs like editing work; only a Dependabot PR's has no shell.
    #[test]
    fn a_review_follows_the_command_mode_like_editing_work() {
        for (mode, policy) in [(Mode::Approve, Policy::Approve), (Mode::Full, Policy::Full)] {
            for kind in ["ask", "review", "build", "sprint"] {
                let mut job = crate::runner::test_job(kind, "codex", false);
                job.commands = mode;
                let policy = if (mode, kind) == (Mode::Approve, "ask") {
                    Policy::Ask
                } else {
                    policy
                };
                assert_eq!(Policy::of(&job), policy, "{kind}");
                job.bot_pr = true;
                let confined = if kind == "review" {
                    Policy::ReadOnly
                } else {
                    Policy::Repair
                };
                assert_eq!(Policy::of(&job), confined, "{kind}");
            }
        }
    }

    // The prompt is withheld unless Codex confirms what the mode asked for.
    #[test]
    fn each_mode_needs_its_own_confirmed_sandbox_and_approvals() {
        let cwd = Path::new("/work");
        let approve = json!({"cwd":"/work","approvalPolicy":"on-request","approvalsReviewer":"auto_review",
            "sandbox":{"type":"workspaceWrite","excludeSlashTmp":true,"writableRoots":[],"networkAccess":true}});
        let full =
            json!({"cwd":"/work","approvalPolicy":"never","sandbox":{"type":"dangerFullAccess"}});
        let read = json!({"cwd":"/work","approvalPolicy":"never","sandbox":{"type":"readOnly","networkAccess":false}});
        sandbox(&approve, cwd, Policy::Approve, None).unwrap();
        sandbox(&full, cwd, Policy::Full, None).unwrap();
        sandbox(&read, cwd, Policy::ReadOnly, None).unwrap();
        // A repair edits its checkout and never asks.
        let mut repair = approve.clone();
        repair["approvalPolicy"] = json!("never");
        repair["approvalsReviewer"] = Value::Null;
        repair["sandbox"]["networkAccess"] = json!(false);
        sandbox(&repair, cwd, Policy::Repair, None).unwrap();
        for (response, policy) in [
            (&repair, Policy::Approve),
            (&repair, Policy::ReadOnly),
            (&approve, Policy::Repair),
            (&full, Policy::Repair),
            (&read, Policy::Repair),
            (&approve, Policy::Full),
            (&approve, Policy::ReadOnly),
            (&full, Policy::Approve),
            (&full, Policy::ReadOnly),
            (&read, Policy::Approve),
            (&read, Policy::Full),
        ] {
            assert!(sandbox(response, cwd, policy, None).is_err(), "{policy:?}");
        }
        // An Ask runs under the profile it asked for, and no other.
        let mut ask = approve.clone();
        ask["sandbox"] = json!({"type":"readOnly","networkAccess":true});
        ask["activePermissionProfile"] = json!({"id":"subfloor_1","extends":null});
        sandbox(&ask, cwd, Policy::Ask, Some("subfloor_1")).unwrap();
        for profile in [None, Some("subfloor_2")] {
            assert!(sandbox(&ask, cwd, Policy::Ask, profile).is_err());
        }
        for (path, value) in [
            ("/sandbox/type", json!("dangerFullAccess")),
            ("/activePermissionProfile/extends", json!(":workspace")),
            ("/activePermissionProfile", Value::Null),
        ] {
            let mut weaker = ask.clone();
            *weaker.pointer_mut(path).unwrap() = value;
            assert!(sandbox(&weaker, cwd, Policy::Ask, Some("subfloor_1")).is_err());
        }
        let mut user = approve.clone();
        user["approvalsReviewer"] = json!("user");
        sandbox(&user, cwd, Policy::Approve, None).unwrap();
        for (path, value) in [
            ("/approvalPolicy", json!("never")),
            ("/approvalsReviewer", Value::Null),
            ("/sandbox/networkAccess", json!(false)),
            ("/sandbox/writableRoots", json!(["/"])),
            ("/cwd", json!("/elsewhere")),
        ] {
            let mut weaker = approve.clone();
            *weaker.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = value;
            assert!(
                sandbox(&weaker, cwd, Policy::Approve, None).is_err(),
                "{path}"
            );
        }
        let launch = settings(false, false, Policy::Approve);
        assert!(launch.contains(&"approval_policy=\"on-request\""));
        assert!(settings(false, false, Policy::Full).contains(&"approval_policy=\"never\""));
    }

    /// A closing turn has the chat's tools and may neither write nor ask.
    #[test]
    fn a_closing_turn_only_reads() {
        let launch = settings(true, true, Policy::Closing);
        assert!(launch.contains(&"approval_policy=\"never\""));
        assert!(launch.contains(&"web_search=\"live\""));
        assert!(launch.contains(&"sandbox_workspace_write.network_access=false"));
        let cwd = Path::new("/work");
        let confirmed = json!({"approvalPolicy":"never","cwd":"/work",
            "sandbox":{"type":"readOnly","networkAccess":false}});
        sandbox(&confirmed, cwd, Policy::Closing, None).unwrap();
        for (path, value) in [
            ("/approvalPolicy", json!("on-request")),
            ("/sandbox/type", json!("workspaceWrite")),
            ("/sandbox/type", json!("dangerFullAccess")),
        ] {
            let mut weaker = confirmed.clone();
            *weaker.pointer_mut(path).unwrap() = value;
            assert!(sandbox(&weaker, cwd, Policy::Closing, None).is_err());
        }
    }
}
