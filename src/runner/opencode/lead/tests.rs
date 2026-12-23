use super::*;
use crate::{
    runner::{
        lead_tools::tests::job,
        opencode::sandbox::{Files, settings},
    },
    vault::accounts::Account,
};

fn account() -> Account {
    Account {
        kind: "openai-compatible",
        id: "demo".into(),
        alias: Some("demo".into()),
        upstream: "https://upstream.example.test/v1".into(),
        models: vec!["m-1".into()],
        refused: false,
    }
}

/// An ordinary run's config before the lead tools are added.
fn base(ask: bool, interactive: bool) -> Value {
    settings(
        &account(),
        "demo/m-1",
        if ask { Files::Read } else { Files::Edit },
        interactive,
        None,
    )
    .unwrap()
}

/// The route's server and its run side, without a key proxy.
fn attach(daemon: &mut Daemon) -> Arc<Server> {
    let (calls, received) = mpsc::channel(8);
    let server = Arc::new(Server {
        tools: daemon.listing(),
        calls,
    });
    daemon.server = Some(server.clone());
    daemon.calls = Some(received);
    server
}

fn rpc(id: Value, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

fn call(id: i64, tool: &str, args: Value) -> Value {
    rpc(
        json!(id),
        "tools/call",
        json!({"name":tool,"arguments":args,
            "_meta":{"ai.opencode/sessionID":"ses_1","progressToken":id}}),
    )
}

/// The text of a tool result and whether it is an error.
fn text(answer: &Value) -> (bool, String) {
    let result = &answer["result"];
    (
        result["isError"] == true,
        result["content"][0]["text"].as_str().unwrap().to_owned(),
    )
}

/// Send `message` through the route's server while the run serves it.
async fn exchange(daemon: &mut Daemon, server: &Arc<Server>, message: Value) -> Value {
    let progress = Progress::quiet();
    let server = server.clone();
    let answer = tokio::spawn(async move { server.answer(message).await });
    while !answer.is_finished() {
        tokio::select! {
            served = daemon.serve(&progress) => served.unwrap(),
            () = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
    answer.await.unwrap().unwrap()
}

#[tokio::test]
async fn the_config_carries_exactly_the_jobs_tools() {
    let full = Daemon::new(&job("ask", "opencode", true));
    assert_eq!(
        full.names,
        [
            "subfloor_subfloor_docs",
            "subfloor_research",
            "subfloor_research_result"
        ]
    );
    let ordinary = base(true, true);
    let mut cfg = ordinary.clone();
    full.configure(&mut cfg);
    assert_eq!(
        cfg["mcp"],
        json!({"servers":{"subfloor":{"type":"remote","url":"http://127.0.0.1:4319/subfloor/mcp",
            "headers":{"Authorization":"Bearer {env:SF_TOOLS_TOKEN}"},"codemode":false,
            "timeout":{"execution":300_000}}}})
    );
    let rules = cfg["permissions"].as_array().unwrap();
    assert_eq!(
        rules[0],
        json!({"action":"*","resource":"*","effect":"deny"})
    );
    let added: Vec<_> = rules[ordinary["permissions"].as_array().unwrap().len()..].to_vec();
    assert_eq!(
        added,
        [
            json!({"action":"subfloor_subfloor_docs","resource":"*","effect":"allow"}),
            json!({"action":"subfloor_research","resource":"*","effect":"allow"}),
            json!({"action":"subfloor_research_result","resource":"*","effect":"allow"}),
            json!({"action":"execute","resource":"*","effect":"deny"}),
        ]
    );
    let policies = cfg["policies"].as_array().unwrap();
    assert_eq!(
        policies[2..],
        [
            json!({"action":"mcp.use","resource":"*","effect":"deny"}),
            json!({"action":"mcp.use","resource":"subfloor","effect":"allow"}),
        ]
    );
    // The token is named, never written.
    assert!(!cfg.to_string().contains("sfl_") && !cfg.to_string().contains("sfp_"));
    assert!(full.confirm(&cfg, &ordinary));
    // Anything else read back is a posture failure.
    let tampers: [fn(&mut Value); 5] = [
        |c: &mut Value| c["mcp"]["servers"]["subfloor"]["codemode"] = json!(true),
        |c: &mut Value| c["mcp"]["servers"]["other"] = json!({"type":"local"}),
        |c: &mut Value| {
            c["permissions"]
                .as_array_mut()
                .unwrap()
                .push(json!({"action":"subfloor_*","resource":"*","effect":"allow"}));
        },
        |c: &mut Value| {
            c["permissions"]
                .as_array_mut()
                .unwrap()
                .push(json!({"action":"execute","resource":"*","effect":"allow"}));
        },
        |c: &mut Value| {
            c["mcp"]["servers"]["subfloor"]["url"] = json!("http://127.0.0.1:4319/research/mcp")
        },
    ];
    for tamper in tampers {
        let mut bad = cfg.clone();
        tamper(&mut bad);
        assert!(!full.confirm(&bad, &ordinary));
    }
    // REV: the manual only.
    let review = Daemon::new(&job("review", "opencode", true));
    assert_eq!(review.names, ["subfloor_subfloor_docs"]);
    let mut cfg = base(false, false);
    review.configure(&mut cfg);
    let open: Vec<_> = cfg["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"].as_str().unwrap().starts_with("subfloor_"))
        .collect();
    assert_eq!(open.len(), 1);
}

#[tokio::test]
async fn runs_without_tools_keep_their_config_byte_for_byte() {
    for kind in ["snapshot", "consultation"] {
        let none = Daemon::new(&job(kind, "opencode", true));
        assert!(!none.offered() && none.names.is_empty());
        for (ask, interactive) in [(true, true), (false, false), (true, false)] {
            let ordinary = base(ask, interactive);
            let mut cfg = ordinary.clone();
            none.configure(&mut cfg);
            assert_eq!(
                serde_json::to_vec(&cfg).unwrap(),
                serde_json::to_vec(&ordinary).unwrap()
            );
            assert!(none.confirm(&cfg, &ordinary));
            let mut extra = ordinary.clone();
            Daemon::new(&job("ask", "opencode", false)).configure(&mut extra);
            assert!(!none.confirm(&extra, &ordinary));
        }
        // No lease, no token, nothing to wait for.
        let mut none = none;
        none.open("local", Some(Duration::from_secs(1))).unwrap();
        assert!(none.token().is_none() && none.lease.is_none());
        none.ready().await.unwrap();
    }
}

#[tokio::test]
async fn the_route_answers_the_handshake_without_the_run() {
    let mut daemon = Daemon::new(&job("ask", "opencode", false));
    let server = attach(&mut daemon);
    let discover = rpc(
        json!("server-discover-probe-1"),
        "server/discover",
        json!({}),
    );
    assert_eq!(
        server.answer(discover).await.unwrap()["error"]["code"],
        -32601
    );
    let init = rpc(
        json!(0),
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},
            "clientInfo":{"name":"opencode","version":"2.6.3"}}),
    );
    let hello = server.answer(init).await.unwrap();
    assert_eq!(hello["result"]["serverInfo"]["name"], SERVER);
    let note = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    assert_eq!(server.answer(note).await, None);
    let list = server
        .answer(rpc(json!(1), "tools/list", json!({})))
        .await
        .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "subfloor_docs");
    assert_eq!(
        tools[0]["description"],
        crate::runner::documentation::description()
    );
    assert_eq!(
        tools[0]["inputSchema"],
        crate::runner::documentation::schema()
    );
    // Listed and quiet: the prompt may go.
    daemon.settle(true).unwrap();
    assert_eq!(daemon.settle(false).unwrap_err().to_string(), UNCONNECTED);
}

#[tokio::test]
async fn a_call_before_the_prompt_stops_the_run() {
    let mut daemon = Daemon::new(&job("ask", "opencode", false));
    let server = attach(&mut daemon);
    let early = tokio::spawn(async move {
        server
            .answer(call(2, "subfloor_docs", json!({"query":"jobs"})))
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(daemon.settle(true).unwrap_err().to_string(), POSTURE);
    drop(daemon);
    // The waiting call is refused when the run goes away.
    let (error, said) = text(&early.await.unwrap().unwrap());
    assert!(error && said == lead_tools::REFUSED);
}

#[tokio::test]
async fn guide_lookups_share_the_limits_and_replies() {
    let mut daemon = Daemon::new(&job("ask", "opencode", false));
    let server = attach(&mut daemon);
    let lookup = json!({"query":"first run"});
    let (error, first) = text(
        &exchange(
            &mut daemon,
            &server,
            call(2, "subfloor_docs", lookup.clone()),
        )
        .await,
    );
    assert!(!error && first.contains("/help/"), "{first}");
    // A repeated JSON-RPC id is a replay: refused, never looked up again.
    let again = exchange(
        &mut daemon,
        &server,
        call(2, "subfloor_docs", lookup.clone()),
    )
    .await;
    assert_eq!(text(&again), (true, lead_tools::REFUSED.to_owned()));
    let bad = exchange(
        &mut daemon,
        &server,
        call(3, "subfloor_docs", json!({"query":"jobs","path":"/etc"})),
    )
    .await;
    assert_eq!(
        text(&bad),
        (true, crate::runner::documentation::ARGUMENTS.to_owned())
    );
    for id in 4..7 {
        let reply = exchange(
            &mut daemon,
            &server,
            call(id, "subfloor_docs", lookup.clone()),
        )
        .await;
        assert!(!text(&reply).0, "{id}");
    }
    let limited = exchange(&mut daemon, &server, call(7, "subfloor_docs", lookup)).await;
    assert_eq!(
        text(&limited),
        (true, crate::runner::documentation::LIMITED.to_owned())
    );
    // Research is not this job's: the run stops.
    let progress = Progress::quiet();
    let server2 = server.clone();
    let forged = tokio::spawn(async move {
        server2
            .answer(call(9, "research", json!({"question":"Is this offered?"})))
            .await
    });
    let err = daemon.serve(&progress).await.unwrap_err();
    assert_eq!(err.to_string(), UNOFFERED);
    drop(daemon);
    assert!(text(&forged.await.unwrap().unwrap()).0);
}

#[tokio::test]
async fn a_research_call_stays_open_beside_the_stream() {
    let progress = Progress::quiet();
    let mut daemon = Daemon::new(&job("ask", "opencode", true));
    let server = attach(&mut daemon);
    let send = |message: Value| {
        let server = server.clone();
        tokio::spawn(async move { server.answer(message).await.unwrap() })
    };
    let queued = || tokio::time::sleep(Duration::from_millis(50));
    // Bad arguments still go through the open-call path.
    let held = send(call(7, "research_result", json!({})));
    queued().await;
    daemon.serve(&progress).await.unwrap();
    assert!(daemon.open.as_ref().is_some_and(|o| o.rpc == json!(7)));
    // A second call while it is open is refused at once.
    let second = send(call(8, "subfloor_docs", json!({"query":"jobs"})));
    queued().await;
    daemon.serve(&progress).await.unwrap();
    assert_eq!(
        text(&second.await.unwrap()),
        (true, lead_tools::REFUSED.to_owned())
    );
    daemon.serve(&progress).await.unwrap();
    assert!(daemon.open.is_none());
    let answer = held.await.unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(
        text(&answer),
        (
            true,
            "Send id, and optionally wait_seconds from 0 to 240.".to_owned()
        )
    );
    // OpenCode cancels an open call when it times out; a later answer has
    // nowhere to go and the run carries on.
    let held = send(call(9, "research_result", json!({})));
    queued().await;
    daemon.serve(&progress).await.unwrap();
    let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled",
        "params":{"requestId":9,"reason":"SdkError: Request timed out"}});
    assert_eq!(server.answer(cancel).await, None);
    daemon.serve(&progress).await.unwrap();
    assert!(daemon.open.is_none());
    assert_eq!(
        text(&held.await.unwrap()),
        (true, lead_tools::REFUSED.to_owned())
    );
    // The prompt ended: nothing stays open.
    let held = send(call(10, "research_result", json!({})));
    queued().await;
    daemon.serve(&progress).await.unwrap();
    daemon.abandon();
    assert!(daemon.open.is_none() && text(&held.await.unwrap()).0);
}

#[tokio::test]
async fn only_offered_subfloor_tools_may_appear_in_the_stream() {
    let review = Daemon::new(&job("review", "opencode", true));
    let tool_call = |name: &str| {
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_1",
            "update":{"sessionUpdate":"tool_call","toolCallId":"call_0","name":name,"status":"pending"}}})
    };
    review.screen(&tool_call("subfloor_subfloor_docs")).unwrap();
    review.screen(&tool_call("read")).unwrap();
    review.screen(&tool_call("invalid")).unwrap();
    for name in [
        "subfloor_research",
        "subfloor_research_result",
        "subfloor_other",
    ] {
        assert_eq!(
            review.screen(&tool_call(name)).unwrap_err().to_string(),
            UNOFFERED
        );
    }
}

#[test]
fn fixed_messages_are_one_short_sentence() {
    for message in [UNOFFERED, UNCONNECTED, POSTURE] {
        assert!(message.starts_with("OpenCode ") && message.ends_with('.'));
        assert_eq!(message.matches(". ").count(), 0, "{message}");
    }
}
