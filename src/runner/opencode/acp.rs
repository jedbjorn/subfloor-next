//! A single outstanding ACP request. Never dispatch client tools, expose
//! arbitrary provider errors or accept a result on behalf of another ID.
use super::forms::Forms;
use crate::{
    runner::{Job, Progress, process::Interactive},
    steering,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn session_id(id: &str) -> bool {
    id.strip_prefix("ses_").is_some_and(|s| {
        (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

async fn send(cli: &mut Interactive, id: u64, method: &str, params: Value) -> Result<()> {
    cli.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        .await
}

fn result(frame: &Value, id: u64, error: &str) -> Result<Option<Value>> {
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
        "Unexpected OpenCode reply. Stopped without replay"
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

fn selected(options: &Value, model: &str) -> Result<()> {
    let mut values = options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| option["id"] == "model")
        .map(|option| &option["currentValue"]);
    ensure!(
        values.next().is_some_and(|value| value == model) && values.next().is_none(),
        "OpenCode did not confirm the requested provider/model. Stopped without replay"
    );
    Ok(())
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
        .context("OpenCode did not report a release version")?;
    ensure!(
        agent["name"] == "OpenCode"
            && version.starts_with("2.")
            && init["protocolVersion"] == 1
            && init["agentCapabilities"]["sessionCapabilities"]["resume"].is_object(),
        "OpenCode {version} is incompatible. Use OpenCode 2 with ACP v1 session resume"
    );
    Ok(version)
}

pub(super) async fn connect(
    cli: &mut Interactive,
    saved: Option<&str>,
    model: &str,
    progress: &Progress,
    interactive: bool,
) -> Result<String> {
    let mut initialize = json!({
        "protocolVersion":1,
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},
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
        "Check the installed OpenCode ACP version",
    )
    .await
    .context("Cannot initialize OpenCode. Check SF_OPENCODE and Bubblewrap")?;
    let version = compatible(&init)?;
    progress.note(&format!("OpenCode {version} is selecting {model}"));
    let mut params = json!({"cwd":"/workspace","mcpServers":[]});
    let sid = if let Some(saved) = saved {
        ensure!(session_id(saved), "Invalid saved OpenCode session");
        params["sessionId"] = json!(saved);
        let resumed = request(
            cli,
            2,
            "session/resume",
            params,
            "OpenCode could not resume the saved session. Stopped without replay",
        )
        .await?;
        // ACP resume returns only configOptions in OpenCode 2.6.3.
        ensure!(
            resumed.get("sessionId").is_none_or(|id| id == saved),
            "OpenCode did not confirm the saved session. Stopped without replay"
        );
        selected(&resumed["configOptions"], model)?;
        saved.to_owned()
    } else {
        let fresh = request(
            cli,
            2,
            "session/new",
            params,
            "OpenCode could not start a session. Check the manual profile",
        )
        .await?;
        selected(&fresh["configOptions"], model)?;
        fresh["sessionId"]
            .as_str()
            .filter(|s| session_id(s))
            .context("Invalid OpenCode session ID")?
            .to_owned()
    };
    let set = request(
        cli,
        3,
        "session/set_config_option",
        json!({"sessionId":sid,"configId":"model","value":model}),
        "OpenCode rejected the requested provider/model",
    )
    .await?;
    ensure!(
        set.get("sessionId").is_none_or(|id| id == &sid),
        "OpenCode changed sessions during selection"
    );
    selected(&set["configOptions"], model)?;
    Ok(sid)
}

#[derive(Default)]
struct Answer {
    message: Option<String>,
    text: String,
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
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => selected(&update["configOptions"], model)?,
            Some("tool_call") => {
                if update["name"] != "question" {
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
                    self.text.len() + text.len() <= 128 * 1024,
                    "OpenCode answer exceeds 128 KiB"
                );
                self.text.push_str(text);
                progress.message(&self.text);
            }
            _ => {}
        }
        Ok(())
    }
}

pub(super) async fn prompt(
    cli: &mut Interactive,
    sid: &str,
    model: &str,
    job: &Job,
    progress: &Progress,
) -> Result<(String, Value)> {
    let inbox = job.inbox.as_ref();
    let mut id = 4;
    let mut current: Option<steering::Input> = None;
    let mut forms = Forms::default();
    loop {
        // Never expose typed input as an ACP slash command.
        let prompt = match &current {
            Some(input) => format!("Operator update:\n{}", input.body),
            None => job.prompt.clone(),
        };
        send(
            cli,
            id,
            "session/prompt",
            json!({"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}),
        )
        .await?;
        if id == 4
            && let Some(inbox) = inbox
        {
            inbox.open().await?;
        }
        let mut answer = Answer::default();
        let mut interrupt = None;
        // Notify can coalesce a burst while the previous prompt is
        // cancelling. Check once for a queued correction on redirect.
        let mut queued = current.is_some();
        let response = loop {
            let frame = tokio::select! {
                biased;
                frame=cli.recv()=>frame?,
                reply=forms.reply(), if forms.waiting()=>{
                    forms.send(cli, job, reply?).await?;
                    continue;
                }
                _=async { if !queued { steering::notified(inbox).await } },if interrupt.is_none() && !forms.waiting() && forms.stopped.is_none()=>{
                    queued=false;
                    if let Some(input)=inbox.unwrap().take().await? {
                        cli.send(&json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}})).await?;
                        interrupt=Some(input);
                    }
                    continue;
                }
            };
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
            if let Some(r) = result(
                &frame,
                id,
                "OpenCode could not complete the prompt. Check the manual API, key and model",
            )? {
                forms.withdraw(job).await?;
                break r;
            }
            forms.update(job, &frame, sid).await?;
            answer.update(&frame, sid, model, progress)?;
        };
        let cancelled = response["stopReason"] == "cancelled" && interrupt.is_some();
        // OpenCode 2.6.3 stops the prompt on decline. Checkpoint the
        // validated decision without issuing another session/prompt.
        let stopped = forms
            .stopped
            .take()
            .filter(|_| response["stopReason"] == "cancelled");
        ensure!(
            response["sessionId"].is_null() || response["sessionId"] == sid,
            "OpenCode changed sessions during a turn"
        );
        ensure!(
            response["stopReason"] == "end_turn" || cancelled || stopped.is_some(),
            "OpenCode stopped before completing the request"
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
            "OpenCode completed without a final answer"
        );
        return Ok((answer.text, response["usage"].clone()));
    }
}

#[test]
fn only_top_level_final_message_is_returned() {
    let (channel, mut events) = tokio::sync::mpsc::channel(16);
    let progress = Progress {
        channel,
        readings: Default::default(),
        count: Default::default(),
    };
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
