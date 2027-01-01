use super::*;
use crate::research::web::Limits;

fn account(kind: &'static str, id: &str) -> Account {
    Account {
        kind,
        id: id.into(),
        alias: None,
        upstream: "https://api.deepseek.com".into(),
        models: vec!["deepseek-flash".into()],
        refused: false,
    }
}

fn native() -> Child {
    Child::native(Limits::default())
}

fn client() -> Child {
    let run = web::Run::new(None, Default::default()).unwrap();
    Child::client(run, Default::default())
}

fn progress() -> Progress {
    Progress::new(tokio::sync::mpsc::channel(64).0, Default::default())
}

fn allowed(cfg: &Value) -> Vec<(String, String)> {
    cfg["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["action"].as_str().unwrap().to_owned(),
                r["effect"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The daemon's route, the only server of either mode.
fn server() -> Value {
    json!({"servers":{"research":{
        "type":"remote","url":"http://127.0.0.1:4319/research/mcp",
        "headers":{"Authorization":"Bearer {env:SF_RESEARCH_TOKEN}"},
        "codemode":false,"timeout":{"execution":300000}}}})
}

#[test]
fn native_config_allows_only_the_web_tools_through_the_host() {
    let a = account("deepseek", "deepseek");
    let cfg = config(&a, "deepseek/deepseek-flash", &native()).unwrap();
    assert_eq!(
        allowed(&cfg),
        [
            ("*".into(), "deny".into()),
            ("webfetch".into(), "ask".into()),
            ("websearch".into(), "ask".into()),
            ("research_source".into(), "allow".into())
        ]
    );
    assert_eq!(cfg["websearch"], json!({"provider":"exa"}));
    assert_eq!(cfg["mcp"], server());
    assert_eq!(
        cfg["policies"],
        json!([
            {"action":"provider.use","resource":"*","effect":"deny"},
            {"action":"provider.use","resource":"deepseek","effect":"allow"},
            {"action":"websearch.use","resource":"*","effect":"deny"},
            {"action":"websearch.use","resource":"exa","effect":"allow"},
            {"action":"mcp.use","resource":"*","effect":"deny"},
            {"action":"mcp.use","resource":"research","effect":"allow"},
        ])
    );
    // The provider is declared exactly as an ordinary run declares it.
    let ordinary = settings(&a, "deepseek/deepseek-flash", Files::Read, None).unwrap();
    assert_eq!(cfg["providers"], ordinary["providers"]);
    assert_eq!(cfg["model"], "deepseek/deepseek-flash");
    assert_eq!(
        cfg["providers"]["deepseek"]["settings"],
        json!({"apiKey":"{env:SF_PROXY_TOKEN}","baseURL":"{env:SF_PROXY_URL}/deepseek"})
    );
    let text = cfg.to_string();
    assert!(!text.contains("sfp_") && !text.contains("sfr_") && !text.contains("api.deepseek.com"));
    for tool in [
        "read", "glob", "grep", "edit", "question", "execute", "bash", "task",
    ] {
        assert!(!text.contains(&format!("\"action\":\"{tool}\"")), "{tool}");
    }
    assert!(confirm_config(&cfg, &native()));
    assert!(!confirm_config(&cfg, &client()));
}

#[test]
fn client_config_is_offline_with_one_mcp_server() {
    let a = account("ollama-cloud", "ollama-cloud");
    let cfg = config(&a, "ollama-cloud/deepseek-v4.1-flash:cloud", &client()).unwrap();
    assert_eq!(cfg["websearch"], false);
    assert_eq!(cfg["mcp"], server());
    let rules = allowed(&cfg);
    assert_eq!(rules[0], ("*".into(), "deny".into()));
    let open: Vec<_> = rules.iter().filter(|(_, e)| e != "deny").collect();
    assert_eq!(
        open,
        [
            &("research_web_search".into(), "allow".into()),
            &("research_web_fetch".into(), "allow".into()),
            &("research_source".into(), "allow".into())
        ]
    );
    for tool in ["webfetch", "websearch", "execute"] {
        assert!(rules.contains(&(tool.into(), "deny".into())), "{tool}");
    }
    assert!(confirm_config(&cfg, &client()));
    assert!(!confirm_config(&cfg, &native()));
    // Anything beyond the posture is refused before OpenCode starts.
    let mutate = |f: &dyn Fn(&mut Value)| {
        let mut c = cfg.clone();
        f(&mut c);
        confirm_config(&c, &client())
    };
    assert!(!mutate(&|c| c["permissions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"action":"read","resource":"*","effect":"allow"}))));
    assert!(!mutate(&|c| c["permissions"].as_array_mut().unwrap().push(
        json!({"action":"execute","resource":"*","effect":"ask"})
    )));
    assert!(!mutate(&|c| {
        c["permissions"].as_array_mut().unwrap().remove(0);
    }));
    assert!(!mutate(
        &|c| c["mcp"]["servers"]["research"]["codemode"] = json!(true)
    ));
    assert!(!mutate(
        &|c| c["mcp"]["servers"]["other"] = json!({"type":"local"})
    ));
    assert!(!mutate(&|c| c["websearch"] = json!(true)));
    assert!(!mutate(
        &|c| c["mcp"]["servers"]["research"]["url"] = json!("http://127.0.0.1:4320/x")
    ));
    let mut changed = config(&a, "ollama-cloud/deepseek-v4.1-flash:cloud", &native()).unwrap();
    changed["websearch"] = json!({"provider":"tavily"});
    assert!(!confirm_config(&changed, &native()));
}

#[test]
fn a_desk_gives_exactly_its_own_tools() {
    let a = account("ollama-cloud", "ollama-cloud");
    let child = Child::desk(crate::audit::tools::desk_for_tests());
    let cfg = config(&a, "ollama-cloud/kimi-k3.2-flash", &child).unwrap();
    assert_eq!((&cfg["websearch"], &cfg["mcp"]), (&json!(false), &server()));
    let own = ["research_look", "research_search", "research_finding"];
    let open: Vec<_> = allowed(&cfg)
        .into_iter()
        .filter(|(_, e)| e != "deny")
        .collect();
    assert_eq!(open, own.map(|t| (t.to_owned(), "allow".to_owned())));
    assert!(confirm_config(&cfg, &child));
    // Neither kind of research has these tools, nor this one theirs.
    for other in [native(), client()] {
        assert!(!confirm_config(&cfg, &other));
        assert!(offered(&other).iter().all(|t| !own.contains(&t.as_str())));
    }
    let mut s = Session {
        child: &child,
        native: false,
        offered: offered(&child),
        pending: HashMap::new(),
        names: HashMap::new(),
        refused: Vec::new(),
        message: None,
        text: String::new(),
    };
    for (tool, ok) in [
        ("research_look", true),
        ("research_finding", true),
        ("research_source", false),
        ("research_web_fetch", false),
        ("webfetch", false),
        ("read", false),
        ("bash", false),
    ] {
        let call = update("tool_call", json!({"toolCallId":"c","name":tool}));
        assert_eq!(s.update(&call, "ses_1", "m").is_ok(), ok, "{tool}");
    }
    let ask = request("webfetch", json!({"url":"https://example.com/"}), "c2");
    assert!(s.permission(&ask, "ses_1", &progress()).is_err());
}

#[test]
fn urls_are_screened_before_any_fetch() {
    for ok in [
        "https://example.com/",
        "http://blog.rust-lang.org/a?b=c",
        "https://93.184.215.14/",
    ] {
        assert_eq!(screen(ok), Ok(()), "{ok}");
    }
    for (bad, why) in [
        ("file:///proc/self/environ", web::BAD_URL),
        ("data:text/plain,x", web::BAD_URL),
        ("ftp://example.com/", web::BAD_URL),
        ("not a url", web::BAD_URL),
        ("https://user:pw@example.com/", web::CREDENTIALS),
        ("http://127.0.0.1:4319/research/mcp", web::REFUSED),
        ("http://127.0.0.1:4320/", web::REFUSED),
        ("http://127.1:4319/", web::REFUSED),
        ("http://2130706433:4319/", web::REFUSED),
        ("http://[::ffff:127.0.0.1]:4319/", web::REFUSED),
        ("http://[::1]/", web::REFUSED),
        ("http://localhost:4319/", web::REFUSED),
        ("http://node.tailnet.ts.net/", web::REFUSED),
        ("http://10.0.0.1/", web::REFUSED),
        ("http://100.100.100.100/", web::REFUSED),
        ("http://169.254.169.254/latest/meta-data/", web::REFUSED),
        ("https://example.com:8443/", web::PORT),
    ] {
        assert_eq!(screen(bad), Err(why), "{bad}");
    }
}

#[test]
fn exa_results_are_read_from_recorded_text() {
    // Shape from OpenCode 2.6.3 (spike fixture oc-t20-native).
    let text = "## [Rust Programming Language](https://rust-lang.org/)\n\n# Rust\n\n## Why Rust? \n\
        ### Performance\n## [Rust (programming language)](https://en.wikipedia.org/wiki/Rust_(programming_language))\n\
        Body [inline](https://inline.example/) text\n## [Bad](javascript:alert(1))\n";
    assert_eq!(
        search_hits(text),
        [
            (
                "Rust Programming Language".to_owned(),
                "https://rust-lang.org/".to_owned()
            ),
            (
                "Rust (programming language)".to_owned(),
                "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_owned()
            ),
        ]
    );
}

fn request(name: &str, input: Value, id: &str) -> Value {
    // Shape from OpenCode 2.6.3 (spike fixture oc-t5-ask).
    json!({"sessionId":"ses_1","toolCall":{"toolCallId":id,"name":name,"title":"x","kind":"fetch",
        "status":"pending","locations":[],"rawInput":input},
        "options":[{"optionId":"once","kind":"allow_once","name":"Allow once"},
            {"optionId":"always","kind":"allow_always","name":"Always allow"},
            {"optionId":"reject","kind":"reject_once","name":"Reject"}]})
}

fn update(kind: &str, fields: Value) -> Value {
    let mut u = json!({"sessionUpdate": kind});
    for (k, v) in fields.as_object().unwrap() {
        u[k] = v.clone();
    }
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_1","update":u}})
}

fn chosen(answer: &Value) -> &str {
    answer["outcome"]["optionId"].as_str().unwrap()
}

#[test]
fn permission_requests_are_counted_checked_and_refused() {
    let child = Child::native_with(Limits {
        searches: 1,
        fetches: 1,
        ..Limits::default()
    });
    let mut s = Session {
        child: &child,
        native: true,
        offered: offered(&child),
        pending: HashMap::new(),
        names: HashMap::new(),
        refused: Vec::new(),
        message: None,
        text: String::new(),
    };
    let p = progress();
    let ask =
        |s: &mut Session<'_>, name, input, id| s.permission(&request(name, input, id), "ses_1", &p);
    let a = ask(
        &mut s,
        "websearch",
        json!({"query":"latest rust release"}),
        "call_0",
    )
    .unwrap();
    assert_eq!(chosen(&a), "once");
    let a = ask(&mut s, "websearch", json!({"query":"another"}), "call_1").unwrap();
    assert_eq!(chosen(&a), "reject");
    let a = ask(
        &mut s,
        "webfetch",
        json!({"url":"http://127.0.0.1:4319/research/mcp"}),
        "call_2",
    )
    .unwrap();
    assert_eq!(chosen(&a), "reject");
    let a = ask(
        &mut s,
        "webfetch",
        json!({"url":"https://example.com/"}),
        "call_3",
    )
    .unwrap();
    assert_eq!(chosen(&a), "once");
    let a = ask(&mut s, "webfetch", json!({}), "call_4").unwrap();
    assert_eq!(chosen(&a), "reject");
    assert_eq!(s.refused, [web::BUDGET, web::REFUSED, web::BAD_ARGS]);
    // Results of allowed calls become observed sources.
    for (id, name) in [("call_0", "websearch"), ("call_3", "webfetch")] {
        s.update(
            &update(
                "tool_call",
                json!({"toolCallId":id,"name":name,"rawInput":{}}),
            ),
            "ses_1",
            "m",
        )
        .unwrap();
    }
    let hits = "## [Rust 1.100](https://blog.rust-lang.org/a)\ntext";
    let done = |id: &str, text: &str| {
        update(
            "tool_call_update",
            json!({"toolCallId":id,"status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":text}}]}),
        )
    };
    s.update(&done("call_0", hits), "ses_1", "m").unwrap();
    s.update(&done("call_3", "Example Domain"), "ses_1", "m")
        .unwrap();
    let summary = child.summary();
    assert_eq!((summary.searches, summary.fetches), (1, 1));
    let calls: Vec<_> = summary
        .calls
        .iter()
        .map(|c| (c.tool.as_str(), c.status.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("websearch", "ok"),
            ("websearch", "budget"),
            ("webfetch", "refused"),
            ("webfetch", "ok")
        ]
    );
    assert_eq!(summary.calls[0].results, Some(1));
    let seen: Vec<_> = summary
        .seen
        .iter()
        .map(|x| (x.url.as_str(), x.read))
        .collect();
    assert_eq!(
        seen,
        [
            ("https://blog.rust-lang.org/a", false),
            ("https://example.com/", true)
        ]
    );
    // A web result the host never allowed, or any other tool, is a posture failure.
    s.update(
        &update(
            "tool_call",
            json!({"toolCallId":"call_9","name":"webfetch"}),
        ),
        "ses_1",
        "m",
    )
    .unwrap();
    assert!(
        s.update(&done("call_9", "x"), "ses_1", "m")
            .unwrap_err()
            .is::<Posture>()
    );
    for tool in ["read", "bash", "execute", "question", "research_web_search"] {
        let call = update("tool_call", json!({"toolCallId":"c","name":tool}));
        assert!(
            s.update(&call, "ses_1", "m").unwrap_err().is::<Posture>(),
            "{tool}"
        );
    }
    assert!(
        ask(&mut s, "read", json!({"path":"/etc/passwd"}), "c")
            .unwrap_err()
            .is::<Posture>()
    );
    let mut odd = request("webfetch", json!({"url":"https://example.com/"}), "c");
    odd["options"] = json!([{"optionId":"always","kind":"allow_always"}]);
    assert!(s.permission(&odd, "ses_1", &p).unwrap_err().is::<Posture>());
    assert!(
        s.permission(&request("webfetch", json!({}), "c"), "ses_2", &p)
            .is_err()
    );
}

#[test]
fn client_mode_asks_nothing_and_offers_only_the_daemon_tools() {
    let p = progress();
    let client = client();
    let mut c = Session {
        child: &client,
        native: false,
        offered: offered(&client),
        pending: HashMap::new(),
        names: HashMap::new(),
        refused: Vec::new(),
        message: None,
        text: String::new(),
    };
    let ask = request("webfetch", json!({"url":"https://example.com/"}), "c2");
    assert!(c.permission(&ask, "ses_1", &p).unwrap_err().is::<Posture>());
    for tool in ["webfetch", "websearch", "execute"] {
        let call = update("tool_call", json!({"toolCallId":"c","name":tool}));
        assert!(
            c.update(&call, "ses_1", "m").unwrap_err().is::<Posture>(),
            "{tool}"
        );
    }
    let call = update(
        "tool_call",
        json!({"toolCallId":"c","name":"research_web_fetch"}),
    );
    c.update(&call, "ses_1", "m").unwrap();
    // Only this session's final message is the report.
    for (sid, id, text) in [
        ("ses_1", "m1", "Draft"),
        ("ses_2", "x", "other"),
        ("ses_1", "m2", "Final"),
    ] {
        let mut chunk = update(
            "agent_message_chunk",
            json!({"messageId":id,"content":{"type":"text","text":text}}),
        );
        chunk["params"]["sessionId"] = json!(sid);
        c.update(&chunk, "ses_1", "m").unwrap();
    }
    assert_eq!(c.text, "Final");
}
