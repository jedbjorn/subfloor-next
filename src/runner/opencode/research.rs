//! OpenCode as the research agent: no checkout (an empty read-only working
//! directory), no file tools, shell, delegation, questions or Code Mode, no
//! saved session. The provider key still reaches it only as a run token for
//! the key proxy on `127.0.0.1:4319`.
//!
//! Native: OpenCode's own `webfetch` and `websearch`, inside the research
//! sandbox, where the egress proxy on `127.0.0.1:4320` (the run's lease
//! token in the proxy URL) is the only way out. Search is pinned to Exa's
//! hosted service, the only search service the policy allows, so OpenCode
//! never shows a form or picks one at random. Both tools are `ask`: the host
//! answers each ACP permission request after checking the URL or query for
//! vault values, the URL against the public-address rules and the call
//! against the budget. OpenCode ends the prompt when a call is refused; the
//! host then sends the refusal sentence as the next prompt in the same
//! session, so the model can carry on or write its report.
//!
//! Client: OpenCode stays offline exactly like an ordinary run (no egress
//! port, no CA bundle), its web tools off, and the daemon's `web_search` and
//! `web_fetch` come from one MCP server declared in the generated config:
//! the key proxy's `/research/mcp` route, opened by a research lease for
//! this run only. Code Mode is off and `execute` is never allowed, so the
//! tools are plain tools. The prompt is withheld until OpenCode has read
//! that server's tool list through the lease.
//!
//! In both that server also has `source`, which lists what the report cites;
//! native, it is its only tool.
//!
//! Any tool outside the posture, an unexpected permission request or a
//! search-provider form stops the run as a posture failure.
use super::{
    acp, forward, offline,
    sandbox::{Files, QUIET, settings},
};
use crate::{
    models::Telemetry,
    research::{
        child::{Budget, Child, Posture, Verdict},
        egress, net,
        sandbox::{self, Extra, Mount},
        web,
    },
    runner::{Job, Progress, Reply, process},
    vault::{accounts::Account, proxy},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};
use uuid::Uuid;

/// OpenCode's own web tools, allowed in native mode only.
const NATIVE_TOOLS: [&str; 2] = ["webfetch", "websearch"];
/// OpenCode's stand-in for a call to a tool it does not have; it runs
/// nothing.
const INVALID_TOOL: &str = "invalid";
/// The one hosted search service native research may use.
const SEARCH_SERVICE: &str = "exa";
/// The research MCP server's name in the config (tool prefix `research_`).
const SERVER: &str = "research";

/// The daemon's tools as OpenCode names a config MCP server's tools.
fn offered(child: &Child) -> Vec<String> {
    let names = child.names();
    names.iter().map(|n| format!("{SERVER}_{n}")).collect()
}
/// Per-call limit for the daemon's tools: a long file, then the time another
/// model takes to describe its pictures.
const MCP_TIMEOUT_MS: u64 = 300_000;
/// Where the research token lives inside the sandbox; the config names it.
const TOKEN_ENV: &str = "SF_RESEARCH_TOKEN";
const CONFIG: &str = "/home/agent/.config/opencode/opencode.json";
const HOME: &str = "/home/agent";
/// Prompts after refusals, beyond the first, before the run is stopped.
const MAX_CONTINUE: u32 = 12;
const MAX_PENDING: usize = 2000;
const STOPPED: &str = "OpenCode could not complete the research. Check the key and model";

/// The generated research config: the selected provider and model through
/// the key proxy exactly as ordinary runs declare them, then the research
/// posture for native mode or the daemon's tools alone.
fn config(account: &Account, model: &str, child: &Child) -> Result<Value> {
    let mut cfg = settings(account, model, Files::Read, None)?;
    let rule = |action: &str, resource: &str, effect: &str| json!({"action":action,"resource":resource,"effect":effect});
    let mut permissions = vec![rule("*", "*", "deny")];
    let policies = cfg["policies"]
        .as_array_mut()
        .context("Choose an OpenCode provider/model")?;
    let websearch = if child.native_mode() {
        for tool in NATIVE_TOOLS {
            permissions.push(rule(tool, "*", "ask"));
        }
        policies.extend([
            rule("websearch.use", "*", "deny"),
            rule("websearch.use", SEARCH_SERVICE, "allow"),
        ]);
        json!({"provider": SEARCH_SERVICE})
    } else {
        for tool in ["webfetch", "websearch", "execute"] {
            permissions.push(rule(tool, "*", "deny"));
        }
        policies.push(rule("websearch.use", "*", "deny"));
        json!(false)
    };
    for tool in offered(child) {
        permissions.push(rule(&tool, "*", "allow"));
    }
    policies.extend([
        rule("mcp.use", "*", "deny"),
        rule("mcp.use", SERVER, "allow"),
    ]);
    cfg["websearch"] = websearch;
    cfg["mcp"] = json!({"servers": {SERVER: {
        "type": "remote",
        "url": format!("http://{}{}", proxy::AUTHORITY, proxy::RESEARCH_PATH),
        "headers": {"Authorization": format!("Bearer {{env:{TOKEN_ENV}}}")},
        "codemode": false,
        "timeout": {"execution": MCP_TIMEOUT_MS},
    }}});
    cfg["permissions"] = json!(permissions);
    Ok(cfg)
}

/// The config read back must hold exactly the research posture: no rule
/// allows or asks for anything but the run's own tools, search is pinned
/// (native) or off (client), and the only MCP server is the daemon's route
/// with Code Mode off.
fn confirm_config(cfg: &Value, child: &Child) -> bool {
    let Some(rules) = cfg["permissions"].as_array() else {
        return false;
    };
    let open: HashSet<(&str, &str)> = rules
        .iter()
        .filter(|r| r["effect"] != "deny")
        .filter_map(|r| Some((r["action"].as_str()?, r["effect"].as_str()?)))
        .collect();
    let first_denies_all = rules
        .first()
        .is_some_and(|r| r["action"] == "*" && r["resource"] == "*" && r["effect"] == "deny");
    let native = child.native_mode();
    let own = offered(child);
    let mut expected: HashSet<_> = own.iter().map(|t| (t.as_str(), "allow")).collect();
    if native {
        expected.extend(NATIVE_TOOLS.map(|t| (t, "ask")));
    }
    let mcp = &cfg["mcp"]["servers"];
    let search = if native {
        json!({"provider": SEARCH_SERVICE})
    } else {
        json!(false)
    };
    let posture = cfg["websearch"] == search
        && mcp.as_object().is_some_and(|m| m.len() == 1)
        && mcp[SERVER]["type"] == "remote"
        && mcp[SERVER]["codemode"] == false
        && mcp[SERVER]["url"] == format!("http://{}{}", proxy::AUTHORITY, proxy::RESEARCH_PATH);
    first_denies_all && open == expected && posture
}

/// The host's own check of a URL before OpenCode may fetch it: http or
/// https, no credentials, a public address or name, ports 80 and 443 (the
/// research test hook's loopback ports aside). Loopback is never proxied by
/// OpenCode, so this is where it is refused; the sandbox's forwarded ports
/// refuse requests without a token in any case.
fn screen(raw: &str) -> Result<(), &'static str> {
    let url = reqwest::Url::parse(raw).map_err(|_| web::BAD_URL)?;
    if !matches!(url.scheme(), "http" | "https") || raw.len() > 2048 {
        return Err(web::BAD_URL);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(web::CREDENTIALS);
    }
    let host = net::parse_host(url.host_str().ok_or(web::BAD_URL)?).map_err(|_| web::REFUSED)?;
    let port = url.port_or_known_default().ok_or(web::BAD_URL)?;
    let policy = net::policy();
    if let net::Host::Ip(ip) = host
        && !policy.literal(ip, port)
    {
        return Err(web::REFUSED);
    }
    if !policy.port_allowed(&host, port, &[80, 443]) {
        return Err(web::PORT);
    }
    Ok(())
}

/// Search results as OpenCode 2.6.3's Exa search returns them: one
/// `## [title](url)` heading per result.
fn search_hits(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("## [")?.trim_end().strip_suffix(')')?;
            let (title, url) = rest.rsplit_once("](")?;
            (url.starts_with("https://") || url.starts_with("http://"))
                .then(|| (title.to_owned(), url.to_owned()))
        })
        .take(50)
        .collect()
}

fn texts(update: &Value) -> String {
    update["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// An allowed native call awaiting its result.
struct Pending {
    read: bool,
    call: Option<usize>,
    target: String,
}

/// What the host saw and decided during the research session.
struct Session<'a> {
    child: &'a Child,
    native: bool,
    /// The daemon's tools by OpenCode's names.
    offered: Vec<String>,
    pending: HashMap<String, Pending>,
    /// Tool names by call id, from `tool_call`.
    names: HashMap<String, String>,
    /// Refusal sentences of the current prompt, sent as the next prompt.
    refused: Vec<&'static str>,
    message: Option<String>,
    text: String,
}

impl Session<'_> {
    /// One ACP `session/request_permission`: the answer to send.
    fn permission(&mut self, params: &Value, sid: &str, progress: &Progress) -> Result<Value> {
        ensure!(self.native && params["sessionId"] == sid, Posture);
        let call = &params["toolCall"];
        let (read, field) = match call["name"].as_str() {
            Some("webfetch") => (true, "url"),
            Some("websearch") => (false, "query"),
            _ => bail!(Posture),
        };
        let tool = NATIVE_TOOLS[usize::from(!read)];
        let option = |kind: &str| {
            params["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["kind"] == kind)
                .and_then(|o| o["optionId"].as_str())
                .map(str::to_owned)
        };
        let (Some(once), Some(reject)) = (option("allow_once"), option("reject_once")) else {
            bail!(Posture);
        };
        let id = call["toolCallId"].as_str().unwrap_or_default().to_owned();
        let input = &call["rawInput"];
        let verdict = match input[field].as_str().filter(|s| !s.trim().is_empty()) {
            None => Verdict::Deny(web::BAD_ARGS),
            Some(target) => match read.then(|| screen(target)).transpose() {
                Err(message) => {
                    self.child.refuse(tool, target, "refused");
                    Verdict::Deny(message)
                }
                Ok(_) => {
                    let verdict = self.child.permit(tool, target, read, &input.to_string())?;
                    if let Verdict::Allow(index) = verdict {
                        ensure!(
                            !id.is_empty() && self.pending.len() < MAX_PENDING,
                            "Too many research tool requests"
                        );
                        self.pending.insert(
                            id,
                            Pending {
                                read,
                                call: index,
                                target: target.to_owned(),
                            },
                        );
                    }
                    verdict
                }
            },
        };
        let chosen = match verdict {
            Verdict::Allow(_) => {
                progress.note(if read {
                    "Reading a web page"
                } else {
                    "Searching the web"
                });
                once
            }
            Verdict::Deny(message) => {
                if !self.refused.contains(&message) {
                    self.refused.push(message);
                }
                reject
            }
        };
        Ok(json!({"outcome":{"outcome":"selected","optionId":chosen}}))
    }

    /// One `session/update` for this session.
    fn update(&mut self, frame: &Value, sid: &str, model: &str) -> Result<()> {
        let params = &frame["params"];
        let update = &params["update"];
        if frame["method"] != "session/update" || params["sessionId"] != sid {
            return Ok(());
        }
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => acp::selected(&update["configOptions"], model)?,
            Some("tool_call") => {
                let name = update["name"].as_str().unwrap_or_default();
                ensure!(
                    name == INVALID_TOOL
                        || self.native && NATIVE_TOOLS.contains(&name)
                        || self.offered.iter().any(|t| t == name),
                    Posture
                );
                let id = update["toolCallId"].as_str().unwrap_or_default();
                ensure!(
                    self.names.len() < 4 * MAX_PENDING,
                    "Too many research tool calls"
                );
                self.names.insert(id.to_owned(), name.to_owned());
                self.text.clear();
            }
            Some("tool_call_update") => {
                let id = update["toolCallId"].as_str().unwrap_or_default();
                match update["status"].as_str() {
                    Some("completed") => {
                        if let Some(p) = self.pending.remove(id) {
                            let found = if p.read {
                                vec![(String::new(), p.target)]
                            } else {
                                search_hits(&texts(update))
                            };
                            self.child.returned(p.call, &found, p.read);
                        } else {
                            // Native web results only ever follow an allowed request.
                            let web = self
                                .names
                                .get(id)
                                .is_some_and(|t| NATIVE_TOOLS.contains(&t.as_str()));
                            ensure!(!(self.native && web), Posture);
                        }
                    }
                    Some("failed") => {
                        self.pending.remove(id);
                    }
                    _ => {}
                }
            }
            Some("agent_message_chunk") if update["content"]["type"] == "text" => {
                let text = update["content"]["text"]
                    .as_str()
                    .context("Invalid OpenCode message")?;
                if let Some(id) = update["messageId"].as_str()
                    && self.message.as_deref() != Some(id)
                {
                    self.text.clear();
                    self.message = Some(id.to_owned());
                }
                ensure!(
                    self.text.len() + text.len() <= crate::scheduler::memory::room(),
                    "OpenCode's answer is larger than the free memory allows"
                );
                self.text.push_str(text);
            }
            _ => {}
        }
        Ok(())
    }
}

/// Prompt, answer permission requests, and prompt again after refusals
/// until OpenCode ends a turn with its report.
async fn converse(
    cli: &mut process::Interactive,
    session: &mut Session<'_>,
    sid: &str,
    model: &str,
    host: &str,
    job: &Job,
    progress: &Progress,
) -> Result<(String, Value)> {
    let mut usage = Value::Null;
    let mut id = 4;
    let mut prompt = job.prompt.clone();
    let mut continued = 0;
    loop {
        acp::send(
            cli,
            id,
            "session/prompt",
            json!({"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}),
        )
        .await?;
        session.refused.clear();
        let response = loop {
            let frame = cli.recv().await?;
            if let (Some(method), Some(request)) = (frame["method"].as_str(), frame.get("id")) {
                match method {
                    "session/request_permission" => {
                        let answer = session.permission(&frame["params"], sid, progress)?;
                        cli.send(&json!({"jsonrpc":"2.0","id":request,"result":answer}))
                            .await?;
                    }
                    // A search-provider form despite the pinned service.
                    _ => bail!(Posture),
                }
                continue;
            }
            if acp::rate_limited(&frame, id) {
                return Err(progress.limited("opencode"));
            }
            let known = acp::provider_error(&frame, id, model, host);
            if let Some(r) = acp::result(&frame, id, known.as_deref().unwrap_or(STOPPED))? {
                acp::spend(&mut usage, &r["usage"]);
                break r;
            }
            session.update(&frame, sid, model)?;
        };
        ensure!(
            response["sessionId"].is_null() || response["sessionId"] == sid,
            "OpenCode changed sessions during a turn"
        );
        match response["stopReason"].as_str() {
            Some("end_turn") => {
                ensure!(
                    !session.text.trim().is_empty(),
                    "OpenCode finished without an answer. Try again"
                );
                return Ok((std::mem::take(&mut session.text), usage));
            }
            // OpenCode ends the prompt when a call is refused.
            Some("cancelled") if !session.refused.is_empty() => {
                continued += 1;
                if continued > MAX_CONTINUE {
                    bail!(Budget);
                }
                prompt = session.refused.join("\n");
                session.pending.clear();
                id += 1;
            }
            _ => bail!("OpenCode stopped before it finished. Try again"),
        }
    }
}

pub(super) async fn invoke(
    job: &Job,
    child: &Arc<Child>,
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
    let launch = job
        .opencode
        .as_ref()
        .context("Enable OpenCode on this server")?;
    let model = job
        .model
        .as_deref()
        .context("Choose an OpenCode provider/model")?;
    let account = launch.checked(Some(model), cwd).await?;
    let native = child.native_mode();
    let scratch = process::scratch()?;
    let generated = config(&account, model, child)?;
    ensure!(confirm_config(&generated, child), Posture);
    let file = scratch.path().join("opencode.json");
    std::fs::write(&file, serde_json::to_vec(&generated)?)?;
    let written: Value = serde_json::from_slice(&std::fs::read(&file)?)?;
    ensure!(confirm_config(&written, child), Posture);
    let token = launch.token(&account)?;
    let address = format!("http://{}", proxy::AUTHORITY);
    let mut env: Vec<(&str, &str)> = vec![
        (forward::URL_ENV, address.as_str()),
        ("XDG_CONFIG_HOME", "/home/agent/.config"),
        ("XDG_DATA_HOME", "/tmp/data"),
        ("XDG_STATE_HOME", "/tmp/state"),
        ("XDG_CACHE_HOME", "/tmp/cache"),
        // The token stays off disk and off the command line; it is revoked
        // when the run ends.
        ("SF_PROXY_TOKEN", token.as_str()),
    ];
    env.extend(QUIET);
    let args = ["acp", "--log-level", "error"];
    // The daemon's tools for this run only, revoked with the lease.
    let research = proxy::research_lease(
        &launch.login,
        Arc::downgrade(child),
        crate::runner::lease_time(job.timeout),
    )
    .ok_or(Posture)?;
    let mut cmd = if native {
        ensure!(sandbox::available().await, Posture);
        let lease = child.egress_token().ok_or(Posture)?;
        let socket = egress::socket().ok_or(Posture)?;
        // Provider traffic stays on the sandbox loopback, to the key proxy.
        env.extend([
            ("NO_PROXY", "127.0.0.1,localhost"),
            ("no_proxy", "127.0.0.1,localhost"),
            (TOKEN_ENV, research.token().expose()),
        ]);
        let launch_box = sandbox::Sandbox {
            forwarder: &launch.forwarder,
            egress: socket,
            program: &launch.binary,
            workspace: cwd,
            scratch: scratch.path(),
            home: HOME,
            binds: &[],
        };
        let extra = Extra {
            forwards: &[(proxy::SANDBOX_PORT, &launch.socket, forward::SOCKET)],
            mounts: &[Mount {
                from: &file,
                to: CONFIG,
                write: false,
            }],
            env: &env,
        };
        launch_box.command_with(&args, lease.as_str(), &extra)?
    } else {
        let mut cmd = offline();
        cmd.args(["--tmpfs", HOME, "--ro-bind"])
            .arg(&launch.binary)
            .arg("/h/opencode")
            .arg("--ro-bind")
            .arg(&launch.forwarder)
            .arg("/h/forward")
            .arg("--bind")
            .arg(&launch.socket)
            .arg(forward::SOCKET)
            .arg("--ro-bind")
            .arg(&file)
            .arg(CONFIG)
            .arg("--ro-bind")
            .arg(cwd)
            .arg(sandbox::WORKSPACE)
            .args(["--chdir", sandbox::WORKSPACE, "--remount-ro", "/", "--"])
            .args(["/h/forward", forward::ARG])
            .arg(proxy::SANDBOX_PORT.to_string())
            .args(["--", "/h/opencode"])
            .args(args)
            .env("HOME", HOME)
            .env("PATH", "/usr/bin:/bin")
            .env("XDG_RUNTIME_DIR", "/run")
            .env(TOKEN_ENV, research.token().expose());
        for (key, value) in &env {
            cmd.env(key, value);
        }
        cmd
    };
    progress.note(if native {
        "OpenCode started for research in the web sandbox"
    } else {
        "OpenCode started for research with the configured search client"
    });
    let mut cli = process::Interactive::spawn(&mut cmd)
        .context("OpenCode did not start. Check Bubblewrap and OpenCode on the server.")?;
    if child.at_desk() {
        cli.discreet();
    }
    let sid = acp::connect(
        &mut cli,
        (Path::new(sandbox::WORKSPACE), None),
        (model, job.effort.as_deref()),
        progress,
    )
    .await?;
    ensure!(super::lead::connected(&research).await, Posture);
    progress.stage("Researching");
    let host = acp::host(&account.upstream);
    let mut session = Session {
        child,
        native,
        offered: offered(child),
        pending: HashMap::new(),
        names: HashMap::new(),
        refused: Vec::new(),
        message: None,
        text: String::new(),
    };
    let (answer, usage) =
        converse(&mut cli, &mut session, &sid, model, &host, job, progress).await?;
    let clean = cli.finish().await;
    drop(research);
    Ok(Reply {
        answer,
        compacted: false,
        session: Uuid::new_v4(),
        telemetry: Telemetry::opencode(model, &usage),
        clean,
        ..Reply::default()
    })
}

#[cfg(test)]
mod tests;
