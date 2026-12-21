//! Daemon tools as an SDK MCP server of Claude Code: no process and no
//! network. The CLI is told about the server with `--mcp-config` and the
//! `initialize` control request (`sdkMcpServers`), then sends each JSON-RPC
//! message to the host as an `mcp_message` control request and takes the
//! answer from the matching `control_response`. Research children
//! (`research`) and leads (`lead`) both use it.
//!
//! Observed with Claude Code 2.1.353: the MCP handshake arrives before the
//! answer to `initialize`; `init` lists the server as
//! `{"name","status":"connected","source":"sdk"}` and its tools as
//! `mcp__<server>__<tool>`; `tools/call` carries
//! `_meta: {"claudecode/toolUseId", "progressToken"}`; every
//! `control_response` the host sends is echoed back on stdout.
use super::super::process::Interactive;
use anyhow::Result;
use serde_json::{Value, json};
use uuid::Uuid;

/// `--mcp-config` for one SDK server.
pub(super) fn config(server: &str) -> String {
    json!({"mcpServers":{server:{"type":"sdk","name":server}}}).to_string()
}

/// How `init` lists exactly that one connected server.
pub(super) fn listed(server: &str) -> Value {
    json!([{"name":server,"status":"connected","source":"sdk"}])
}

/// The name the CLI gives the server's `tool`.
pub(super) fn tool_name(server: &str, tool: &str) -> String {
    format!("mcp__{server}__{tool}")
}

pub(super) fn respond(id: &Value, body: Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":body}})
}

pub(super) fn unsupported(id: &Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"error","request_id":id,
        "error":"Unsupported control request."}})
}

/// The control response carrying a JSON-RPC answer. A notification has
/// none; the CLI still waits for a control response.
pub(super) fn mcp_reply(id: &Value, answer: Option<Value>) -> Value {
    let answer = answer.unwrap_or_else(|| json!({"jsonrpc":"2.0","result":{},"id":0}));
    respond(id, json!({"mcp_response": answer}))
}

/// Who answers the control requests that arrive during the handshake.
pub(super) trait Controls {
    async fn control(&mut self, server: &mut Interactive, event: &Value) -> Result<()>;
}

/// Send `initialize`, naming `server` when there is one, and answer the
/// control requests that arrive before its response. Err with `refused`
/// when the CLI does not accept it.
pub(super) async fn initialize(
    session: &mut Interactive,
    server: Option<&str>,
    controls: &mut impl Controls,
    refused: impl FnOnce() -> anyhow::Error,
) -> Result<()> {
    let id = format!("init-{}", Uuid::new_v4());
    let mut request = json!({"subtype":"initialize","hooks":null});
    if let Some(name) = server {
        request["sdkMcpServers"] = json!([name]);
    }
    session
        .send(&json!({"type":"control_request","request_id":id,"request":request}))
        .await?;
    loop {
        let event = session.recv().await?;
        match event["type"].as_str() {
            Some("control_request") => controls.control(session, &event).await?,
            Some("control_response") if event["response"]["request_id"] == id => {
                if event["response"]["subtype"] != "success" {
                    return Err(refused());
                }
                return Ok(());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_the_recorded_cli() {
        assert_eq!(
            serde_json::from_str::<Value>(&config("research")).unwrap(),
            json!({"mcpServers":{"research":{"type":"sdk","name":"research"}}})
        );
        assert_eq!(
            listed("subfloor"),
            json!([{"name":"subfloor","status":"connected","source":"sdk"}])
        );
        assert_eq!(
            tool_name("subfloor", "subfloor_docs"),
            "mcp__subfloor__subfloor_docs"
        );
        let id = json!("req-1");
        let answer = json!({"jsonrpc":"2.0","id":3,"result":{"tools":[]}});
        assert_eq!(
            mcp_reply(&id, Some(answer.clone())),
            json!({"type":"control_response","response":{"subtype":"success","request_id":"req-1",
                "response":{"mcp_response":answer}}})
        );
        assert_eq!(
            mcp_reply(&id, None)["response"]["response"]["mcp_response"],
            json!({"jsonrpc":"2.0","result":{},"id":0})
        );
        assert_eq!(unsupported(&id)["response"]["subtype"], "error");
    }
}
