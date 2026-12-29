use super::*;
use crate::runner::lead_tools::tests::job;
use tokio::process::Command;
use uuid::Uuid;

/// `cat` stands in for the CLI: every frame the host sends comes back.
fn echo() -> Interactive {
    let mut cmd = Command::new("cat");
    cmd.process_group(0).kill_on_drop(true);
    Interactive::spawn(&mut cmd).unwrap()
}

fn mcp(id: &str, message: Value) -> Value {
    json!({"type":"control_request","request_id":id,
        "request":{"subtype":"mcp_message","server_name":SERVER,"message":message}})
}

fn call(id: &str, rpc: i64, tool: &str, args: Value, tool_use: &str) -> Value {
    mcp(
        id,
        json!({"jsonrpc":"2.0","id":rpc,"method":"tools/call","params":{"name":tool,"arguments":args,
            "_meta":{"claudecode/toolUseId":tool_use,"progressToken":rpc}}}),
    )
}

fn permission(tool: &str, server: &str) -> Value {
    json!({"type":"control_request","request_id":"perm","request":{"subtype":"can_use_tool",
        "tool_name":tool,"display_name":tool,"input":{"query":"q"},"tool_use_id":"toolu_1",
        "mcp_server":{"name":server,"source":"sdk"}}})
}

/// The tool result inside the host's control response.
fn result(frame: &Value) -> (bool, String) {
    let answer = &frame["response"]["response"]["mcp_response"]["result"];
    (
        answer["isError"] == true,
        answer["content"][0]["text"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn later_init_accepts_a_subfolder_without_changing_permissions() {
    let scratch = tempfile::tempdir().unwrap();
    let cwd = scratch.path().canonicalize().unwrap();
    let sub = cwd.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let job = job("ask", "claude", false);
    let daemon = Daemon::new(&job);
    let session = Uuid::new_v4();
    let first = json!({"type":"system","subtype":"init","cwd":cwd,"session_id":session,
        "permissionMode":"dontAsk","additional_directories":[],"mcp_servers":daemon.servers(),
        "tools":["Bash",daemon.names()[0]]});
    let mut later = first.clone();
    later["cwd"] = json!(sub);
    let result =
        json!({"type":"result","subtype":"success","session_id":session,"result":"Continued"});
    let run = async |frames: &[&Value]| {
        // The CLI emits these frames after receiving the opening prompt.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"IFS= read -r line && printf '%s\n' "$@""#, "claude"])
            .args(frames.iter().map(|frame| frame.to_string()))
            .arg(result.to_string())
            .process_group(0)
            .kill_on_drop(true);
        let mut cli = Interactive::spawn(&mut cmd).unwrap();
        super::super::stream(
            &mut cli,
            &job,
            &cwd,
            &Progress::quiet(),
            &["Bash"],
            "dontAsk",
            &mut Daemon::new(&job),
        )
        .await
        .map(|ended| ended.event)
    };
    assert_eq!(run(&[&first, &later]).await.unwrap()["result"], "Continued");

    for (field, value) in [
        ("cwd", json!(cwd.parent().unwrap())),
        ("permissionMode", json!("default")),
        ("additional_directories", json!([sub])),
        ("mcp_servers", json!([])),
        ("tools", json!(["Bash"])),
    ] {
        let mut changed = later.clone();
        changed[field] = value;
        let err = run(&[&first, &changed]).await.unwrap_err();
        assert_eq!(err.to_string(), POSTURE, "{field}");
    }

    // The first init must still report the exact starting directory.
    let err = run(&[&later]).await.unwrap_err();
    assert_eq!(err.to_string(), POSTURE);
}

#[tokio::test]
async fn the_server_carries_exactly_the_jobs_tools() {
    let full = Daemon::new(&job("ask", "claude", true));
    assert_eq!(
        full.names(),
        [
            "mcp__subfloor__subfloor_docs",
            "mcp__subfloor__research",
            "mcp__subfloor__research_result"
        ]
    );
    assert_eq!(full.servers(), sdk::listed(SERVER));
    let settings: Value = serde_json::from_str(&full.settings(&[])).unwrap();
    assert_eq!(
        settings,
        json!({"disableAllHooks":true,"autoMemoryEnabled":false,
            "attribution":{"commit":"","pr":"","sessionUrl":false},"permissions":{"allow":full.names()}})
    );
    let review = Daemon::new(&job("review", "claude", false));
    assert_eq!(review.names(), ["mcp__subfloor__subfloor_docs"]);
    // No tools: no server, no allow rules, the old posture.
    let none = Daemon::new(&job("snapshot", "claude", true));
    assert!(!none.offered() && none.names().is_empty());
    assert_eq!(none.servers(), json!([]));
    assert_eq!(
        none.settings(&[]),
        r#"{"attribution":{"commit":"","pr":"","sessionUrl":false},"autoMemoryEnabled":false,"disableAllHooks":true}"#
    );

    let init = |tools: Value, servers: Value| json!({"tools":tools,"mcp_servers":servers});
    let names = json!(full.names());
    let with_files = json!([
        "Read",
        "mcp__subfloor__research_result",
        "Glob",
        "mcp__subfloor__subfloor_docs",
        "mcp__subfloor__research"
    ]);
    assert!(full.listed(&init(names.clone(), sdk::listed(SERVER))));
    assert!(full.listed(&init(with_files, sdk::listed(SERVER))));
    assert!(!full.listed(&init(names.clone(), json!([]))));
    assert!(!full.listed(&init(
        json!(["mcp__subfloor__subfloor_docs"]),
        sdk::listed(SERVER)
    )));
    let mut extra = full.names().to_vec();
    extra.push("mcp__other__tool".into());
    assert!(!full.listed(&init(json!(extra), sdk::listed(SERVER))));
    let two = json!([{"name":"subfloor","status":"connected","source":"sdk"},
        {"name":"other","status":"connected","source":"sdk"}]);
    assert!(!full.listed(&init(names.clone(), two)));
    let failed = json!([{"name":"subfloor","status":"failed","source":"sdk"}]);
    assert!(!full.listed(&init(names, failed)));
    assert!(none.listed(&init(json!(["Read"]), json!([]))));
}

#[tokio::test]
async fn the_host_answers_the_handshake_calls_and_permissions() {
    let progress = Progress::quiet();
    let mut cli = echo();
    let mut daemon = Daemon::new(&job("ask", "claude", false));
    let hello = mcp(
        "m1",
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
    );
    assert!(
        daemon
            .control(&mut cli, &hello, false, &progress)
            .await
            .unwrap()
    );
    let reply = cli.recv().await.unwrap();
    assert_eq!(reply["response"]["request_id"], "m1");
    assert_eq!(
        reply["response"]["response"]["mcp_response"]["result"]["serverInfo"]["name"],
        SERVER
    );
    let note = mcp(
        "m2",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    assert!(
        daemon
            .control(&mut cli, &note, false, &progress)
            .await
            .unwrap()
    );
    assert_eq!(cli.recv().await.unwrap()["response"]["request_id"], "m2");
    let list = mcp("m3", json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    assert!(
        daemon
            .control(&mut cli, &list, false, &progress)
            .await
            .unwrap()
    );
    let listed = cli.recv().await.unwrap();
    let tools = &listed["response"]["response"]["mcp_response"]["result"]["tools"];
    assert_eq!(tools.as_array().unwrap().len(), 1);
    assert_eq!(tools[0]["name"], "subfloor_docs");
    assert_eq!(
        tools[0]["inputSchema"],
        crate::runner::documentation::schema()
    );

    // No tool before init confirmed the posture.
    let lookup = json!({"query":"first run"});
    let early = call("c0", 2, "subfloor_docs", lookup.clone(), "toolu_0");
    let err = daemon
        .control(&mut cli, &early, false, &progress)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), POSTURE);

    let first = call("c1", 3, "subfloor_docs", lookup.clone(), "toolu_1");
    assert!(
        daemon
            .control(&mut cli, &first, true, &progress)
            .await
            .unwrap()
    );
    let frame = cli.recv().await.unwrap();
    assert_eq!(frame["response"]["request_id"], "c1");
    assert_eq!(frame["response"]["response"]["mcp_response"]["id"], 3);
    let (error, text) = result(&frame);
    assert!(!error && text.contains("start-the-server-and-connect-an-account"));
    // The same tool use again: refused, not looked up twice.
    let again = call("c2", 4, "subfloor_docs", lookup, "toolu_1");
    assert!(
        daemon
            .control(&mut cli, &again, true, &progress)
            .await
            .unwrap()
    );
    let (error, text) = result(&cli.recv().await.unwrap());
    assert!(error && text == crate::runner::lead_tools::REFUSED);

    // A tool this job was not offered stops the run.
    let research = call("c3", 5, "research", json!({"question":"Q"}), "toolu_2");
    let err = daemon
        .control(&mut cli, &research, true, &progress)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), UNOFFERED);
    let other = json!({"type":"control_request","request_id":"x",
        "request":{"subtype":"mcp_message","server_name":"other","message":{}}});
    assert!(
        daemon
            .control(&mut cli, &other, true, &progress)
            .await
            .is_err()
    );

    // Permission for its own tool is the host's; another MCP tool stops the
    // run; built-in tools go the ordinary way.
    let allow = permission("mcp__subfloor__subfloor_docs", SERVER);
    assert!(
        daemon
            .control(&mut cli, &allow, true, &progress)
            .await
            .unwrap()
    );
    let frame = cli.recv().await.unwrap();
    assert_eq!(
        frame["response"]["response"],
        json!({"behavior":"allow","updatedInput":{"query":"q"}})
    );
    for (tool, server) in [
        ("mcp__subfloor__research", SERVER),
        ("mcp__subfloor__subfloor_docs", "other"),
        ("mcp__other__subfloor_docs", "other"),
    ] {
        let err = daemon
            .control(&mut cli, &permission(tool, server), true, &progress)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), UNOFFERED, "{tool}");
    }
    let early = daemon
        .control(&mut cli, &allow, false, &progress)
        .await
        .unwrap_err();
    assert_eq!(early.to_string(), POSTURE);
    assert!(
        !daemon
            .control(&mut cli, &permission("Read", SERVER), true, &progress)
            .await
            .unwrap()
    );

    // A job without tools has no server: any MCP traffic stops the run.
    let mut none = Daemon::new(&job("snapshot", "claude", false));
    let err = none
        .control(&mut cli, &list, false, &progress)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), UNOFFERED);
}

#[tokio::test]
async fn a_research_call_stays_open_beside_the_stream() {
    let progress = Progress::quiet();
    let mut cli = echo();
    let mut daemon = Daemon::new(&job("ask", "claude", true));
    let bad = call("c1", 7, "research_result", json!({}), "toolu_r");
    assert!(
        daemon
            .control(&mut cli, &bad, true, &progress)
            .await
            .unwrap()
    );
    assert!(daemon.busy() && daemon.opened(&json!("c1")));
    // A second call goes on beside it.
    let second = call("c2", 8, "subfloor_docs", json!({"query":"jobs"}), "toolu_d");
    assert!(
        daemon
            .control(&mut cli, &second, true, &progress)
            .await
            .unwrap()
    );
    let (error, text) = result(&cli.recv().await.unwrap());
    assert!(!error && text.contains("/help/"), "{text}");
    let frame = daemon.finished().await;
    assert!(!daemon.busy());
    assert_eq!(frame["response"]["request_id"], "c1");
    assert_eq!(frame["response"]["response"]["mcp_response"]["id"], 7);
    assert_eq!(
        result(&frame),
        (
            true,
            format!(
                "Send id, and optionally wait_seconds from 0 to 240 and page from 1.\n{}",
                crate::helpers::DIRECTION
            )
        )
    );
    // The CLI may cancel an open call; the call is dropped.
    let held = call("c3", 9, "research_result", json!({}), "toolu_s");
    assert!(
        daemon
            .control(&mut cli, &held, true, &progress)
            .await
            .unwrap()
    );
    daemon.cancel(&json!("other"));
    assert!(daemon.busy());
    daemon.cancel(&json!("c3"));
    assert!(!daemon.busy());
    // An interrupted message leaves no open call behind.
    let held = call("c4", 10, "research_result", json!({}), "toolu_t");
    assert!(
        daemon
            .control(&mut cli, &held, true, &progress)
            .await
            .unwrap()
    );
    daemon.abandon();
    assert!(!daemon.busy());
}

#[tokio::test]
async fn initialize_fails_closed_when_the_cli_refuses_it() {
    // `cat` returns the initialize request itself; the host cannot answer
    // it and the CLI's "response" is that error.
    let progress = Progress::quiet();
    let mut cli = echo();
    let mut daemon = Daemon::new(&job("ask", "claude", false));
    let mut early = Early {
        daemon: &mut daemon,
        progress: &progress,
    };
    let err = sdk::initialize(&mut cli, Some(SERVER), &mut early, || {
        anyhow::anyhow!(UNCONNECTED)
    })
    .await
    .unwrap_err();
    assert_eq!(err.to_string(), UNCONNECTED);
}
