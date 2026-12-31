//! MCP JSON-RPC for the daemon's tool servers, without a transport: the
//! research web tools (`handle`), fed from Claude control messages
//! (`mcp_message`) and the OpenCode forwarder's HTTP route, and the lead
//! tools Claude Code reaches the same way (`parse`). One request in, at most
//! one response out; notifications get none.
use super::child::Child;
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
pub(crate) async fn handle(child: &Child, request: Value) -> Option<Value> {
    match parse(request, SERVER, || child.tools(), |name| child.offers(name)) {
        Message::Answer(answer) => answer,
        Message::Call(call) => {
            let out = child.call(&call.name, &call.arguments).await;
            Some(reply_result(
                call.id,
                &super::tool::Reply {
                    ok: !out.is_error,
                    text: out.text,
                    images: out.images,
                },
            ))
        }
    }
}

/// One checked JSON-RPC message for a tool server.
#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    /// The answer to send, `None` for notifications and responses.
    Answer(Option<Value>),
    /// A `tools/call` of a known tool, to run and answer with `tool_result`.
    Call(Call),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Call {
    pub id: Value,
    pub name: String,
    /// Always an object.
    pub arguments: Value,
    /// The request's `_meta`, `Null` when absent.
    pub meta: Value,
}

/// The JSON-RPC envelope every daemon tool server shares: `initialize` as
/// `server`, `ping`, `tools/list` with `tools()`, and `tools/call` of a
/// name `known` accepts. Answers everything but a valid call.
pub(crate) fn parse(
    request: Value,
    server: &str,
    tools: impl FnOnce() -> Value,
    known: impl Fn(&str) -> bool,
) -> Message {
    let Value::Object(msg) = request else {
        // Batches were removed from MCP in 2025-06-18.
        return Message::Answer(Some(error(Value::Null, INVALID_REQUEST, "Invalid Request")));
    };
    // A valid id is a string or an integer; anything else cannot be echoed.
    let id = match msg.get("id") {
        None => None,
        Some(v @ (Value::String(_) | Value::Number(_))) => Some(v.clone()),
        Some(_) => {
            return Message::Answer(Some(error(Value::Null, INVALID_REQUEST, "Invalid Request")));
        }
    };
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Message::Answer(Some(error(
            id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "Invalid Request",
        )));
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // A response from the client (result or error) needs no answer.
        if id.is_some() && (msg.contains_key("result") || msg.contains_key("error")) {
            return Message::Answer(None);
        }
        return Message::Answer(Some(error(
            id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "Invalid Request",
        )));
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    if !matches!(params, Value::Object(_) | Value::Null) {
        return Message::Answer(id.map(|id| error(id, INVALID_PARAMS, "Invalid params")));
    }
    // Notifications (no id) are never answered.
    let Some(id) = id else {
        return Message::Answer(None);
    };
    Message::Answer(Some(match method {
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
                    "serverInfo": {"name": server, "version": env!("CARGO_PKG_VERSION")},
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools": tools()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Message::Answer(Some(error(id, INVALID_PARAMS, "Invalid params")));
            };
            if !known(name) {
                return Message::Answer(Some(error(id, INVALID_PARAMS, "Unknown tool")));
            }
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(a @ Value::Object(_)) => a.clone(),
                Some(_) => {
                    return Message::Answer(Some(error(id, INVALID_PARAMS, "Invalid params")));
                }
            };
            return Message::Call(Call {
                id,
                name: name.to_owned(),
                arguments,
                meta: params.get("_meta").cloned().unwrap_or(Value::Null),
            });
        }
        _ => error(id, METHOD_NOT_FOUND, "Method not found"),
    }))
}

/// A lead tool's answer to a `tools/call`: its text, then its pictures.
pub(crate) fn reply_result(id: Value, reply: &super::tool::Reply) -> Value {
    let mut value = tool_result(id, &reply.text, !reply.ok);
    if let Some(content) = value["result"]["content"].as_array_mut() {
        content.extend(
            reply.images.iter().map(
                |data| json!({"type":"image","data":data,"mimeType":crate::relay::kind(data)}),
            ),
        );
    }
    value
}

/// The answer to a `tools/call`: one text block, a tool error when `is_error`.
pub(crate) fn tool_result(id: Value, text: &str, is_error: bool) -> Value {
    result(
        id,
        json!({
            "content": [{"type": "text", "text": text}],
            "isError": is_error,
        }),
    )
}

/// The JSON-RPC answer to bytes that were not JSON, for transports that
/// parse themselves.
pub(crate) fn parse_error() -> Value {
    error(Value::Null, PARSE, "Parse error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::research::{net::Policy, web, web::Limits};
    use std::sync::Arc;

    fn run() -> Child {
        let run = web::tests_support::run(
            None,
            None,
            Arc::new(Policy::strict()),
            Limits::default(),
            &[],
        );
        Child::client(run, Limits::default())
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
        assert_eq!(tools.len(), 3);
        assert_eq!(tools[2]["name"], "source");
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

    #[test]
    fn other_servers_share_the_envelope() {
        let tools = || json!([{"name":"subfloor_docs"}]);
        let known = |name: &str| name == "subfloor_docs";
        let hello = json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}});
        let Message::Answer(Some(answer)) = parse(hello, "subfloor", tools, known) else {
            panic!("initialize is answered");
        };
        assert_eq!(answer["result"]["serverInfo"]["name"], "subfloor");
        let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        let Message::Answer(Some(answer)) = parse(list, "subfloor", tools, known) else {
            panic!("tools/list is answered");
        };
        assert_eq!(answer["result"]["tools"], tools());
        let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"subfloor_docs","arguments":{"query":"jobs"},
            "_meta":{"claudecode/toolUseId":"toolu_1"}}});
        assert_eq!(
            parse(call, "subfloor", tools, known),
            Message::Call(Call {
                id: json!(2),
                name: "subfloor_docs".into(),
                arguments: json!({"query":"jobs"}),
                meta: json!({"claudecode/toolUseId":"toolu_1"}),
            })
        );
        let bare =
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"subfloor_docs"}});
        let Message::Call(call) = parse(bare, "subfloor", tools, known) else {
            panic!("a call without arguments is a call");
        };
        assert_eq!((call.arguments, call.meta), (json!({}), Value::Null));
        let other =
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"web_fetch"}});
        let Message::Answer(Some(answer)) = parse(other, "subfloor", tools, known) else {
            panic!("an unknown tool is answered");
        };
        assert_eq!(answer["error"]["message"], "Unknown tool");
        assert_eq!(
            tool_result(json!(5), "text", true),
            json!({"jsonrpc":"2.0","id":5,"result":{"content":[{"type":"text","text":"text"}],"isError":true}})
        );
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
