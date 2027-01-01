//! Codex as the research agent. Its own posture, kept apart from the
//! ordinary restricted set: an ephemeral thread in an empty scratch
//! directory, a read-only permission profile with no filesystem root and
//! no network, no shell, delegation, questions, skills, hooks, MCP servers
//! or account instructions. Current Codex models call no tool at all
//! without code mode, so research enables `code_mode` and `code_mode_host`;
//! they add no network, shell or file access of their own.
//!
//! Native: `web_search="live"`. Searches and page opens run at OpenAI; the
//! host reads them from `webSearch` items. Client: `web_search="disabled"`
//! and the daemon's `web_search`/`web_fetch` as dynamic tools. In both the
//! daemon's `source` lists what the report cites.
//!
//! `config/read` and the `thread/start` receipt are checked against this
//! posture before the prompt is sent; any mismatch withholds it. A command,
//! file change, delegation or MCP call during the turn stops the run.
use super::{
    Interactive, Job, Progress, Reply, cli, decline, error_hint, inspection, process, request_id,
    rpc, sandbox, session_id, usage_limited, valid_id,
};
use crate::{
    models::Telemetry,
    research::{
        child::{Child, Posture, SOURCE},
        web,
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use tokio::process::Command;

/// Every override the research thread runs with, besides `web_search`.
const POSTURE: &[&str] = &[
    "approval_policy=\"never\"",
    "allow_login_shell=false",
    "sandbox_workspace_write.network_access=false",
    "sandbox_workspace_write.writable_roots=[]",
    "sandbox_workspace_write.exclude_slash_tmp=true",
    "sandbox_workspace_write.exclude_tmpdir_env_var=false",
    "features.code_mode=true",
    "features.code_mode_host=true",
    "features.shell_tool=false",
    "features.unified_exec=false",
    "features.shell_snapshot=false",
    "features.multi_agent=false",
    "features.multi_agent_v2=false",
    "features.default_mode_request_user_input=false",
    "features.request_permissions_tool=false",
    "features.hooks=false",
    "features.apps=false",
    "features.plugins=false",
    "features.remote_control=false",
    "features.remote_plugin=false",
    "features.memories=false",
    "features.view_image=false",
    "features.image_generation=false",
    "features.computer_use=false",
    "features.browser_use=false",
    "features.goals=false",
    // These models ignore the multi_agent flags and the request_user_input
    // feature flag, so close delegation and questions with their own switches.
    "agents.enabled=false",
    "tools.experimental_request_user_input.enabled=false",
    "project_doc_max_bytes=0",
    "notify=[]",
];

/// Features that must read back on, and those that must read back off
/// (or be absent from this CLI).
const ON: &[&str] = &["code_mode", "code_mode_host"];
const OFF: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "shell_snapshot",
    "multi_agent",
    "multi_agent_v2",
    "default_mode_request_user_input",
    "request_permissions_tool",
    "hooks",
    "apps",
    "plugins",
    "remote_control",
    "remote_plugin",
    "memories",
    "view_image",
    "image_generation",
    "computer_use",
    "browser_use",
    "goals",
];

fn web_search(native: bool) -> &'static str {
    if native { "live" } else { "disabled" }
}

pub(super) fn posture(cmd: &mut Command, native: bool) {
    for setting in POSTURE {
        cmd.args(["-c", setting]);
    }
    cmd.args(["-c", &format!("web_search=\"{}\"", web_search(native))]);
}

/// The effective configuration must match the posture exactly.
pub(super) fn confirm_config(config: &Value, native: bool) -> Result<()> {
    let features = &config["features"];
    let ok = config["web_search"] == web_search(native)
        && ON.iter().all(|f| features[*f] == true)
        && OFF
            .iter()
            .all(|f| features[*f] == false || features[*f].is_null())
        && config["sandbox_workspace_write"]["network_access"] != true
        && config["agents"]["enabled"] == false
        && config["mcp_servers"].is_object()
        && config["model_instructions_file"].is_null()
        && config["experimental_compact_prompt_file"].is_null();
    ensure!(ok, Posture);
    Ok(())
}

fn posture_error(e: anyhow::Error) -> anyhow::Error {
    if e.is::<Posture>() {
        e
    } else {
        e.context(Posture)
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
    let mut cmd = cli(job, cwd, None)?;
    cmd.env("XDG_RUNTIME_DIR", runtime.path())
        .env("TMPDIR", scratch.path())
        .args(["app-server", "--listen", "stdio://"]);
    posture(&mut cmd, native);
    inspection::plain(&mut cmd, cwd);
    progress.note(if native {
        "Codex started for research with its own web search"
    } else {
        "Codex started for research with the configured search client"
    });
    let mut server = Interactive::spawn(&mut cmd).context("Cannot start the Codex app-server")?;
    if child.at_desk() {
        server.discreet();
    }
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
        json!({"includeLayers":false,"cwd":cwd}),
    )
    .await?;
    confirm_config(&config["config"], native)?;
    // Config tables merge by key: name every configured server to turn it off.
    let mut disabled = serde_json::Map::new();
    for name in config["config"]["mcp_servers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
    {
        disabled.insert(name.clone(), json!({"enabled":false}));
    }
    let mut params = json!({"cwd":cwd,"approvalPolicy":"never","config":{"mcp_servers":disabled}});
    let mut unused = Vec::new();
    let profile =
        inspection::configure(&mut server, cwd, &mut params, "research", &mut unused).await?;
    ensure!(unused.is_empty(), Posture);
    if let Some(model) = &job.model {
        params["model"] = json!(model);
    }
    if let Some(effort) = &job.effort {
        params["config"]["model_reasoning_effort"] = json!(effort);
    }
    let tools = child.dynamic_tools();
    let offered: Vec<String> = tools
        .iter()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect();
    params["dynamicTools"] = Value::Array(tools);
    params["ephemeral"] = json!(true);
    let thread = rpc(&mut server, 3, "thread/start", params)
        .await
        .context("Codex could not start a research session.")?;
    inspection::confirm(&thread, &profile, None).map_err(posture_error)?;
    sandbox(&thread, cwd, super::Policy::ReadOnly, None).map_err(posture_error)?;
    let session = session_id(&thread["thread"]["id"], None)?;
    let telemetry = Telemetry::codex_session(&thread);
    let mut params = json!({"threadId":session,"input":[{"type":"text","text":job.prompt}]});
    if let Some(effort) = &job.effort {
        params["effort"] = json!(effort);
    }
    let started = rpc(&mut server, 4, "turn/start", params).await?;
    let turn = started["turn"]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Codex did not identify the active turn")?
        .to_owned();
    progress.stage("Researching");
    listen(server, child, progress, session, &turn, telemetry, &offered).await
}

async fn listen(
    mut server: Interactive,
    child: &Child,
    progress: &Progress,
    session: uuid::Uuid,
    turn: &str,
    mut telemetry: Telemetry,
    offered: &[String],
) -> Result<Reply> {
    let thread = session.to_string();
    let native = child.native_mode();
    let mut answer = String::new();
    let mut seen_calls = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut requests = 0usize;
    loop {
        let frame = server.recv().await?;
        let params = &frame["params"];
        if frame["method"] == "item/tool/call"
            && params["threadId"] == thread
            && params["turnId"] == turn
            && params["namespace"].is_null()
            && let Some(tool) = params["tool"]
                .as_str()
                .filter(|t| offered.iter().any(|o| o == t))
            && child.offers(tool)
            && let Some(key) = params["callId"].as_str().filter(|s| valid_id(s, 256))
            && let Some(id) = request_id(&frame).cloned()
        {
            requests += 1;
            ensure!(requests <= 2000, "Too many research tool requests");
            let fresh = seen_calls.insert(key.to_owned()) & seen_ids.insert(id.clone());
            let reply = if fresh {
                progress.note(match tool {
                    web::WEB_SEARCH => "Searching the web",
                    SOURCE => "Listing its sources",
                    web::WEB_FETCH => "Reading a web page",
                    _ => "Looking closer",
                });
                let result = child.call(tool, &params["arguments"]).await;
                crate::research::tool::Reply {
                    ok: !result.is_error,
                    text: result.text,
                    images: result.images,
                }
            } else {
                crate::research::tool::Reply {
                    ok: false,
                    text: "Duplicate tool request refused.".to_owned(),
                    images: Vec::new(),
                }
            };
            server
                .send(&json!({"id":id,"result":super::lead_reply(&reply)}))
                .await?;
            continue;
        }
        if decline(&mut server, &frame).await? {
            continue;
        }
        if frame["method"] == "account/rateLimits/updated" {
            progress.limits(crate::models::reserve::codex(params));
            continue;
        }
        if params["threadId"] != thread {
            continue;
        }
        if (params.get("turnId").is_some() || params.get("item").is_some())
            && params["turnId"] != turn
        {
            continue;
        }
        let item = &params["item"];
        match frame["method"].as_str().unwrap_or_default() {
            "item/started" if item["type"] == "webSearch" => progress.note("Searching the web"),
            "item/completed" => match item["type"].as_str() {
                Some("webSearch") => {
                    // Client mode turns native search off; one here means
                    // the CLI ignored the posture.
                    ensure!(native, Posture);
                    child.web_search_item(item)?;
                }
                Some(
                    "commandExecution"
                    | "fileChange"
                    | "collabAgentToolCall"
                    | "mcpToolCall"
                    | "imageGeneration",
                ) => return Err(Posture.into()),
                Some("agentMessage")
                    if item["phase"].is_null() || item["phase"] == "final_answer" =>
                {
                    let text = item["text"].as_str().unwrap_or_default();
                    answer = text.to_owned();
                }
                _ => {}
            },
            "thread/tokenUsage/updated" => telemetry.codex_request(&params["tokenUsage"]),
            "turn/completed" if params["turn"]["id"] == turn => {
                let data = &params["turn"];
                let message = data["error"]["message"].as_str().unwrap_or_default();
                if data["status"] != "completed" && usage_limited(message, &data["error"]) {
                    return Err(progress.limited("codex"));
                }
                ensure!(
                    data["status"] == "completed",
                    "Codex failed. {}",
                    error_hint(message)
                        .unwrap_or("Check the installed model and local Codex login.")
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
    let clean = server.finish().await;
    Ok(Reply {
        answer,
        telemetry,
        session,
        clean,
        ..Reply::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(native: bool) -> Value {
        // Shaped like Codex 0.178.0 `config/read` with the research posture.
        let mut features = serde_json::Map::new();
        for f in ON {
            features.insert((*f).into(), json!(true));
        }
        for f in OFF {
            features.insert((*f).into(), json!(false));
        }
        features.insert("tool_suggest".into(), json!(true));
        json!({"web_search": web_search(native), "tools": null, "features": features,
            "sandbox_workspace_write": {"writable_roots": [], "network_access": false},
            "agents": {"enabled": false},
            "mcp_servers": {}})
    }

    #[test]
    fn posture_reads_back_exactly() {
        for native in [true, false] {
            confirm_config(&recorded(native), native).unwrap();
            assert!(confirm_config(&recorded(native), !native).is_err());
            for (path, value) in [
                ("/features/code_mode", json!(false)),
                ("/features/code_mode_host", Value::Null),
                ("/features/shell_tool", json!(true)),
                ("/features/multi_agent", json!(true)),
                ("/features/browser_use", json!(true)),
                ("/sandbox_workspace_write/network_access", json!(true)),
                ("/mcp_servers", Value::Null),
                ("/web_search", json!("cached")),
            ] {
                let mut altered = recorded(native);
                *altered.pointer_mut(path).unwrap() = value;
                let e = confirm_config(&altered, native).unwrap_err();
                assert!(e.is::<Posture>(), "{path}");
            }
            let mut prompt_file = recorded(native);
            prompt_file["model_instructions_file"] = json!("/tmp/x");
            assert!(confirm_config(&prompt_file, native).is_err());
            // A feature this CLI no longer has counts as off.
            let mut older = recorded(native);
            older["features"].as_object_mut().unwrap().remove("goals");
            confirm_config(&older, native).unwrap();
        }
    }

    #[test]
    fn a_desk_gives_exactly_its_own_tools() {
        let child = Child::desk(crate::audit::tools::desk_for_tests());
        let tools = child.dynamic_tools();
        let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["look", "search", "finding"]);
        assert!(tools.iter().all(|t| t["type"] == "function"));
        // No web, shell or files: the posture of a search client.
        assert!(!child.native_mode());
        confirm_config(&recorded(false), child.native_mode()).unwrap();
        assert!(confirm_config(&recorded(true), child.native_mode()).is_err());
        for other in ["source", "web_search", "web_fetch", "shell"] {
            assert!(!child.offers(other), "{other}");
        }
    }

    #[test]
    fn overrides_set_code_mode_and_one_web_search_value() {
        for native in [true, false] {
            let mut cmd = Command::new("codex");
            posture(&mut cmd, native);
            let args: Vec<String> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let settings: Vec<&String> = args.iter().skip(1).step_by(2).collect();
            assert!(args.iter().step_by(2).all(|a| a == "-c"));
            let web: Vec<_> = settings
                .iter()
                .filter(|s| s.starts_with("web_search="))
                .collect();
            assert_eq!(web, [&&format!("web_search=\"{}\"", web_search(native))]);
            for f in ON {
                assert!(settings.contains(&&format!("features.{f}=true")), "{f}");
            }
            for f in OFF {
                assert!(settings.contains(&&format!("features.{f}=false")), "{f}");
            }
        }
    }
}
