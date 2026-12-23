//! A single outstanding ACP request. Never dispatch client tools, expose
//! arbitrary provider errors or accept a result on behalf of another ID.
use super::{approve::Approvals, forms::Forms, lead::Daemon};
use crate::{
    runner::{Job, Progress, WORK, process::Interactive, reading::Reading},
    steering,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
};

fn session_id(id: &str) -> bool {
    id.strip_prefix("ses_").is_some_and(|s| {
        (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

pub(super) async fn send(
    cli: &mut Interactive,
    id: u64,
    method: &str,
    params: Value,
) -> Result<()> {
    cli.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        .await
}

pub(super) fn result(frame: &Value, id: u64, error: &str) -> Result<Option<Value>> {
    ensure!(
        frame["jsonrpc"] == "2.0",
        "Invalid or oversized OpenCode response"
    );
    if frame.get("id").is_none() {
        return Ok(None);
    }
    ensure!(
        frame.get("method").is_none(),
        "OpenCode requested unsupported client capabilities"
    );
    ensure!(
        frame["id"] == id,
        "OpenCode sent an unexpected reply. Try again"
    );
    ensure!(
        frame["error"].is_null() && frame["result"].is_object(),
        "{error}"
    );
    Ok(Some(frame["result"].clone()))
}

async fn request(
    cli: &mut Interactive,
    id: u64,
    method: &str,
    params: Value,
    error: &str,
) -> Result<Value> {
    send(cli, id, method, params).await?;
    loop {
        if let Some(r) = result(&cli.recv().await?, id, error)? {
            return Ok(r);
        }
    }
}

pub(super) fn selected(options: &Value, model: &str) -> Result<()> {
    let mut values = options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| option["id"] == "model")
        .map(|option| &option["currentValue"]);
    ensure!(
        values.next().is_some_and(|value| value == model) && values.next().is_none(),
        "OpenCode did not switch to that model. Nothing was sent"
    );
    Ok(())
}

/// The one select option `id` of a session.
fn option<'a>(options: &'a Value, id: &str) -> Option<&'a Value> {
    options.as_array()?.iter().find(|option| option["id"] == id)
}

/// The effort levels the selected model offers. OpenCode's own `default`
/// entry is the same as choosing none.
pub(super) fn levels(options: &Value) -> Vec<String> {
    option(options, "effort")
        .and_then(|option| option["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|level| level["value"].as_str())
        .filter(|level| *level != DEFAULT && crate::models::opencode_effort(level))
        .take(12)
        .map(str::to_owned)
        .collect()
}

const DEFAULT: &str = "default";

pub(super) async fn choose(
    cli: &mut Interactive,
    id: u64,
    sid: &str,
    config: &str,
    value: &str,
) -> Result<Value> {
    let set = request(
        cli,
        id,
        "session/set_config_option",
        json!({"sessionId":sid,"configId":config,"value":value}),
        "OpenCode does not offer this model. Choose another",
    )
    .await?;
    ensure!(
        set.get("sessionId").is_none_or(|id| id == sid),
        "OpenCode changed sessions during selection"
    );
    Ok(set)
}

/// A session that only answers what it offers. Returns it with the next
/// free request ID.
pub(super) async fn open(cli: &mut Interactive) -> Result<(String, u64)> {
    let init = request(
        cli,
        1,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{}}),
        "initialize",
    )
    .await?;
    compatible(&init)?;
    let fresh = request(
        cli,
        2,
        "session/new",
        json!({"cwd":"/workspace","mcpServers":[]}),
        "session/new",
    )
    .await?;
    let sid = fresh["sessionId"].as_str().filter(|s| session_id(s));
    Ok((sid.context("Invalid OpenCode session ID")?.to_owned(), 3))
}

/// Reopen a saved session on `model`. Returns the next free request ID.
pub(super) async fn reopen(
    cli: &mut Interactive,
    cwd: &Path,
    sid: &str,
    model: &str,
) -> Result<u64> {
    const GONE: &str = "OpenCode could not reopen this chat's session.";
    let hello = json!({"protocolVersion":1,"clientCapabilities":{}});
    compatible(&request(cli, 1, "initialize", hello, GONE).await?)?;
    let params = json!({"sessionId":sid,"cwd":cwd,"mcpServers":[]});
    request(cli, 2, "session/resume", params, GONE).await?;
    let set = choose(cli, 3, sid, "model", model).await?;
    selected(&set["configOptions"], model)?;
    Ok(4)
}

fn compatible(init: &Value) -> Result<&str> {
    let agent = &init["agentInfo"];
    let version = agent["version"]
        .as_str()
        .filter(|v| {
            v.len() <= 24
                && v.split('.').count() == 3
                && v.split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .context("OpenCode did not report its version. Update it on the server")?;
    ensure!(
        agent["name"] == "OpenCode"
            && version.starts_with("2.")
            && init["protocolVersion"] == 1
            && init["agentCapabilities"]["sessionCapabilities"]["resume"].is_object(),
        "OpenCode {version} does not work with Subfloor. Update to OpenCode 2 on the server"
    );
    Ok(version)
}

/// Apart from the prompts, which count on from the model's request.
const EFFORT_ID: u64 = 1_000_000;

pub(super) async fn connect(
    cli: &mut Interactive,
    (cwd, saved): (&Path, Option<&str>),
    (model, effort): (&str, Option<&str>),
    progress: &Progress,
    interactive: bool,
) -> Result<String> {
    let mut initialize = json!({
        "protocolVersion":1,
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,
            "_meta":{"opencode/child-session-updates":true}},
        "clientInfo":{"name":"Subfloor","version":env!("CARGO_PKG_VERSION")}
    });
    if interactive {
        initialize["clientCapabilities"]["elicitation"] = json!({"form":{}});
    }
    let init = request(
        cli,
        1,
        "initialize",
        initialize,
        "This OpenCode does not work with Subfloor. Update it on the server",
    )
    .await
    .context("OpenCode did not start. Update it on the server")?;
    let version = compatible(&init)?;
    progress.note(&format!("OpenCode {version} is selecting {model}"));
    let mut params = json!({"cwd":cwd,"mcpServers":[]});
    let sid = if let Some(saved) = saved {
        ensure!(
            session_id(saved),
            "This chat's OpenCode session is gone. Start a new chat or switch models"
        );
        params["sessionId"] = json!(saved);
        let resumed = request(
            cli,
            2,
            "session/resume",
            params,
            "OpenCode could not reopen this chat's session. Start a new chat or switch models",
        )
        .await?;
        // ACP resume returns only configOptions in OpenCode 2.6.3.
        ensure!(
            resumed.get("sessionId").is_none_or(|id| id == saved),
            "OpenCode opened another session. Start a new chat or switch models"
        );
        selected(&resumed["configOptions"], model)?;
        saved.to_owned()
    } else {
        let fresh = request(
            cli,
            2,
            "session/new",
            params,
            "OpenCode could not start a session. Check its key in Settings → Vault",
        )
        .await?;
        selected(&fresh["configOptions"], model)?;
        fresh["sessionId"]
            .as_str()
            .filter(|s| session_id(s))
            .context("Invalid OpenCode session ID")?
            .to_owned()
    };
    let mut set = choose(cli, 3, &sid, "model", model).await?;
    selected(&set["configOptions"], model)?;
    // A resumed session keeps its last effort until told otherwise.
    let wanted = effort.unwrap_or(DEFAULT);
    let current = |set: &Value| {
        option(&set["configOptions"], "effort").is_none_or(|o| o["currentValue"] == wanted)
    };
    if let Some(effort) = effort {
        let offered = levels(&set["configOptions"]);
        ensure!(
            offered.iter().any(|level| level == effort),
            "{model} has no {effort} effort in OpenCode. Choose {}",
            if offered.is_empty() {
                "it without one".to_owned()
            } else {
                offered.join(", ")
            }
        );
    }
    if !current(&set) {
        set = choose(cli, EFFORT_ID, &sid, "effort", wanted).await?;
        selected(&set["configOptions"], model)?;
        ensure!(
            current(&set),
            "OpenCode did not switch to that effort. Nothing was sent"
        );
    }
    Ok(sid)
}

/// The provider kept rate limiting after OpenCode's own retries: a limit,
/// not a failure.
pub(super) fn rate_limited(frame: &Value, id: u64) -> bool {
    frame["jsonrpc"] == "2.0"
        && frame["id"] == id
        && frame.get("method").is_none()
        && frame["error"]["code"] == -32603
        && frame["error"]["data"]["errorName"] == "provider.rate-limit"
}

/// Fixed operator messages for the few OpenCode failures observed in real
/// 2.6.3 runs, keyed on (JSON-RPC code, `data.errorName`, `data.status`).
/// Only values from our own configuration are interpolated. Provider and
/// proxy text is never forwarded. Through the vault key proxy, a 401/403
/// (bad run token or a key the provider rejected) arrives as the bare
/// AUTH_REQUIRED frame; the proxy's vault conditions use 423 and 424, which
/// providers do not send.
pub(super) fn provider_error(frame: &Value, id: u64, model: &str, host: &str) -> Option<String> {
    let error = frame["error"].as_object().filter(|_| {
        frame["jsonrpc"] == "2.0" && frame["id"] == id && frame.get("method").is_none()
    })?;
    let data = error.get("data");
    let name = data.and_then(|d| d["errorName"].as_str());
    // Observed bad-key data is exactly `{}`. Anything richer stays generic.
    let bare = data.is_none_or(|d| d.as_object().is_some_and(|o| o.is_empty()));
    let status = data.and_then(|d| d["status"].as_u64());
    let alias = model.split_once('/').map_or(model, |(alias, _)| alias);
    let unreachable = || format!("Could not reach {host}. Check its address and that it is online");
    match (error.get("code")?.as_i64()?, name, status) {
        // ACP AUTH_REQUIRED. OpenCode sends it with empty data for a bad key.
        (-32000, None, None) if bare => Some(format!(
            "The provider rejected the API key. Rotate the {alias} key in Settings → Vault"
        )),
        (-32603, Some("provider.transport"), _) if !host.is_empty() => Some(unreachable()),
        // The key proxy could not connect upstream (or the provider's own
        // gateway failed) on every retry.
        (-32603, Some("provider.internal"), Some(502 | 504)) if !host.is_empty() => {
            Some(unreachable())
        }
        (-32603, Some("provider.rate-limit"), _) => Some(format!(
            "{alias} is rate limited. Wait, or check the plan's limits"
        )),
        (-32603, Some("provider.invalid-request"), Some(423)) => Some(
            "The vault is locked. The server owner can unlock it in Settings → Vault".to_owned(),
        ),
        (-32603, Some("provider.invalid-request"), Some(424)) => Some(format!(
            "The vault has no usable key for {alias}. Add or rotate it in Settings → Vault"
        )),
        _ => None,
    }
}

/// The host of our own configured base URL, for operator messages.
pub(super) fn host(base_url: &str) -> String {
    reqwest::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Sum the observed, bounded token counts of every prompt in this turn,
/// including prompts cancelled by a correction. Missing fields stay null.
pub(super) fn spend(total: &mut Value, usage: &Value) {
    for key in [
        "inputTokens",
        "outputTokens",
        "totalTokens",
        "cachedReadTokens",
    ] {
        if let Some(n) = usage[key].as_i64().filter(|n| (0..1 << 40).contains(n)) {
            total[key] = json!(total[key].as_i64().unwrap_or(0).saturating_add(n));
        }
    }
}

#[cfg(test)]
mod replay {
    //! Trimmed copies of real OpenCode 2.6.3 frames. Text is placeholder only.
    use super::*;
    use crate::runner::Activity;

    const SECRET: &str = "sk-fake-secret and the operator prompt";

    fn fail(code: i64, data: Value, message: &str) -> Value {
        json!({"jsonrpc":"2.0","id":4,"error":{"code":code,"message":message,"data":data}})
    }

    fn explain(frame: &Value) -> String {
        let generic = "generic";
        result(
            frame,
            4,
            provider_error(frame, 4, "demo/calc", "api.example.test")
                .as_deref()
                .unwrap_or(generic),
        )
        .unwrap_err()
        .to_string()
    }

    #[test]
    fn recorded_errors_map_to_fixed_messages() {
        let bad_key = fail(
            -32000,
            json!({}),
            "Authentication required: provider authentication required",
        );
        assert_eq!(
            explain(&bad_key),
            "The provider rejected the API key. Rotate the demo key in Settings → Vault"
        );
        let transport = fail(
            -32603,
            json!({"service":"session","errorName":"provider.transport"}),
            "Internal error: ECONNREFUSED: Unable to connect. Is the computer able to access the url?",
        );
        assert_eq!(
            explain(&transport),
            "Could not reach api.example.test. Check its address and that it is online"
        );
        // Through the key proxy (opencode 2.6.3, recorded with a fake upstream).
        let rate = fail(
            -32603,
            json!({"service":"session","errorName":"provider.rate-limit","status":429,"retryAfterMs":2000}),
            "Internal error: rate limited (fake)",
        );
        assert!(explain(&rate).starts_with("demo is rate limited."));
        let gateway = fail(
            -32603,
            json!({"service":"session","errorName":"provider.internal","status":502}),
            "Internal error: Subfloor vault: could not reach the provider.",
        );
        assert!(explain(&gateway).starts_with("Could not reach api.example.test"));
        let locked = fail(
            -32603,
            json!({"service":"session","errorName":"provider.invalid-request","status":423}),
            "Internal error: Subfloor vault: the vault is locked.",
        );
        assert!(explain(&locked).starts_with("The vault is locked."));
        let no_key = fail(
            -32603,
            json!({"service":"session","errorName":"provider.invalid-request","status":424}),
            "Internal error: Subfloor vault: no key is stored for this provider.",
        );
        assert_eq!(
            explain(&no_key),
            "The vault has no usable key for demo. Add or rotate it in Settings → Vault"
        );
        // The provider's own 404 or 503 stays generic.
        for status in [404, 503, 400] {
            let other = fail(
                -32603,
                json!({"service":"session","errorName":"provider.invalid-request","status":status}),
                SECRET,
            );
            assert_eq!(explain(&other), "generic");
        }
    }

    #[test]
    fn provider_text_never_leaks_and_unknown_errors_stay_generic() {
        let hostile = [
            fail(-32000, json!({}), SECRET),
            fail(-32000, json!({"detail":SECRET}), SECRET),
            fail(
                -32603,
                json!({"errorName":"provider.transport","detail":SECRET}),
                SECRET,
            ),
            fail(
                -32603,
                json!({"errorName":"provider.unknown","detail":SECRET}),
                SECRET,
            ),
            fail(-32603, json!({"errorName":SECRET}), SECRET),
            fail(-32000, json!({"errorName":"provider.transport"}), SECRET),
            fail(-32603, json!({}), SECRET),
            fail(-32602, json!(null), SECRET),
            json!({"jsonrpc":"2.0","id":4,"error":{"code":"-32000","message":SECRET}}),
        ];
        for frame in &hostile {
            let said = explain(frame);
            assert!(
                !said.contains("sk-fake") && !said.contains("prompt"),
                "{said}"
            );
        }
        // Extra data, or data that is not an object, is not the observed bad-key frame.
        for data in [
            json!({"detail":SECRET}),
            json!({"errorName":null}),
            json!({"errorName":5}),
            json!(SECRET),
            json!([]),
            json!(0),
            Value::Null,
        ] {
            assert_eq!(explain(&fail(-32000, data, SECRET)), "generic");
        }
        assert!(explain(&fail(-32000, json!({}), SECRET)).starts_with("The provider rejected"));
        let absent = json!({"jsonrpc":"2.0","id":4,"error":{"code":-32000,"message":SECRET}});
        assert!(explain(&absent).starts_with("The provider rejected"));
        assert_eq!(explain(&hostile[3]), "generic");
        assert_eq!(explain(&hostile[5]), "generic");
        assert_eq!(explain(&hostile[7]), "generic");
        // Another request's error or a server request is never explained here.
        let other = fail(-32000, json!({}), SECRET);
        assert!(provider_error(&other, 5, "demo/calc", "h").is_none());
        let mut call = other.clone();
        call["method"] = json!("elicitation/create");
        assert!(provider_error(&call, 4, "demo/calc", "h").is_none());
        assert!(
            provider_error(
                &fail(-32603, json!({"errorName":"provider.transport"}), ""),
                4,
                "demo/calc",
                ""
            )
            .is_none()
        );
        assert_eq!(host("http://127.0.0.1:12345/v1"), "127.0.0.1");
        assert_eq!(host("https://ollama.com/v1"), "ollama.com");
    }

    fn info(retry: Value) -> Value {
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_1",
            "update":{"sessionUpdate":"session_info_update","_meta":{"opencode/retry":retry}}}})
    }

    fn retry(attempt: Value) -> Value {
        info(
            json!({"attempt":attempt,"nextRetryAt":"2026-12-21T07:51:24.206Z",
            "error":{"type":"provider.transport","message":SECRET}}),
        )
    }

    #[test]
    fn retry_frames_become_fixed_progress_lines() {
        let (channel, mut events) = tokio::sync::mpsc::channel(32);
        let progress = Progress::new(channel, Default::default());
        let mut answer = Answer::default();
        let mut feed = |frame: Value| {
            answer
                .update(&frame, "ses_1", "demo/calc", &progress)
                .unwrap()
        };
        for frame in [
            retry(json!(2)),
            info(Value::Null),
            retry(json!(3)),
            info(Value::Null),
            retry(json!(0)),
            retry(json!(101)),
            retry(json!("5")),
            retry(json!(-1)),
            retry(json!(1.5)),
            retry(json!(11)),
            // A retry in a child session or with a stale null is not ours.
            json!({"method":"session/update","params":{"sessionId":"ses_2","update":
                {"sessionUpdate":"session_info_update","_meta":{"opencode/retry":{"attempt":9}}}}}),
            json!({"method":"session/update","params":{"sessionId":"ses_1","update":
                {"sessionUpdate":"agent_message_chunk","messageId":"m","content":{"type":"text","text":"ok"}}}}),
            info(Value::Null),
        ] {
            feed(frame);
        }
        let mut lines = vec![];
        while let Ok(event) = events.try_recv() {
            if let Activity::Stage(line) = event {
                lines.push(line);
            }
        }
        assert_eq!(
            lines,
            [
                "Provider not responding, retry 2",
                "OpenCode is retrying the provider request",
                "Provider not responding, retry 3",
                "OpenCode is retrying the provider request",
                "OpenCode is retrying the provider request",
                "OpenCode is retrying the provider request",
                "OpenCode is retrying the provider request",
                "OpenCode is retrying the provider request",
                "OpenCode is retrying the provider request",
                "Provider not responding, retry 11",
                "OpenCode is working"
            ]
        );
        assert!(lines.iter().all(|l| !l.contains("sk-fake")));
    }

    #[test]
    fn real_usage_is_summed_across_prompts() {
        let mut total = Value::Null;
        spend(
            &mut total,
            &json!({"inputTokens":857,"outputTokens":716,"totalTokens":10021,"cachedReadTokens":8448}),
        );
        assert_eq!(
            total,
            json!({"inputTokens":857,"outputTokens":716,"totalTokens":10021,"cachedReadTokens":8448})
        );
        // A later prompt without cache hits or with hostile values changes only valid fields.
        spend(
            &mut total,
            &json!({"inputTokens":3,"outputTokens":-4,"totalTokens":"9","other":SECRET,
            "cachedReadTokens":9223372036854775807_i64}),
        );
        assert_eq!(
            total,
            json!({"inputTokens":860,"outputTokens":716,"totalTokens":10021,"cachedReadTokens":8448})
        );
        let mut none = Value::Null;
        spend(&mut none, &Value::Null);
        assert!(none.is_null());
        let t = crate::models::Telemetry::opencode("demo/calc", &total);
        assert_eq!(t.token_counts(), (Some(860), Some(716)));
    }
}

#[derive(Default)]
struct Answer {
    message: Option<String>,
    text: String,
    retrying: bool,
}

impl Answer {
    fn update(&mut self, frame: &Value, sid: &str, model: &str, progress: &Progress) -> Result<()> {
        let params = &frame["params"];
        let update = &params["update"];
        if frame["method"] != "session/update"
            || params["sessionId"] != sid
            || !params["parentToolCallId"].is_null()
            || !update["parentToolCallId"].is_null()
        {
            return Ok(());
        }
        let kind = update["sessionUpdate"].as_str();
        if self.retrying
            && matches!(
                kind,
                Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call")
            )
        {
            self.retrying = false;
            progress.stage("OpenCode is working");
        }
        match kind {
            // Only the attempt number is shown. The retry error text is ignored.
            Some("session_info_update") if update["_meta"].get("opencode/retry").is_some() => {
                match update["_meta"]["opencode/retry"]["attempt"]
                    .as_u64()
                    .filter(|n| (1..=100).contains(n))
                {
                    Some(n) => {
                        self.retrying = true;
                        progress.stage(&format!("Provider not responding, retry {n}"));
                    }
                    None if self.retrying => {
                        progress.stage("OpenCode is retrying the provider request");
                    }
                    None => {}
                }
            }
            Some("config_option_update") => selected(&update["configOptions"], model)?,
            Some("tool_call") => {
                // The daemon's own tools report their own progress.
                let name = update["name"].as_str().unwrap_or_default();
                if name != "question" && !name.starts_with("subfloor_") {
                    progress.note("OpenCode is working with project files");
                }
                self.text.clear();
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
                progress.message(&self.text);
            }
            _ => {}
        }
        Ok(())
    }
}

/// OpenCode's own sub-agents. They always run in the background: the lead's
/// prompt can end before they do.
#[derive(Default)]
pub(super) struct Children(HashMap<String, bool>);

/// The next prompt once the last sub-agent of an ended prompt is done.
/// OpenCode has given the lead their results by then.
const JOIN: &str = "Your sub-agents have finished. Give your final answer.";

impl Children {
    fn update(&mut self, frame: &Value) {
        let params = &frame["params"];
        if frame["method"] != "opencode/session/child_update" || params["type"] != "status" {
            return;
        }
        if let Some(id) = params["childSessionId"]
            .as_str()
            .filter(|id| session_id(id))
        {
            let working = !matches!(
                params["status"].as_str(),
                Some("completed" | "failed" | "interrupted")
            );
            self.0.insert(id.to_owned(), working);
        }
    }

    pub(super) fn any(&self) -> bool {
        !self.0.is_empty()
    }

    fn working(&self) -> bool {
        self.0.values().any(|working| *working)
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

/// A step of the session's compaction this frame reports.
pub(in crate::runner) fn compaction(frame: &Value) -> Option<&str> {
    frame["params"]["update"]["_meta"]["opencode/compaction"]["status"].as_str()
}

/// Add what an exported session used since `started` (Unix milliseconds).
pub(super) fn exported(total: &mut Value, export: &Value, started: i64) {
    for message in export["messages"].as_array().into_iter().flatten() {
        if message["tokens"].is_object()
            && message["time"]["created"]
                .as_i64()
                .is_some_and(|t| t >= started)
        {
            let tokens = &message["tokens"];
            let count = |value: &Value| value.as_i64().unwrap_or(0);
            let (input, cached) = (count(&tokens["input"]), count(&tokens["cache"]["read"]));
            let output = count(&tokens["output"]) + count(&tokens["reasoning"]);
            spend(
                total,
                &json!({"inputTokens":input,"outputTokens":output,"cachedReadTokens":cached,
                    "totalTokens":input + output + cached}),
            );
        }
    }
}

/// Whether a review opened what it judges: OpenCode's own `read` of
/// changes.patch that ended with text, or with no change to read, of a file
/// under candidate/, or a command that showed it (`Reading`). A requested path
/// or the model's word is no receipt.
pub(super) struct Receipt {
    root: PathBuf,
    /// Top-level `read` and `shell` calls still running, and the path each
    /// `read` names.
    calls: HashMap<String, Option<String>>,
    shell: Reading,
    pub(super) read: bool,
}

impl Receipt {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            calls: HashMap::new(),
            shell: Reading::new(root),
            read: false,
        }
    }

    fn update(&mut self, frame: &Value, sid: &str) {
        let params = &frame["params"];
        let update = &params["update"];
        if self.read
            || frame["method"] != "session/update"
            || params["sessionId"] != sid
            || !params["parentToolCallId"].is_null()
            || !update["parentToolCallId"].is_null()
        {
            return;
        }
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        let name = update["name"].as_str();
        if update["sessionUpdate"] == "tool_call" && matches!(name, Some("read" | "shell")) {
            if self.calls.len() < 4096 {
                let path = (name == Some("read")).then(String::new);
                self.calls.insert(id.into(), path);
            }
        } else if update["sessionUpdate"] != "tool_call_update" {
            return;
        }
        let Some(path) = self.calls.get_mut(id) else {
            return;
        };
        let input = &update["rawInput"];
        if let Some(path) = path
            && let Some(named) = input["filePath"].as_str().or(input["path"].as_str())
        {
            *path = named.to_owned();
        }
        match update["status"].as_str() {
            Some("completed") => {
                let texts = texts(&update["content"], &update["rawOutput"]);
                self.read = match self.calls.remove(id).flatten() {
                    Some(path) => {
                        self.judged(&path) && texts.iter().any(|text| !text.trim().is_empty())
                    }
                    None => {
                        let exit = &update["rawOutput"]["metadata"]["exit"];
                        exit.as_i64().is_none_or(|code| code == 0)
                            && texts.iter().any(|text| self.shell.shown(text))
                    }
                };
            }
            Some("failed") => {
                self.calls.remove(id);
            }
            _ => {}
        }
    }

    fn judged(&self, path: &str) -> bool {
        let path = Path::new(path);
        let path = path.strip_prefix(&self.root).unwrap_or(path);
        let plain = path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !plain {
            return false;
        }
        let path = self.root.join(path);
        let patch = self.root.join("changes.patch");
        if !patch.metadata().is_ok_and(|m| m.len() == 0) {
            return path == patch;
        }
        path.canonicalize().is_ok_and(|file| {
            ["candidate", WORK]
                .iter()
                .any(|copy| file.starts_with(self.root.join(copy)))
                && file.is_file()
        })
    }
}

/// Every text a finished tool call returned.
fn texts<'a>(content: &'a Value, output: &'a Value) -> Vec<&'a str> {
    let parts = content.as_array().into_iter().flatten();
    parts
        .map(|part| &part["content"]["text"])
        .chain([&output["output"]])
        .filter_map(Value::as_str)
        .collect()
}

#[test]
fn a_review_receipt_needs_a_finished_read_of_the_patch() {
    let scratch = crate::runner::process::scratch().unwrap();
    let root = scratch.path();
    std::fs::create_dir(root.join("candidate")).unwrap();
    std::fs::write(root.join("candidate/calculator.py"), "a+b").unwrap();
    std::fs::write(root.join("changes.patch"), "+line").unwrap();
    let frame = |session: &str, update: Value| json!({"method":"session/update","params":{"sessionId":session,"update":update}});
    let read = |session: &str, name: &str, path: &str, status: &str, text: &str| {
        let mut receipt = Receipt::new(root);
        receipt.update(
            &frame(session, json!({"sessionUpdate":"tool_call","toolCallId":"c","name":name,"status":"pending","rawInput":{}})),
            "ses_1",
        );
        receipt.update(
            &frame(session, json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"in_progress","rawInput":{"filePath":path}})),
            "ses_1",
        );
        assert!(!receipt.read, "a request alone is no receipt");
        receipt.update(
            &frame(
                session,
                json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":status,
                "content":[{"type":"content","content":{"type":"text","text":text}}]}),
            ),
            "ses_1",
        );
        receipt.read
    };
    let own = |path: &str| root.join(path).to_string_lossy().into_owned();
    let patch = own("changes.patch");
    let outside = own("candidate/../changes.patch");
    let file = own("candidate/calculator.py");
    assert!(read("ses_1", "read", &patch, "completed", "+line"));
    assert!(read("ses_1", "read", "changes.patch", "completed", "+line"));
    // A command counts by what it showed.
    assert!(read("ses_1", "shell", "", "completed", "1\t+line"));
    for (session, name, path, status, text) in [
        ("ses_1", "read", patch.as_str(), "failed", "+line"),
        ("ses_1", "read", &patch, "completed", " "),
        ("ses_1", "grep", &patch, "completed", "+line"),
        ("ses_2", "read", &patch, "completed", "+line"),
        ("ses_1", "read", &file, "completed", "a+b"),
        ("ses_1", "read", outside.as_str(), "completed", "+line"),
        ("ses_1", "read", "/etc/changes.patch", "completed", "+line"),
        ("ses_1", "shell", "", "completed", "5 changes.patch"),
        ("ses_1", "shell", "", "failed", "+line"),
        ("ses_2", "shell", "", "completed", "+line"),
    ] {
        assert!(
            !read(session, name, path, status, text),
            "{name} {path} {status}"
        );
    }
    // With nothing changed, a file of the implementation is the evidence.
    std::fs::write(root.join("changes.patch"), "").unwrap();
    assert!(read("ses_1", "read", &file, "completed", "a+b"));
    for path in [&patch, &own("candidate"), &own("candidate/absent.py")] {
        assert!(!read("ses_1", "read", path, "completed", "a+b"), "{path}");
    }
}

pub(super) async fn prompt(
    cli: &mut Interactive,
    (sid, handle): (&str, uuid::Uuid),
    (model, host): (&str, &str),
    job: &Job,
    progress: &Progress,
    daemon: &mut Daemon,
    (mut receipt, children): (Option<&mut Receipt>, &mut Children),
) -> Result<(String, Value, bool)> {
    let inbox = job.inbox.as_ref();
    let mut id = 4;
    let mut current: Option<steering::Input> = None;
    let mut forms = Forms::default();
    let mut approvals = Approvals::default();
    let mut follow: Option<String> = None;
    let mut usage = Value::Null;
    let mut compacted = false;
    loop {
        // Never expose typed input as an ACP slash command.
        let prompt = match (&current, follow.take()) {
            (Some(input), _) => format!("Operator update:\n{}", input.body),
            (None, Some(text)) => text,
            (None, None) => job.prompt.clone(),
        };
        let mut parts = vec![json!({"type":"text","text":prompt})];
        let pictures = match &current {
            Some(input) => &input.pictures[..],
            None if id == 4 => &job.pictures[..],
            None => &[],
        };
        parts.extend(
            pictures.iter().map(
                |data| json!({"type":"image","data":data,"mimeType":crate::relay::kind(data)}),
            ),
        );
        send(
            cli,
            id,
            "session/prompt",
            json!({"sessionId":sid,"prompt":parts}),
        )
        .await?;
        if id == 4
            && let Some(inbox) = inbox
        {
            inbox.open().await?;
        }
        let mut answer = Answer::default();
        let mut taps = super::super::taps::Taps::default();
        let mut interrupt = None;
        // Notify can coalesce a burst while the previous prompt is
        // cancelling. Check once for a queued correction on redirect.
        let mut queued = current.is_some();
        // The prompt's own end, while its sub-agents still work.
        let mut ended: Option<Value> = None;
        let mut waited = false;
        let response = loop {
            if (!waited || interrupt.is_some() || !children.working())
                && let Some(response) = ended.take()
            {
                break response;
            }
            let frame = tokio::select! {
                biased;
                frame=cli.recv()=>frame?,
                served=daemon.serve(progress), if daemon.offered()=>{
                    served?;
                    continue;
                }
                reply=forms.reply(), if forms.waiting()=>{
                    forms.send(cli, job, reply?).await?;
                    continue;
                }
                reply=approvals.reply(), if approvals.waiting()=>{
                    approvals.send(cli, job, reply?).await?;
                    continue;
                }
                _=async { if !queued { steering::notified(inbox).await } },if interrupt.is_none() && forms.steerable() && !approvals.waiting()=>{
                    queued=false;
                    if let Some(input)=inbox.unwrap().take().await? {
                        if ended.is_none() { cli.send(&json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}})).await?; }
                        interrupt=Some(input);
                    }
                    continue;
                }
            };
            // Turns with a shell: elsewhere a permission request stops the turn.
            if frame["method"] == "session/request_permission"
                && frame.get("id").is_some()
                && job.shell()
            {
                approvals.request(cli, job, &frame, sid).await?;
                continue;
            }
            if frame["method"] == "elicitation/create" {
                forms
                    .request(
                        cli,
                        job,
                        &frame,
                        sid,
                        interrupt.is_some() || current.is_some(),
                    )
                    .await?;
                continue;
            }
            if rate_limited(&frame, id) {
                return Err(progress.limited("opencode"));
            }
            let known = provider_error(&frame, id, model, host);
            if let Some(r) = result(
                &frame,
                id,
                known.as_deref().unwrap_or(
                    "OpenCode could not finish. Check the key and model in Settings → Vault",
                ),
            )? {
                spend(&mut usage, &r["usage"]);
                if r["stopReason"] == "end_turn" && children.working() {
                    waited = true;
                    progress.note("OpenCode is waiting for its sub-agents");
                }
                ended = Some(r);
                continue;
            }
            children.update(&frame);
            if frame["params"]["sessionId"] == sid {
                progress.opencode_context(&frame);
                compacted |= compaction(&frame) == Some("completed");
            }
            if let Some(inbox) = inbox
                && frame["method"] == "session/update"
                && matches!(
                    frame["params"]["update"]["sessionUpdate"].as_str(),
                    Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call")
                )
            {
                inbox.began(Some(handle)).await?;
            }
            daemon.screen(&frame)?;
            forms.update(job, &frame, sid).await?;
            taps.opencode(&frame, progress);
            if let Some(receipt) = receipt.as_deref_mut() {
                receipt.update(&frame, sid);
            }
            answer.update(&frame, sid, model, progress)?;
        };
        forms.withdraw(job).await?;
        approvals.withdraw(job).await?;
        // OpenCode waits for no tool answer once its prompt has ended.
        daemon.abandon();
        let cancelled = interrupt.is_some() && (response["stopReason"] == "cancelled" || waited);
        // OpenCode 2.6.3 stops the prompt on decline. A question the person
        // skipped is a checkpoint. One they did not get to is the agent's to
        // decide: the next prompt says so in the host's words.
        let missed = forms
            .missed
            .take()
            .filter(|_| response["stopReason"] == "cancelled" && interrupt.is_none());
        let stopped = forms
            .stop()
            .filter(|_| response["stopReason"] == "cancelled");
        ensure!(
            response["sessionId"].is_null() || response["sessionId"] == sid,
            "OpenCode changed sessions during a turn"
        );
        // A refused call ends the prompt: say what was refused and go on.
        let refused = response["stopReason"] == "cancelled"
            && interrupt.is_none()
            && stopped.is_none()
            && missed.is_none()
            && approvals.refused.is_some();
        ensure!(
            response["stopReason"] == "end_turn"
                || cancelled
                || stopped.is_some()
                || missed.is_some()
                || refused,
            "OpenCode stopped before it finished. Try again"
        );
        // Notifications are untagged. Only this prompt's matching terminal
        // reply proves that the CLI accepted the correction in this session.
        if let Some(input) = current.take() {
            inbox.unwrap().settle(input.id, true).await?;
            progress.note("OpenCode accepted your update");
        }
        if cancelled {
            current = interrupt;
            id += 1;
            continue;
        }
        if missed.is_some() {
            follow = missed;
            id += 1;
            continue;
        }
        if refused {
            follow = approvals.follow_up(job);
            id += 1;
            continue;
        }
        approvals.refused = None;
        if waited && stopped.is_none() {
            follow = Some(JOIN.to_owned());
            id += 1;
            continue;
        }
        if let Some(question) = stopped {
            answer.text = format!(
                "OpenCode stopped at an unanswered question.\n\nQuestion for you: {question}"
            );
        }
        if let Some(input) = interrupt {
            // A completed answer won the race with cancellation.
            inbox.unwrap().settle(input.id, false).await?;
        }
        ensure!(
            !answer.text.trim().is_empty(),
            "OpenCode finished without an answer. Try again"
        );
        return Ok((answer.text, usage, compacted));
    }
}

#[test]
fn only_top_level_final_message_is_returned() {
    let (channel, mut events) = tokio::sync::mpsc::channel(16);
    let progress = Progress::new(channel, Default::default());
    let mut answer = Answer::default();
    let mut push = |session: &str, event: &str, id: &str, text: &str| {
        let frame = json!({"method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":event,"messageId":id,"content":{"type":"text","text":text}}}});
        answer
            .update(&frame, "ses_1", "demo/calc", &progress)
            .unwrap();
    };
    push("ses_1", "agent_message_chunk", "one", "Investigation");
    push("ses_1", "tool_call", "one", "private args");
    push("ses_1", "tool_call_update", "one", "private output");
    push("ses_1", "agent_thought_chunk", "one", "private reasoning");
    push("ses_2", "agent_message_chunk", "other", "private child");
    push("ses_1", "agent_message_chunk", "two", "First draft");
    push("ses_1", "agent_message_chunk", "three", "Final");
    push("ses_1", "agent_message_chunk", "three", " reply");
    assert_eq!(answer.text, "Final reply");
    while let Ok(event) = events.try_recv() {
        if let crate::runner::Activity::Message(text) = event {
            assert!(!text.contains("private"));
        }
    }
}

#[test]
fn unknown_versions_and_unexpected_replies_stop_the_turn() {
    let mut init = json!({"agentInfo":{"name":"OpenCode","version":"2.6.4"},"protocolVersion":1,
        "agentCapabilities":{"sessionCapabilities":{"resume":{}}}});
    assert!(compatible(&init).is_ok());
    init["agentInfo"]["version"] = json!("1.0.0");
    assert!(compatible(&init).is_err());
    let mismatch = json!({"id":4,"jsonrpc":"2.0","result":{"stopReason":"end_turn"}});
    assert!(result(&mismatch, 5, "stopped").is_err());
    let denied = json!({"id":4,"jsonrpc":"2.0","error":{"message":"private response"}});
    assert_eq!(
        result(&denied, 4, "stopped").unwrap_err().to_string(),
        "stopped"
    );
    assert!(selected(&json!([{"id":"model","currentValue":"demo/b"}]), "demo/a").is_err());
    assert!(!session_id("ses_../other"));
}
