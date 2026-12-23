use super::*;
use crate::{App, Config, connections::Access, research::tool::Grant};
use clap::Parser;
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

/// An App whose database is never reached.
fn app() -> App {
    App {
        cfg: Arc::new(Config::parse_from(["subfloord", "--state", "/nonexistent"])),
        db: PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1:1/none")
            .unwrap(),
        events: broadcast::channel(4).0,
        input: Arc::default(),
        permissions: watch::channel(()).0,
        markdown: Arc::default(),
        access: Arc::new(std::sync::RwLock::new(Access {
            owner: "local".into(),
            host: None,
            port: None,
            operators: false,
        })),
        harness: Arc::default(),
    }
}

pub(crate) fn job(kind: &str, provider: &str, research: bool) -> Job {
    let grant = research.then(|| {
        Grant::new(
            &app(),
            "local",
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            Some(Uuid::from_u128(3)),
            provider,
        )
    });
    Job {
        bot_pr: false,
        mixed: None,
        inbox: None,
        background: None,
        profile: None,
        repo: Default::default(),
        worktree: Default::default(),
        kind: kind.into(),
        prompt: String::new(),
        verify: None,
        named_checks: None,
        remote: None,
        packs: Vec::new(),
        provider: provider.into(),
        session: None,
        codex: Default::default(),
        claude: Default::default(),
        opencode: None,
        model: None,
        effort: None,
        timeout: Some(Duration::from_secs(1)),
        research: None,
        lead_research: grant,
        records: None,
        machines: None,
        browser: None,
        commands: Default::default(),
        scope: Vec::new(),
        full: None,
    }
}

fn ready(answer: Answer) -> Reply {
    match answer {
        Answer::Ready(reply) => reply,
        Answer::Pending(_) => panic!("expected an immediate answer"),
    }
}

#[tokio::test]
async fn each_job_gets_exactly_its_tools_on_every_harness() {
    for provider in ["codex", "claude", "opencode"] {
        for kind in ["ask", "build", "sprint", "ops"] {
            let tools = LeadTools::new(&job(kind, provider, true));
            assert_eq!(
                tools.names(),
                ["subfloor_docs", "research", "research_result"],
                "{provider} {kind}"
            );
            assert!(tools.any() && tools.handles("research") && tools.handles("subfloor_docs"));
        }
        // REV: the manual only, even with a stray grant.
        let review = LeadTools::new(&job("review", provider, true));
        assert_eq!(review.names(), ["subfloor_docs"]);
        assert!(!review.handles("research") && !review.handles("research_result"));
        // No grant: the manual only.
        assert_eq!(
            LeadTools::new(&job("ask", provider, false)).names(),
            ["subfloor_docs"]
        );
        for kind in ["snapshot", "consultation", "research"] {
            let none = LeadTools::new(&job(kind, provider, true));
            assert!(!none.any() && none.specs().is_empty(), "{kind}");
            assert!(!none.handles("subfloor_docs"));
        }
    }
    // A harness without a transport: no research, whatever the grant.
    assert_eq!(
        LeadTools::new(&job("ask", "helper", true)).names(),
        ["subfloor_docs"]
    );
    let specs = LeadTools::new(&job("ask", "claude", true)).specs();
    assert_eq!(
        specs[0].description,
        "Read Subfloor guides by topic or page#section. Cite the returned help link. Up to 6 calls per turn. No secrets."
    );
    assert_eq!(specs[0].schema["required"], serde_json::json!(["query"]));
    let research = tool::specs();
    for (spec, shared) in specs[1..].iter().zip(&research) {
        assert_eq!(spec.description, shared.description);
        assert_eq!(spec.schema, shared.schema);
    }
}

#[test]
fn guide_lookups_are_limited_and_never_replayed() {
    let progress = Progress::quiet();
    let mut tools = LeadTools::new(&job("ask", "claude", false));
    let query = serde_json::json!({"query":"first run"});
    let mut call = |args: &Value, fresh, busy| {
        tools
            .call("subfloor_docs", "c", args.clone(), fresh, busy, &progress)
            .map(ready)
    };
    let first = call(&query, true, false).unwrap();
    assert!(
        first.ok
            && first
                .text
                .contains("workspace.html#start-the-server-and-connect-an-account"),
        "{first:?}"
    );
    assert!(first.text.len() <= 4096);
    assert_eq!(call(&query, false, false).unwrap().text, REFUSED);
    assert_eq!(call(&query, true, true).unwrap().text, REFUSED);
    let bad = call(&serde_json::json!({"query":"x","path":"/etc"}), true, false).unwrap();
    assert_eq!(
        (bad.ok, bad.text.as_str()),
        (false, documentation::ARGUMENTS)
    );
    // Refused calls count: the sixth is still answered, the seventh is not.
    assert!(call(&query, true, false).unwrap().ok);
    assert!(call(&query, true, false).unwrap().ok);
    let over = call(&query, true, false).unwrap();
    assert_eq!(
        (over.ok, over.text.as_str()),
        (false, documentation::LIMITED)
    );
    for _ in 8..=MAX_REQUESTS {
        assert!(!call(&query, true, false).unwrap().ok);
    }
    assert!(call(&query, true, false).is_err());
}

#[tokio::test]
async fn research_calls_replay_refuse_while_busy_and_run_alone() {
    let progress = Progress::quiet();
    let mut tools = LeadTools::new(&job("build", "claude", true));
    let args = serde_json::json!({"question":"Q"});
    // A replayed id with no first answer yet is refused, never started.
    let replay = ready(
        tools
            .call("research", "r1", args.clone(), false, false, &progress)
            .unwrap(),
    );
    assert_eq!(replay.text, "Duplicate research request refused.");
    let busy = ready(
        tools
            .call("research", "r2", args.clone(), true, true, &progress)
            .unwrap(),
    );
    assert_eq!(busy.text, REFUSED);
    // A fresh call is pending; bad fields fail before any run starts.
    let Answer::Pending(pending) = tools
        .call(
            "research_result",
            "r3",
            serde_json::json!({}),
            true,
            false,
            &progress,
        )
        .unwrap()
    else {
        panic!("expected a pending call");
    };
    let reply = pending.await;
    assert_eq!(
        (reply.ok, reply.text.as_str()),
        (false, "Send id, and optionally wait_seconds from 0 to 240.")
    );
    // Its replay is the first answer.
    let again = ready(
        tools
            .call("research_result", "r3", args, false, false, &progress)
            .unwrap(),
    );
    assert_eq!(again, reply);
    // A tool this turn was not offered is refused.
    let mut docs_only = LeadTools::new(&job("review", "claude", true));
    let refused = ready(
        docs_only
            .call("research", "r4", Value::Null, true, false, &progress)
            .unwrap(),
    );
    assert_eq!(refused.text, REFUSED);
}
