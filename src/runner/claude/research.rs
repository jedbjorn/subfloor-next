//! Claude Code as the research agent: no checkout (an empty read-only
//! working directory), no file tools, shell, delegation or questions, no
//! session persistence and a turn cap. Every tool call goes through the
//! host's permission callback (`can_use_tool` over stdio).
//!
//! Native: `--tools "WebSearch,WebFetch"`, run only inside the research
//! sandbox, where the CLI's API traffic and WebFetch leave through the
//! run's egress lease. The host answers each permission request after
//! checking it for vault values and against the budget, counts searches and
//! page reads from those requests, and records queries, URLs and results.
//! Past the budget it denies with a fixed sentence so the model still writes
//! its report. WebFetch is never enabled outside the sandbox: unsandboxed it
//! can reach loopback.
//!
//! Claude Code 2.1.353 runs WebFetch on its built-in list of documentation
//! hosts (www.postgresql.org, docs.python.org, doc.rust-lang.org, …) without
//! a permission request, even in manual mode. A tool-wide `ask` rule in
//! `--settings` restores the request for every call. Should a native web
//! call still arrive without one, its stream `tool_use` and result are
//! counted, checked and recorded instead (`Calls`), once.
//!
//! Client: `--tools ""` and the daemon's `web_search`/`web_fetch` as an SDK
//! MCP server named `research`, answered over the same control channel by
//! `mcp::handle` with the client's key. The CLI has no web tool of its own,
//! so it runs on the host without the network sandbox.
//!
//! In both that server also has `source`, which lists what the report cites.
//!
//! The CLI reports its tools only after the first message, so the `init`
//! check comes after the prompt is sent; any tool request before it, or any
//! tool outside the posture, stops the run. The CLI echoes every
//! `control_response` the host sends; those echoes are ignored.
use super::{super::process, LIMITED, REQUIRED, failure, fault_fields, sdk};
use crate::{
    models::Telemetry,
    research::{
        child::{Child, Posture, SOURCE, Verdict},
        egress, sandbox, web,
    },
    runner::{Job, Progress, Reply, opencode, session_id},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Options research needs beyond those of ordinary runs, as `--help` lists
/// them (`--max-turns` is accepted but not listed).
const OPTIONS: &[&str] = &[
    "--permission-prompt-tool",
    "--no-session-persistence",
    "--mcp-config",
];
const SETTINGS: &str = r#"{"disableAllHooks":true,"autoMemoryEnabled":false}"#;
/// Native: an `ask` rule for both web tools, so pre-approved hosts still
/// raise a permission request.
const NATIVE_SETTINGS: &str = r#"{"disableAllHooks":true,"autoMemoryEnabled":false,"permissions":{"ask":["WebSearch","WebFetch"]}}"#;
const NATIVE_TOOLS: [&str; 2] = ["WebSearch", "WebFetch"];
/// The daemon's tools as an SDK MCP server (`sdk`).
const SDK_SERVER: &str = "research";
/// What the CLI puts before the name of a tool of that server.
const PREFIX: &str = "mcp__research__";
const MAX_PENDING: usize = 2000;

/// The CLI arguments of a research run, after the executable.
pub(super) fn arguments(
    native: bool,
    turns: u64,
    model: Option<&str>,
    effort: Option<&str>,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "--print",
        "--verbose",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--replay-user-messages",
        "--restricted",
        "--safe-mode",
        "--disable-slash-commands",
        "--strict-mcp-config",
        "--no-chrome",
        "--settings",
        if native { NATIVE_SETTINGS } else { SETTINGS },
        "--tools",
    ]
    .map(String::from)
    .to_vec();
    args.extend([
        if native {
            NATIVE_TOOLS.join(",")
        } else {
            String::new()
        },
        "--mcp-config".into(),
        sdk::config(SDK_SERVER),
    ]);
    args.extend(
        [
            "--permission-mode",
            "manual",
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
            "--no-session-persistence",
            "--max-turns",
        ]
        .map(String::from),
    );
    args.push(turns.to_string());
    if let Some(model) = model {
        args.push(format!("--model={model}"));
    }
    if let Some(effort) = effort {
        args.push(format!("--effort={effort}"));
    }
    args
}

/// The tools of a run: the daemon's, and in native mode the CLI's own for the web.
fn tools(child: &Child) -> Vec<String> {
    let native = child.native_mode().then_some(NATIVE_TOOLS);
    let mut tools: Vec<_> = native.iter().flatten().map(|t| (*t).to_owned()).collect();
    tools.extend(child.names().iter().map(|name| format!("{PREFIX}{name}")));
    tools
}

/// The `init` frame must show exactly the research posture: the expected
/// working directory, manual permissions, no extra directories, the one SDK
/// server and exactly the run's tools.
pub(super) fn confirm_init(event: &Value, tools: &[String], cwd: &str) -> bool {
    event["cwd"] == cwd
        && event["permissionMode"] == "default"
        && event["additional_directories"] == json!([])
        && event["mcp_servers"] == sdk::listed(SDK_SERVER)
        && event["tools"].as_array().is_some_and(|listed| {
            listed.len() == tools.len() && tools.iter().all(|t| listed.iter().any(|v| v == t))
        })
}

/// An allowed native call awaiting its result.
#[derive(Debug)]
struct Pending {
    read: bool,
    call: Option<usize>,
    target: String,
}

/// A native web tool use the stream showed, until its result.
#[derive(Debug)]
struct Use {
    tool: String,
    input: Value,
}

/// Native web calls between their `tool_use` and their result: those
/// allowed through a permission request, the ids that had a request, and
/// every web tool use the stream showed. A result for a use that had no
/// request is counted from the stream instead, so each call counts once.
#[derive(Debug, Default)]
struct Calls {
    pending: HashMap<String, Pending>,
    asked: HashSet<String>,
    used: HashMap<String, Use>,
}

impl Calls {
    /// A web `tool_use` block of an assistant frame.
    fn used(&mut self, part: &Value) -> Result<()> {
        let (Some(id), Some(tool)) = (part["id"].as_str(), part["name"].as_str()) else {
            return Ok(());
        };
        ensure!(
            self.used.len() < MAX_PENDING,
            "Too many research tool requests"
        );
        let input = part["input"].clone();
        self.used.insert(
            id.to_owned(),
            Use {
                tool: tool.to_owned(),
                input,
            },
        );
        Ok(())
    }

    /// A permission request: the id of the tool use it is for. Without
    /// `tool_use_id`, an unasked use with the same tool and input.
    fn asked(&mut self, request: &Value) -> Result<Option<String>> {
        let id = match request["tool_use_id"].as_str() {
            Some(id) => Some(id.to_owned()),
            None => self
                .used
                .iter()
                .find(|(id, u)| {
                    !self.asked.contains(*id)
                        && request["tool_name"] == u.tool.as_str()
                        && request["input"] == u.input
                })
                .map(|(id, _)| id.clone()),
        };
        if let Some(id) = &id {
            ensure!(
                self.asked.len() < MAX_PENDING,
                "Too many research tool requests"
            );
            self.asked.insert(id.clone());
        }
        Ok(id)
    }

    /// The tool results of a user frame: what allowed calls returned, and
    /// calls made without a request, counted and checked now.
    fn results(&mut self, child: &Child, event: &Value) -> Result<()> {
        let result = &event["tool_use_result"];
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            let Some(id) = part["tool_use_id"].as_str() else {
                continue;
            };
            let used = self.used.remove(id);
            let asked = self.asked.remove(id);
            let ok = part["is_error"] != true;
            if let Some(watch) = self.pending.remove(id) {
                if ok {
                    let found = returned(result, watch.read, &watch.target);
                    child.returned(watch.call, &found, watch.read);
                }
                continue;
            }
            // Denied, or not a native web call.
            let Some(call) = used.filter(|_| !asked) else {
                continue;
            };
            let read = call.tool == NATIVE_TOOLS[1];
            let target = call.input[if read { "url" } else { "query" }]
                .as_str()
                .unwrap_or_default();
            let results = if ok {
                returned(result, read, target)
            } else {
                Vec::new()
            };
            child.unasked(&call.tool, target, read, &call.input.to_string(), &results)?;
        }
        Ok(())
    }
}

/// The host's answer to one `can_use_tool` request, and what to watch for.
fn decide(child: &Child, native: bool, request: &Value) -> Result<(Value, Option<Pending>)> {
    let tool = request["tool_name"].as_str().unwrap_or_default();
    let input = &request["input"];
    let allow = || json!({"behavior":"allow","updatedInput":input});
    let deny = |message: &str| json!({"behavior":"deny","message":message});
    if !native || tool.starts_with(PREFIX) {
        // The daemon tools check vault values and the budget themselves.
        ensure!(
            tools(child).iter().any(|t| t == tool) && request["mcp_server"]["name"] == "research",
            Posture
        );
        return Ok((allow(), None));
    }
    let (read, field) = match tool {
        "WebSearch" => (false, "query"),
        "WebFetch" => (true, "url"),
        _ => bail!(Posture),
    };
    let Some(target) = input[field].as_str().filter(|s| !s.trim().is_empty()) else {
        return Ok((deny(web::BAD_ARGS), None));
    };
    Ok(
        match child.permit(tool, target, read, &input.to_string())? {
            Verdict::Allow(call) => (
                allow(),
                Some(Pending {
                    read,
                    call,
                    target: target.to_owned(),
                }),
            ),
            Verdict::Deny(message) => (deny(message), None),
        },
    )
}

/// Search results as Claude Code 2.1.353 reports them in `tool_use_result`:
/// `{query, results: [{tool_use_id, content: [{title, url}]}, "summary"]}`.
fn search_hits(result: &Value) -> Vec<(String, String)> {
    result["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["content"].as_array())
        .flatten()
        .filter_map(|hit| {
            let url = hit["url"].as_str()?;
            Some((
                hit["title"].as_str().unwrap_or_default().to_owned(),
                url.to_owned(),
            ))
        })
        .take(50)
        .collect()
}

/// The page a successful WebFetch read: `{bytes, code, codeText, result,
/// durationMs, url}`. Errors arrive as a string.
fn fetched(result: &Value, requested: &str) -> Option<String> {
    let code = result["code"].as_u64()?;
    (200..300).contains(&code).then(|| {
        result["url"]
            .as_str()
            .filter(|u| !u.is_empty())
            .unwrap_or(requested)
            .to_owned()
    })
}

/// What a successful call returned: the page read, or the search hits.
fn returned(result: &Value, read: bool, target: &str) -> Vec<(String, String)> {
    if read {
        fetched(result, target)
            .map(|url| vec![(String::new(), url)])
            .unwrap_or_default()
    } else {
        search_hits(result)
    }
}

/// The executable as a canonical path, looked up on PATH like the daemon's
/// ordinary Claude runs.
fn locate(program: &Path) -> Option<PathBuf> {
    let found = if program.is_absolute() {
        Some(program.to_owned())
    } else if program.components().count() == 1 {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(program))
                .find(|p| p.is_file())
        })
    } else {
        None
    };
    let path = found?.canonicalize().ok()?;
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .then_some(path)
}

/// Where the CLI keeps its sign-in, bound read-write at the same paths:
/// `HOME` inside, the binds, and `CLAUDE_CONFIG_DIR` when one is used. A
/// member profile or `CLAUDE_CONFIG_DIR` holds everything in one directory;
/// otherwise the CLI uses `~/.claude` and `~/.claude.json`. Nothing here
/// opens those files.
fn sign_in(profile: Option<&Path>) -> Option<(String, Vec<sandbox::Bind>, Option<PathBuf>)> {
    let config = match profile {
        Some(home) => Some(home.join(".claude")),
        None => std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    };
    if let Some(dir) = config {
        let ok = dir.is_absolute() && dir.is_dir() && dir.components().count() > 2;
        return ok.then(|| {
            let bind = sandbox::Bind {
                path: dir.clone(),
                write: true,
            };
            ("/home/agent".to_owned(), vec![bind], Some(dir))
        });
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let dir = home.join(".claude");
    if !home.is_absolute() || home.components().count() < 2 || !dir.is_dir() {
        return None;
    }
    let mut binds = vec![sandbox::Bind {
        path: dir,
        write: true,
    }];
    let state = home.join(".claude.json");
    if state.is_file() {
        binds.push(sandbox::Bind {
            path: state,
            write: true,
        });
    }
    Some((home.to_str()?.to_owned(), binds, None))
}

use sdk::{respond, unsupported};

/// The answer to one `can_use_tool` request, noting the tool use it is for
/// and, when allowed, its result to watch for.
fn permission(child: &Child, native: bool, calls: &mut Calls, request: &Value) -> Result<Value> {
    let (body, watch) = decide(child, native, request)?;
    let tool_use = if native { calls.asked(request)? } else { None };
    if let (Some(watch), Some(tool_use)) = (watch, tool_use) {
        ensure!(
            calls.pending.len() < MAX_PENDING,
            "Too many research tool requests"
        );
        calls.pending.insert(tool_use, watch);
    }
    Ok(body)
}

/// Answer one control request from the CLI.
async fn control(
    server: &mut process::Interactive,
    child: &Child,
    native: bool,
    confirmed: bool,
    event: &Value,
    calls: &mut Calls,
    progress: &Progress,
) -> Result<()> {
    let id = &event["request_id"];
    let request = &event["request"];
    let reply = match request["subtype"].as_str() {
        Some("can_use_tool") => {
            // No tool before the CLI has confirmed the posture.
            ensure!(confirmed, Posture);
            let body = permission(child, native, calls, request)?;
            if body["behavior"] == "allow" {
                let tool = request["tool_name"].as_str().unwrap_or_default();
                progress.note(match tool.strip_prefix(PREFIX).unwrap_or(tool) {
                    SOURCE => "Listing its sources",
                    "WebFetch" | web::WEB_FETCH => "Reading a web page",
                    "WebSearch" | web::WEB_SEARCH => "Searching the web",
                    _ => "Looking closer",
                });
            }
            respond(id, body)
        }
        Some("mcp_message") if request["server_name"] == SDK_SERVER => {
            sdk::mcp_reply(id, child.mcp(request["message"].clone()).await)
        }
        _ => unsupported(id),
    };
    server.send(&reply).await
}

/// Control requests before the posture is confirmed.
struct Handshake<'a> {
    child: &'a Child,
    native: bool,
    calls: &'a mut Calls,
    progress: &'a Progress,
}

impl sdk::Controls for Handshake<'_> {
    async fn control(&mut self, server: &mut process::Interactive, event: &Value) -> Result<()> {
        let Self {
            child,
            native,
            calls,
            progress,
        } = self;
        control(server, child, *native, false, event, calls, progress).await
    }
}

pub(super) async fn invoke(
    job: &Job,
    child: &Child,
    cwd: &Path,
    progress: &Progress,
) -> Result<Reply> {
    ensure!(
        job.session.is_none()
            && job.inbox.is_none()
            && job.background.is_none()
            && job.mixed.is_none()
            && job.remote.is_none()
            && !job.bot_pr,
        "Invalid research permissions"
    );
    let native = child.native_mode();
    let runtime = process::scratch()?;
    let scratch = process::scratch()?;
    let host = || {
        let mut cmd = process::harness(
            &job.claude,
            cwd,
            "CLAUDE_CONFIG_DIR",
            job.profile.as_deref(),
            None,
            None,
        )?;
        cmd.env("XDG_RUNTIME_DIR", runtime.path())
            .env("TMPDIR", scratch.path())
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        Ok::<_, anyhow::Error>(cmd)
    };
    let help = process::output(host()?.arg("--help"), 65536)
        .await
        .context("Cannot start Claude Code. Check the installation and SF_CLAUDE")?;
    for option in REQUIRED.iter().chain(OPTIONS) {
        ensure!(
            help.contains(option),
            "Update Claude Code to a version with {option} support"
        );
    }
    let args = arguments(
        native,
        child.turns(),
        job.model.as_deref(),
        job.effort.as_deref(),
    );
    let (mut cmd, expected) = if native {
        // Never without the sandbox: unsandboxed WebFetch reaches loopback.
        ensure!(sandbox::available().await, Posture);
        let token = child.egress_token().ok_or(Posture)?;
        let program = locate(&job.claude).ok_or(Posture)?;
        let (home, binds, config) = sign_in(job.profile.as_deref()).ok_or(Posture)?;
        let forwarder = opencode::forwarder().ok_or(Posture)?;
        let socket = egress::socket().ok_or(Posture)?;
        let launch = sandbox::Sandbox {
            forwarder: &forwarder,
            egress: socket,
            program: &program,
            workspace: cwd,
            scratch: runtime.path(),
            home: &home,
            binds: &binds,
        };
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = launch.command(&refs, &token)?;
        cmd.env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        if let Some(dir) = config {
            cmd.env("CLAUDE_CONFIG_DIR", dir);
        }
        (cmd, sandbox::WORKSPACE.to_owned())
    } else {
        let mut cmd = host()?;
        cmd.args(&args);
        let cwd = cwd
            .to_str()
            .context("Invalid research directory")?
            .to_owned();
        (cmd, cwd)
    };
    progress.note(if native {
        "Claude Code started for research in the web sandbox"
    } else {
        "Claude Code started for research with the configured search client"
    });
    let mut server =
        process::Interactive::spawn(&mut cmd).context("Cannot start Claude Code for research")?;
    if child.at_desk() {
        server.discreet();
    }
    let mut calls = Calls::default();
    // The CLI connects the SDK server before it answers initialize.
    let mut early = Handshake {
        child,
        native,
        calls: &mut calls,
        progress,
    };
    sdk::initialize(&mut server, Some(SDK_SERVER), &mut early, || Posture.into()).await?;
    let message = Uuid::new_v4();
    server
        .send(
            &json!({"type":"user","uuid":message,"session_id":"","parent_tool_use_id":null,
            "message":{"role":"user","content":job.prompt}}),
        )
        .await?;
    progress.stage("Researching");
    let allowed = tools(child);
    let mut session = None;
    let mut fault = Value::Null;
    loop {
        let event = server.recv().await?;
        match event["type"].as_str() {
            Some("control_request") => {
                let confirmed = session.is_some();
                control(
                    &mut server,
                    child,
                    native,
                    confirmed,
                    &event,
                    &mut calls,
                    progress,
                )
                .await?;
            }
            // Echoes of the host's own responses, and cancellations of
            // requests already answered.
            Some("control_response" | "control_cancel_request") => {}
            Some("system") if event["subtype"] == "init" => {
                ensure!(confirm_init(&event, &allowed, &expected), Posture);
                session = Some(session_id(&event["session_id"], None)?);
            }
            Some("rate_limit_event") => {
                progress.limits(crate::models::reserve::claude(&event));
            }
            Some("assistant") if event["error"].is_null() => {
                fault = Value::Null;
                for part in event["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] == "tool_use" {
                        let name = part["name"].as_str().unwrap_or_default();
                        ensure!(allowed.iter().any(|t| t == name), Posture);
                        if NATIVE_TOOLS.contains(&name) {
                            calls.used(part)?;
                        }
                    }
                }
            }
            Some("assistant") => fault = fault_fields(&event),
            Some("user") if event["isReplay"] != true => calls.results(child, &event)?,
            Some("result") => {
                ensure!(session.is_some(), Posture);
                if event["subtype"] != "success" || event["is_error"] != false {
                    let _ = server.close().await;
                    let reason = failure(&fault, &event, job.model.as_deref());
                    if reason == LIMITED {
                        return Err(progress.limited("claude"));
                    }
                    bail!(reason);
                }
                let clean = server.finish().await;
                let answer = event["result"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .context("Claude Code completed without a final answer")?;
                let mut telemetry = Telemetry::default();
                telemetry.observe_claude(&event, None, None);
                return Ok(Reply {
                    answer: answer.to_owned(),
                    telemetry,
                    session: session.expect("confirmed session"),
                    clean,
                    ..Reply::default()
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::research::web::Limits;

    fn init(native: bool) -> Value {
        if native {
            json!({"type":"system","subtype":"init","cwd":"/workspace","session_id":Uuid::new_v4(),
                "tools":["WebFetch","WebSearch","mcp__research__source"],
                "mcp_servers":[{"name":"research","status":"connected","source":"sdk"}],"permissionMode":"default",
                "additional_directories":[],"agents":["claude","Explore","general-purpose","Plan"]})
        } else {
            json!({"type":"system","subtype":"init","cwd":"/scratch/work-1","session_id":Uuid::new_v4(),
                "tools":["mcp__research__web_fetch","mcp__research__web_search","mcp__research__source"],
                "mcp_servers":[{"name":"research","status":"connected","source":"sdk"}],
                "permissionMode":"default","additional_directories":[]})
        }
    }

    fn client() -> Child {
        let run = web::Run::new(None, Default::default()).unwrap();
        Child::client(run, Default::default())
    }

    #[test]
    fn a_desk_gives_exactly_its_own_tools() {
        let child = Child::desk(crate::audit::tools::desk_for_tests());
        let allowed = tools(&child);
        assert_eq!(
            allowed,
            [
                "mcp__research__look",
                "mcp__research__search",
                "mcp__research__finding"
            ]
        );
        assert_eq!((child.turns(), child.native_mode()), (220, false));
        let args = arguments(false, child.turns(), None, Some("medium"));
        let after = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
        assert_eq!(
            (after("--tools").as_str(), after("--max-turns").as_str()),
            ("", "220")
        );
        let mut event = init(false);
        event["tools"] = json!(allowed);
        assert!(confirm_init(&event, &allowed, "/scratch/work-1"));
        for more in ["Bash", "Read", "WebFetch", "mcp__research__web_search"] {
            let mut event = event.clone();
            event["tools"].as_array_mut().unwrap().push(json!(more));
            assert!(!confirm_init(&event, &allowed, "/scratch/work-1"), "{more}");
        }
        for (tool, ok) in [
            ("mcp__research__look", true),
            ("mcp__research__search", true),
            ("mcp__research__finding", true),
            ("mcp__research__source", false),
            ("mcp__research__web_fetch", false),
            ("WebFetch", false),
            ("Read", false),
            ("Bash", false),
        ] {
            let request = json!({"subtype":"can_use_tool","tool_name":tool,
                "mcp_server":{"name":"research","source":"sdk"},"input":{}});
            assert_eq!(decide(&child, false, &request).is_ok(), ok, "{tool}");
        }
        // Research has none of them.
        for child in [Child::native(Limits::default()), client()] {
            assert!(tools(&child).iter().all(|t| !allowed.contains(t)));
        }
    }

    #[test]
    fn flags_close_everything_but_the_web_posture() {
        for native in [true, false] {
            let args = arguments(native, 200, Some("sonnet"), Some("low"));
            let tools = &args[args.iter().position(|a| a == "--tools").unwrap() + 1];
            for flag in [
                "--restricted",
                "--safe-mode",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--no-chrome",
                "--no-session-persistence",
                "--model=sonnet",
                "--effort=low",
            ] {
                assert!(args.iter().any(|a| a == flag), "{flag}");
            }
            let after = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
            assert_eq!(after("--permission-mode"), "manual");
            assert_eq!(after("--permission-prompt-tool"), "stdio");
            assert_eq!(after("--max-turns"), "200");
            assert!(!args.iter().any(|a| matches!(
                a.as_str(),
                "--resume" | "--continue" | "--dangerously-skip-permissions" | "--allowedTools"
            )));
            assert_eq!(tools, if native { "WebSearch,WebFetch" } else { "" });
            let config: Value = serde_json::from_str(after("--mcp-config")).unwrap();
            assert_eq!(
                config,
                json!({"mcpServers":{"research":{"type":"sdk","name":"research"}}})
            );
        }
        // An ordinary run never sees these options.
        assert!(!REQUIRED.contains(&"--mcp-config"));
    }

    #[test]
    fn init_must_show_exactly_the_research_posture() {
        let (own, client) = (tools(&Child::native(Limits::default())), tools(&client()));
        assert!(confirm_init(&init(true), &own, "/workspace"));
        assert!(confirm_init(&init(false), &client, "/scratch/work-1"));
        assert!(!confirm_init(&init(true), &client, "/workspace"));
        assert!(!confirm_init(&init(false), &own, "/scratch/work-1"));
        for native in [true, false] {
            let cwd = if native {
                "/workspace"
            } else {
                "/scratch/work-1"
            };
            for (field, value) in [
                ("cwd", json!("/home/someone/project")),
                ("permissionMode", json!("bypassPermissions")),
                ("additional_directories", json!(["/"])),
                ("tools", json!(["WebFetch", "WebSearch", "Bash"])),
                (
                    "tools",
                    json!(["WebFetch", "WebSearch", "mcp__research__source", "Bash"]),
                ),
                ("tools", json!(["WebSearch"])),
                (
                    "tools",
                    json!([
                        "mcp__research__web_search",
                        "mcp__research__web_fetch",
                        "Read"
                    ]),
                ),
                (
                    "mcp_servers",
                    json!([{"name":"research","status":"connected","source":"sdk"},
                    {"name":"other","status":"connected","source":"sdk"}]),
                ),
                (
                    "mcp_servers",
                    json!([{"name":"research","status":"failed","source":"sdk"}]),
                ),
            ] {
                let mut changed = init(native);
                changed[field] = value;
                let tools = if native { &own } else { &client };
                assert!(!confirm_init(&changed, tools, cwd), "{native} {field}");
            }
        }
    }

    #[test]
    fn permission_requests_follow_the_mode() {
        let child = Child::native_with(Limits {
            searches: 1,
            ..Limits::default()
        });
        let search = json!({"subtype":"can_use_tool","tool_name":"WebSearch","display_name":"WebSearch",
            "input":{"query":"rust release"},"tool_use_id":"toolu_1"});
        let (body, watch) = decide(&child, true, &search).unwrap();
        assert_eq!(
            body,
            json!({"behavior":"allow","updatedInput":{"query":"rust release"}})
        );
        assert!(watch.is_some_and(|w| !w.read && w.call == Some(0)));
        let (body, watch) = decide(&child, true, &search).unwrap();
        assert_eq!(body, json!({"behavior":"deny","message":web::BUDGET}));
        assert!(watch.is_none());
        let fetch = json!({"subtype":"can_use_tool","tool_name":"WebFetch",
            "input":{"url":"https://example.com/","prompt":"Title?"},"tool_use_id":"toolu_2"});
        let (body, watch) = decide(&child, true, &fetch).unwrap();
        assert_eq!(body["behavior"], "allow");
        assert!(watch.is_some_and(|w| w.read && w.target == "https://example.com/"));
        let empty = json!({"tool_name":"WebFetch","input":{"prompt":"x"}});
        assert_eq!(
            decide(&child, true, &empty).unwrap().0["message"],
            web::BAD_ARGS
        );
        for tool in ["Bash", "Read", "Agent", "mcp__research__web_search"] {
            let other = json!({"subtype":"can_use_tool","tool_name":tool,"input":{}});
            assert!(
                decide(&child, true, &other).unwrap_err().is::<Posture>(),
                "{tool}"
            );
        }
        let client = client();
        let source = json!({"subtype":"can_use_tool","tool_name":"mcp__research__source",
            "mcp_server":{"name":"research","source":"sdk"},"input":{"number":1}});
        for (run, native) in [(&child, true), (&client, false)] {
            let (body, watch) = decide(run, native, &source).unwrap();
            assert!(body["behavior"] == "allow" && watch.is_none());
        }
        let mcp = json!({"subtype":"can_use_tool","tool_name":"mcp__research__web_search",
            "mcp_server":{"name":"research","source":"sdk"},"input":{"query":"q"}});
        assert_eq!(decide(&client, false, &mcp).unwrap().0["behavior"], "allow");
        for (tool, server) in [
            ("WebSearch", "research"),
            ("mcp__research__web_search", "other"),
        ] {
            let mut other = mcp.clone();
            other["tool_name"] = json!(tool);
            other["mcp_server"]["name"] = json!(server);
            assert!(decide(&client, false, &other).is_err());
        }
    }

    #[test]
    fn native_settings_ask_for_every_web_call() {
        let settings = |native| {
            let args = arguments(native, 200, None, None);
            let at = args.iter().position(|a| a == "--settings").unwrap();
            serde_json::from_str::<Value>(&args[at + 1]).unwrap()
        };
        let native = settings(true);
        assert_eq!(
            native["permissions"],
            json!({"ask":["WebSearch","WebFetch"]})
        );
        assert_eq!(native["disableAllHooks"], true);
        assert!(settings(false)["permissions"].is_null());
    }

    /// One web call as the stream shows it: the assistant's `tool_use`,
    /// optionally a permission request (answered by the host), then the
    /// tool result. Returns the host's answer, if asked.
    fn call(
        child: &Child,
        calls: &mut Calls,
        id: &str,
        tool: &str,
        input: Value,
        ask: bool,
        output: Value,
    ) -> Result<Option<Value>> {
        let part = json!({"type":"tool_use","id":id,"name":tool,"input":input});
        calls.used(&part)?;
        let answer = if ask {
            let request = json!({"subtype":"can_use_tool","tool_name":tool,"input":input,
                "tool_use_id":id});
            Some(permission(child, true, calls, &request)?)
        } else {
            None
        };
        let denied = answer.as_ref().is_some_and(|a| a["behavior"] == "deny");
        let mut result = json!({"type":"tool_result","tool_use_id":id,"content":"…"});
        if denied {
            result["is_error"] = json!(true);
        }
        let output = if denied {
            json!("Error: denied")
        } else {
            output
        };
        let event = json!({"type":"user","message":{"role":"user","content":[result]},
            "tool_use_result":output});
        calls.results(child, &event)?;
        Ok(answer)
    }

    #[test]
    fn every_web_call_counts_once_asked_or_not() {
        let child = Child::native_with(Limits {
            searches: 1,
            fetches: 3,
            ..Limits::default()
        });
        let mut calls = Calls::default();
        let page =
            |url: &str| json!({"bytes":16892,"code":200,"codeText":"OK","result":"…","url":url});
        let rust = "https://www.rust-lang.org/";
        let pg = "https://www.postgresql.org/about/";
        // Asked and allowed.
        let fetch = json!({"url":rust,"prompt":"Title?"});
        let answer = call(
            &child,
            &mut calls,
            "toolu_1",
            "WebFetch",
            fetch,
            true,
            page(rust),
        );
        assert_eq!(answer.unwrap().unwrap()["behavior"], "allow");
        // A pre-approved host fetched without a request (Claude Code 2.1.353).
        let fetch = json!({"url":pg,"prompt":"Title?"});
        let answer = call(
            &child,
            &mut calls,
            "toolu_2",
            "WebFetch",
            fetch,
            false,
            page(pg),
        );
        assert!(answer.unwrap().is_none());
        // A search without a request.
        let hits = json!({"query":"postgres","results":[{"tool_use_id":"srvtoolu_1",
            "content":[{"title":"PostgreSQL","url":"https://www.postgresql.org/"}]},"Summary."]});
        let search = json!({"query":"postgres"});
        call(
            &child,
            &mut calls,
            "toolu_3",
            "WebSearch",
            search,
            false,
            hits,
        )
        .unwrap();
        // A request without tool_use_id matches the unasked use by input.
        let fetch = json!({"url":"https://example.com/","prompt":"Title?"});
        let part = json!({"type":"tool_use","id":"toolu_4","name":"WebFetch","input":fetch});
        calls.used(&part).unwrap();
        let request = json!({"subtype":"can_use_tool","tool_name":"WebFetch","input":fetch});
        assert_eq!(
            permission(&child, true, &mut calls, &request).unwrap()["behavior"],
            "allow"
        );
        let event = json!({"type":"user","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"toolu_4","content":"…"}]},
            "tool_use_result":page("https://example.com/")});
        calls.results(&child, &event).unwrap();
        // Asked past the budget: denied, recorded once, not counted.
        let fetch = json!({"url":"https://a.example/","prompt":"Title?"});
        let answer = call(
            &child,
            &mut calls,
            "toolu_5",
            "WebFetch",
            fetch,
            true,
            json!(null),
        );
        assert_eq!(answer.unwrap().unwrap()["message"], web::BUDGET);
        let s = child.summary();
        assert_eq!((s.searches, s.fetches), (1, 3));
        let audit: Vec<_> = s
            .calls
            .iter()
            .map(|c| (c.tool.as_str(), c.status.as_str()))
            .collect();
        assert_eq!(
            audit,
            [
                ("WebFetch", "ok"),
                ("WebFetch", "unasked"),
                ("WebSearch", "unasked"),
                ("WebFetch", "ok"),
                ("WebFetch", "budget")
            ]
        );
        let seen: Vec<_> = s.seen.iter().map(|x| (x.url.as_str(), x.read)).collect();
        assert_eq!(
            seen,
            [
                (rust, true),
                (pg, true),
                ("https://www.postgresql.org/", false),
                ("https://example.com/", true)
            ]
        );
        assert!(calls.used.is_empty() && calls.asked.is_empty() && calls.pending.is_empty());
        // An unasked call past the budget stops the run.
        let fetch = json!({"url":"https://b.example/","prompt":"Title?"});
        let over = call(
            &child,
            &mut calls,
            "toolu_6",
            "WebFetch",
            fetch,
            false,
            page("https://b.example/"),
        );
        assert!(over.unwrap_err().is::<crate::research::child::Budget>());
    }

    #[test]
    fn results_are_read_from_recorded_frames() {
        // Shapes from Claude Code 2.1.353 (spike fixture claude-c1).
        let search = json!({"query":"rust","results":[{"tool_use_id":"srvtoolu_1","content":[
            {"title":"Rust","url":"https://www.rust-lang.org/"},{"title":"Book","url":"https://doc.rust-lang.org/book/"}]},
            "Rust is a language."]});
        assert_eq!(
            search_hits(&search),
            [
                ("Rust".to_owned(), "https://www.rust-lang.org/".to_owned()),
                (
                    "Book".to_owned(),
                    "https://doc.rust-lang.org/book/".to_owned()
                )
            ]
        );
        let page = json!({"bytes":577,"code":200,"codeText":"OK","result":"Example Domain",
            "durationMs":847,"url":"https://example.com/"});
        assert_eq!(fetched(&page, "x").as_deref(), Some("https://example.com/"));
        assert_eq!(
            fetched(&json!("Error: proxy refused the connection"), "x"),
            None
        );
        assert_eq!(
            fetched(&json!({"code":302,"url":"https://a.example/"}), "x"),
            None
        );
    }
}
