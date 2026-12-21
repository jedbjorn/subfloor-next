//! MCP JSON-RPC for the research web tools, without a transport: a later
//! slice feeds it from Claude control messages (`mcp_message`) and from the
//! OpenCode forwarder's HTTP route. One request in, at most one response
//! out; notifications get none.
use super::web::{self, Run};
use serde_json::{Value, json};

/// Protocol versions this server speaks, newest first.
const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const SERVER: &str = "subfloor-research";

const PARSE: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Handle one JSON-RPC message. `None` for notifications and responses.
pub(crate) async fn handle(run: &Run, request: Value) -> Option<Value> {
    let Value::Object(msg) = request else {
        // Batches were removed from MCP in 2025-06-18.
        return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request"));
    };
    // A valid id is a string or an integer; anything else cannot be echoed.
    let id = match msg.get("id") {
        None => None,
        Some(v @ (Value::String(_) | Value::Number(_))) => Some(v.clone()),
        Some(_) => return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request")),
    };
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error(
            id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "Invalid Request",
        ));
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // A response from the client (result or error) needs no answer.
        if id.is_some() && (msg.contains_key("result") || msg.contains_key("error")) {
            return None;
        }
        return Some(error(
            id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "Invalid Request",
        ));
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    if !matches!(params, Value::Object(_) | Value::Null) {
        return id.map(|id| error(id, INVALID_PARAMS, "Invalid params"));
    }
    // Notifications (no id) are never answered.
    let id = id?;
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools": web::tools()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, INVALID_PARAMS, "Invalid params"));
            };
            if name != web::WEB_SEARCH && name != web::WEB_FETCH {
                return Some(error(id, INVALID_PARAMS, "Unknown tool"));
            }
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(a @ Value::Object(_)) => a.clone(),
                Some(_) => return Some(error(id, INVALID_PARAMS, "Invalid params")),
            };
            let out = web::call(run, name, &args).await;
            result(
                id,
                json!({
                    "content": [{"type": "text", "text": out.text}],
                    "isError": out.is_error,
                }),
            )
        }
        _ => error(id, METHOD_NOT_FOUND, "Method not found"),
    })
}

/// The JSON-RPC answer to bytes that were not JSON, for transports that
/// parse themselves.
pub(crate) fn parse_error() -> Value {
    error(Value::Null, PARSE, "Parse error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::research::{net::Policy, web::Limits};
    use std::sync::Arc;

    fn run() -> Run {
        web::tests_support::run(
            None,
            None,
            Arc::new(Policy::strict()),
            Limits::default(),
            &[],
        )
    }

    #[tokio::test]
    async fn initialize_list_call_round_trip() {
        let run = run();
        let init = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
        )
        .await
        .unwrap();
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            init["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER);
        let unknown = handle(
            &run,
            json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
        )
        .await
        .unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], VERSIONS[0]);
        assert_eq!(
            handle(
                &run,
                json!({"jsonrpc":"2.0","method":"notifications/initialized"})
            )
            .await,
            None
        );
        let list = handle(&run, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .await
            .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "web_search");
        assert_eq!(tools[1]["name"], "web_fetch");
        assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
        assert_eq!(tools[1]["inputSchema"]["required"], json!(["url"]));
        // No client configured: a tool-level error, not a protocol error.
        let call = handle(
            &run,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"web_search","arguments":{"query":"rust"}}}),
        )
        .await
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
        assert_eq!(call["result"]["content"][0]["type"], "text");
        assert_eq!(call["result"]["content"][0]["text"], web::NO_CLIENT);
        let refused = handle(
            &run,
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"web_fetch","arguments":{"url":"http://127.0.0.1/"}}}),
        )
        .await
        .unwrap();
        assert_eq!(refused["result"]["content"][0]["text"], web::REFUSED);
        let ping = handle(&run, json!({"jsonrpc":"2.0","id":5,"method":"ping"}))
            .await
            .unwrap();
        assert_eq!(ping["result"], json!({}));
    }

    #[tokio::test]
    async fn malformed_requests_get_json_rpc_errors() {
        let run = run();
        let code = |v: &Option<Value>| v.as_ref().unwrap()["error"]["code"].as_i64().unwrap();
        let r = handle(&run, json!([{"jsonrpc":"2.0","id":1,"method":"ping"}])).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        let r = handle(&run, json!("ping")).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        let r = handle(&run, json!({"id":1,"method":"ping"})).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        assert_eq!(r.unwrap()["id"], 1);
        let r = handle(&run, json!({"jsonrpc":"1.0","id":1,"method":"ping"})).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        let r = handle(&run, json!({"jsonrpc":"2.0","id":{"x":1},"method":"ping"})).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        assert_eq!(r.unwrap()["id"], Value::Null);
        let r = handle(&run, json!({"jsonrpc":"2.0","id":1})).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        let r = handle(&run, json!({"jsonrpc":"2.0","id":1,"method":7})).await;
        assert_eq!(code(&r), INVALID_REQUEST);
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"resources/list"}),
        )
        .await;
        assert_eq!(code(&r), METHOD_NOT_FOUND);
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":[1]}),
        )
        .await;
        assert_eq!(code(&r), INVALID_PARAMS);
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}),
        )
        .await;
        assert_eq!(code(&r), INVALID_PARAMS);
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"shell"}}),
        )
        .await;
        assert_eq!(code(&r), INVALID_PARAMS);
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"web_fetch","arguments":"x"}}),
        )
        .await;
        assert_eq!(code(&r), INVALID_PARAMS);
        // Bad tool arguments are a tool error the model can read.
        let r = handle(
            &run,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"web_fetch","arguments":{"url":5}}}),
        )
        .await
        .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], web::BAD_ARGS);
        // Unknown notifications and client responses are not answered.
        assert_eq!(
            handle(&run, json!({"jsonrpc":"2.0","method":"x/y"})).await,
            None
        );
        assert_eq!(
            handle(&run, json!({"jsonrpc":"2.0","id":9,"result":{}})).await,
            None
        );
        assert_eq!(parse_error()["error"]["code"], PARSE);
    }
}
