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
        )
    });
    Job {
        closing: false,
        bot_pr: false,
        mixed: None,
        inbox: None,
        background: None,
        marks: None,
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
        verifying: false,
        browser: None,
        questions: None,
        commands: Default::default(),
        scope: Vec::new(),
        full: None,
        pictures: Vec::new(),
        rules: None,
        author: None,
        test_files: None,
        schema: None,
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
        for kind in ["ask", "build", "sprint", "review", "ops"] {
            let tools = LeadTools::new(&job(kind, provider, true));
            assert_eq!(
                tools.names(),
                ["subfloor_docs", "research", "research_result"],
                "{provider} {kind}"
            );
            assert!(tools.any() && tools.handles("research") && tools.handles("subfloor_docs"));
        }
        // No grant: the manual only.
        let none = LeadTools::new(&job("review", provider, false));
        assert_eq!(none.names(), ["subfloor_docs"]);
        assert!(!none.handles("research") && !none.handles("research_result"));
        for kind in ["snapshot", "research"] {
            let none = LeadTools::new(&job(kind, provider, true));
            assert!(!none.any() && none.specs().is_empty(), "{kind}");
            assert!(!none.handles("subfloor_docs"));
        }
    }
    let specs = LeadTools::new(&job("ask", "claude", true)).specs();
    assert_eq!(
        specs[0].description,
        "Read Subfloor guides by topic or page#section. Cite the returned help link. No secrets."
    );
    assert_eq!(specs[0].schema["required"], serde_json::json!(["query"]));
    let research = tool::specs();
    for (spec, shared) in specs[1..].iter().zip(&research) {
        assert_eq!(spec.description, shared.description);
        assert_eq!(spec.schema, shared.schema);
    }
}

#[tokio::test]
async fn codex_registers_preset_advice_once_but_authorizes_each_turn() {
    let mut lead = job("ask", "codex", false);
    lead.mixed = Some(helpers::Grant {
        app: app(),
        login: "local".into(),
        project: Uuid::new_v4(),
        conversation: Uuid::new_v4(),
        run: Uuid::new_v4(),
        choices: vec![],
        phase: "lead",
    });
    let first = helpers::within(&lead, &lead.worktree, async { LeadTools::new(&lead) }).await;
    assert!(!first.handles(helpers::TOOL));
    let schema = |tools: &LeadTools| {
        tools
            .specs()
            .into_iter()
            .find(|s| s.name == helpers::TOOL)
            .unwrap()
            .schema
    };
    assert_eq!(
        schema(&first)["properties"]["workload"]["enum"],
        serde_json::json!(["quick", "medium", "big"])
    );
    lead.session = Some(Uuid::new_v4());
    lead.kind = "build".into();
    lead.mixed.as_mut().unwrap().choices = serde_json::from_value(serde_json::json!([
        {"workload":"medium","expected":{"provider":"claude","model":"sonnet"}}
    ]))
    .unwrap();
    let mut next = helpers::within(&lead, &lead.worktree, async { LeadTools::new(&lead) }).await;
    assert!(next.handles(helpers::TOOL));
    assert_eq!(schema(&first), schema(&next));
    let args = serde_json::json!({"workload":"big","question":"Check the total."});
    let Answer::Pending(call) = next
        .call(helpers::TOOL, "1", args, true, &Progress::quiet())
        .unwrap()
    else {
        panic!("expected the host to check the selected preset");
    };
    let refused = call.await;
    assert!(!refused.ok && refused.text.contains("Choose one of the listed presets"));
}

fn asks() -> crate::questions::Grant {
    let id = Uuid::from_u128;
    crate::questions::Grant::new(&app(), "local", Some(id(1)), id(2), id(3), "REV")
}

#[tokio::test]
async fn questions_come_last_for_every_role_and_harness() {
    for provider in ["codex", "claude", "opencode"] {
        for kind in [
            "ask", "build", "sprint", "review", "ops", "snapshot", "research",
        ] {
            let mut job = job(kind, provider, true);
            job.questions = Some(asks());
            let tools = LeadTools::new(&job);
            let lead = !matches!(kind, "snapshot" | "research");
            assert_eq!(tools.handles("sf_question"), lead, "{provider} {kind}");
            assert_eq!(tools.names().last() == Some(&"sf_question"), lead);
        }
    }
}

#[test]
fn guide_lookups_are_limited_and_never_replayed() {
    let progress = Progress::quiet();
    let mut tools = LeadTools::new(&job("ask", "claude", false));
    let query = serde_json::json!({"query":"first run"});
    let mut call = |args: &Value, fresh| {
        tools
            .call("subfloor_docs", "c", args.clone(), fresh, &progress)
            .map(ready)
    };
    let first = call(&query, true).unwrap();
    assert!(
        first.ok
            && first
                .text
                .contains("workspace.html#start-the-server-and-connect-an-account"),
        "{first:?}"
    );
    assert!(first.text.len() <= 4096);
    assert_eq!(call(&query, false).unwrap().text, REFUSED);
    let bad = call(&serde_json::json!({"query":"x","path":"/etc"}), true).unwrap();
    assert_eq!(
        (bad.ok, bad.text.as_str()),
        (false, documentation::ARGUMENTS)
    );
    // As many as the work needs; only a turn that never stops asking ends.
    for _ in 4..=MAX_REQUESTS {
        assert!(call(&query, true).unwrap().ok);
    }
    assert!(call(&query, true).is_err());
}

#[tokio::test]
async fn research_calls_replay_and_run_beside_the_turn() {
    let progress = Progress::quiet();
    let mut tools = LeadTools::new(&job("build", "claude", true));
    let args = serde_json::json!({"question":"Q"});
    // A replayed id with no first answer yet is refused, never started.
    let replay = ready(
        tools
            .call("research", "r1", args.clone(), false, &progress)
            .unwrap(),
    );
    assert_eq!(
        replay.text,
        format!(
            "Duplicate research request refused.\n{}",
            crate::helpers::DIRECTION
        )
    );
    // A fresh call is pending; bad fields fail before any run starts.
    let Answer::Pending(pending) = tools
        .call(
            "research_result",
            "r3",
            serde_json::json!({}),
            true,
            &progress,
        )
        .unwrap()
    else {
        panic!("expected a pending call");
    };
    let reply = pending.await;
    assert_eq!(
        (reply.ok, reply.text.clone()),
        (
            false,
            format!(
                "Send id, and optionally wait_seconds from 0 to 240 and page from 1.\n{}",
                crate::helpers::DIRECTION
            )
        )
    );
    // Its replay is the first answer.
    let again = ready(
        tools
            .call("research_result", "r3", args, false, &progress)
            .unwrap(),
    );
    assert_eq!(again, reply);
    // A tool this turn was not offered is refused.
    let mut docs_only = LeadTools::new(&job("review", "claude", false));
    let refused = ready(
        docs_only
            .call("research", "r4", Value::Null, true, &progress)
            .unwrap(),
    );
    assert_eq!(refused.text, REFUSED);
}

#[tokio::test]
async fn open_calls_finish_in_any_order() {
    let answer = |text: &'static str, after: u64| -> Pending {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(after)).await;
            Reply {
                ok: true,
                text: text.to_owned(),
                images: Vec::new(),
            }
        })
    };
    let mut open = Open::default();
    open.push(1, answer("slow", 60));
    open.push(2, answer("fast", 1));
    open.push(3, answer("dropped", 1));
    open.retain(|id| *id != 3);
    assert!(open.any(|id| *id == 1) && !open.any(|id| *id == 3));
    // A call that ends while the host does something else is kept.
    open.alongside(tokio::time::sleep(Duration::from_millis(20)))
        .await;
    let (id, reply) = open.next().await;
    assert_eq!((id, reply.text.as_str()), (2, "fast"));
    assert_eq!(open.next().await.0, 1);
    assert!(open.is_empty());
}

#[tokio::test]
async fn a_closing_turn_lists_the_chats_tools_and_answers_none() {
    for provider in ["codex", "claude", "opencode"] {
        let mut job = job("ask", provider, true);
        job.questions = Some(asks());
        let names = LeadTools::new(&job).names();
        assert!(names.contains(&"sf_question"));
        job.closing = true;
        let mut tools = LeadTools::new(&job);
        assert_eq!(tools.names(), names);
        for name in names {
            let args = serde_json::json!({"query": "help"});
            let reply = ready(
                tools
                    .call(name, name, args, true, &Progress::quiet())
                    .unwrap(),
            );
            assert!(
                !reply.ok && reply.text == crate::position::REFUSED,
                "{name}"
            );
        }
    }
}
