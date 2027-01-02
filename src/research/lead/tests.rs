use super::*;

fn row(id: &str, efforts: &[&str]) -> Row {
    Row {
        id: id.into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        resolved: None,
    }
}

const EXAMPLE_OLLAMA: &str = "ollama-cloud/example-kimi:cloud";
const EXAMPLE_PLAIN: &str = "ollama-cloud/example-plain:cloud";

fn key(ids: &[&str]) -> Key {
    Key {
        ids: ids.iter().map(|id| id.to_string()).collect(),
        sealed: true,
        rejected: false,
    }
}

fn pick(lead: Pick, model: Option<&str>, effort: Option<&str>) -> Choice {
    Choice {
        lead,
        model: model.map(String::from),
        effort: effort.map(String::from),
    }
}

fn ready() -> Facts {
    Facts {
        closed: false,
        native: true,
        sandbox: true,
        opencode: OpenCode::Found,
        keys: vec![
            key(&["deepseek/deepseek-chat", "deepseek/deepseek-flash"]),
            key(&[EXAMPLE_OLLAMA, EXAMPLE_PLAIN]),
        ],
        levels: [
            ("deepseek/deepseek-flash".into(), vec![]),
            (EXAMPLE_OLLAMA.into(), vec!["high".into(), "low".into()]),
            (EXAMPLE_PLAIN.into(), vec![]),
        ]
        .into(),
        codex: Harness {
            connected: true,
            models: vec![
                row("gpt-6.2-sol", &["low", "medium", "high"]),
                row("gpt-6.3-sol", &["high"]),
                row("gpt-6.3-astra", &["medium"]),
                row("gpt-6.9-luna", &["medium"]),
                row("gpt-6.10-luna", &["low", "medium", "high"]),
                row("gpt-7-luna-preview", &["medium"]),
            ],
        },
        claude: Harness {
            connected: true,
            models: vec![
                Row {
                    resolved: Some("claude-sonnet-5-5".into()),
                    ..row("sonnet", &["low", "medium", "high"])
                },
                Row {
                    resolved: Some("claude-haiku-example".into()),
                    ..row("haiku", &["low"])
                },
            ],
        },
    }
}

#[test]
fn flash_matcher_accepts_deepseek_and_ollama_ids() {
    for (id, rank) in [
        ("deepseek-flash", (u32::MAX, u32::MAX)),
        ("deepseek-flash:cloud", (u32::MAX, u32::MAX)),
        ("deepseek-v4-flash", (4, 0)),
        ("deepseek-v4.1-flash", (4, 1)),
        ("deepseek-v4.1-flash:cloud", (4, 1)),
        ("deepseek-v4.1-flash:1214-cloud", (4, 1)),
        ("deepseek-v4.1-flash-1214", (4, 1)),
        ("deepseek-v10.12-flash", (10, 12)),
    ] {
        assert_eq!(flash_rank(id), Some(rank), "{id}");
    }
    for id in [
        "",
        "flash",
        "deepseek",
        "deepseek-chat",
        "deepseek-v4-pro",
        "deepseek-v4-flash-lite",
        "deepseek-v4.1-flash:",
        "deepseek-v4.1-flash:Cloud",
        "deepseek-v0-flash",
        "deepseek-v04-flash",
        "deepseek-v4.1.2-flash",
        "deepseek-vx-flash",
        "deepseek-v4flash",
        "deepseek-v-flash",
        "DeepSeek-flash",
        "glm-5.3-flash",
        "prefix-deepseek-flash",
        "deepseek-v4.1-flash-1",
    ] {
        assert_eq!(flash_rank(id), None, "{id}");
    }
}

#[test]
fn newest_flash_prefers_the_moving_alias_then_the_highest_version() {
    let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let ollama = ids(&[
        "ollama-cloud/deepseek-v4-flash:cloud",
        "ollama-cloud/deepseek-v4.1-flash:1214-cloud",
        "ollama-cloud/deepseek-v4.1-flash:cloud",
        "ollama-cloud/glm-5.3-flash",
    ]);
    assert_eq!(
        newest_flash(&ollama),
        Some("ollama-cloud/deepseek-v4.1-flash:cloud")
    );
    let deepseek = ids(&["deepseek/deepseek-v4-flash", "deepseek/deepseek-flash"]);
    assert_eq!(newest_flash(&deepseek), Some("deepseek/deepseek-flash"));
    assert_eq!(newest_flash(&ids(&["deepseek/deepseek-chat"])), None);
    // A bare name without a provider is never an OpenCode id.
    assert_eq!(newest_flash(&ids(&["deepseek-flash"])), None);
}

#[test]
fn automatic_order_is_flash_then_sol_then_sonnet() {
    let facts = ready();
    // Every lead can run research; the first available one is used.
    let all = statuses(&facts, None, &Pick::ORDER);
    assert_eq!(
        all.iter().map(|s| s.pick).collect::<Vec<_>>(),
        [Pick::Flash, Pick::Sol, Pick::Sonnet]
    );
    assert!(all.iter().all(|s| s.reason.is_none()), "{all:?}");
    let flash = all[0].lead.as_ref().unwrap();
    assert_eq!(flash.model.as_deref(), Some("deepseek/deepseek-flash"));
    assert_eq!(flash.requested, "deepseek-flash");
    assert_eq!(
        (flash.provider.as_str(), flash.effort.as_deref()),
        ("opencode", None)
    );
    let sonnet = all[2].lead.as_ref().unwrap();
    assert_eq!(sonnet.requested, "sonnet");
    assert_eq!(sonnet.resolved.as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(select(&all, None).unwrap().id, Pick::Flash);
    let sol = all[1].lead.as_ref().unwrap();
    assert_eq!(sol.requested, "sol");
    assert_eq!(sol.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(sol.effort.as_deref(), Some("medium"));

    // With every lead runnable the owner's order decides.
    let order = |facts: &Facts, reserved: &[Pick]| {
        let s: Vec<Status> = Pick::ORDER
            .into_iter()
            .map(|pick| Status {
                pick,
                lead: resolve(pick, facts, None).ok(),
                reason: resolve(pick, facts, None)
                    .err()
                    .or(reserved.contains(&pick).then_some(RESERVED)),
            })
            .collect();
        select(&s, None).map(|l| l.id)
    };
    assert_eq!(order(&facts, &[]), Ok(Pick::Flash));
    assert_eq!(order(&facts, &[Pick::Flash]), Ok(Pick::Sol));
    let mut no_key = facts.clone();
    no_key
        .keys
        .retain(|k| k.ids.contains(&EXAMPLE_OLLAMA.to_owned()));
    assert_eq!(order(&no_key, &[]), Ok(Pick::Sol));
    no_key.codex.connected = false;
    assert_eq!(order(&no_key, &[]), Ok(Pick::Sonnet));
    no_key.claude.connected = false;
    assert_eq!(order(&no_key, &[]), Err(NO_LEAD));
}

#[test]
fn availability_reasons_are_fixed() {
    let base = ready();
    let reason = |f: &Facts, pick| resolve(pick, f, None).err();
    let mut f = base.clone();
    for (state, message) in [
        (OpenCode::Off, OPENCODE_OFF),
        (OpenCode::Missing, OPENCODE_MISSING),
        (OpenCode::Untrusted, OPENCODE_UNTRUSTED),
    ] {
        f.opencode = state;
        assert_eq!(reason(&f, Pick::Flash), Some(message));
    }
    f = base.clone();
    f.keys.clear();
    assert_eq!(reason(&f, Pick::Flash), Some(NO_AI_KEY));
    f = base.clone();
    f.keys.truncate(1);
    f.keys[0].rejected = true;
    assert_eq!(reason(&f, Pick::Flash), Some(AI_KEY_REJECTED));
    f.keys[0] = key(&["deepseek/deepseek-chat"]);
    assert_eq!(reason(&f, Pick::Flash), Some(NO_FLASH));
    f = base.clone();
    f.closed = true;
    assert_eq!(reason(&f, Pick::Flash), Some(AI_KEY_CLOSED));
    assert_eq!(reason(&f, Pick::Sol), None);
    f = base.clone();
    f.codex.models.retain(|r| r.id != "gpt-6.2-sol");
    assert_eq!(reason(&f, Pick::Sol), Some(NO_SOL));
    f.codex.connected = false;
    assert_eq!(reason(&f, Pick::Sol), Some(CODEX_OFF));
    f = base.clone();
    f.claude.models.clear();
    assert_eq!(reason(&f, Pick::Sonnet), Some(NO_SONNET));
    f.claude.connected = false;
    assert_eq!(reason(&f, Pick::Sonnet), Some(CLAUDE_OFF));
    // Native Claude and OpenCode research need the sandbox; client mode
    // does not.
    f = base.clone();
    f.sandbox = false;
    assert_eq!(reason(&f, Pick::Sonnet), Some(NO_SANDBOX));
    assert_eq!(reason(&f, Pick::Flash), Some(NO_OPENCODE_SANDBOX));
    f.native = false;
    assert_eq!(reason(&f, Pick::Sonnet), None);
    assert_eq!(reason(&f, Pick::Flash), None);
    // Usage at 90% skips a lead.
    let mut held = statuses(&base, None, &Pick::ORDER);
    held[0].reason = Some(RESERVED);
    assert_eq!(select(&held, None).map(|l| l.id), Ok(Pick::Sol));
    held[1].reason = Some(RESERVED);
    assert_eq!(select(&held, None).map(|l| l.id), Ok(Pick::Sonnet));
    held[2].reason = Some(RESERVED);
    assert_eq!(select(&held, None), Err(NO_LEAD));
}

#[test]
fn a_pick_is_validated_and_used_alone() {
    let facts = ready();
    // Follow latest at a chosen effort.
    let high = pick(Pick::Sol, None, Some("high"));
    let lead = resolve(Pick::Sol, &facts, Some(&high)).unwrap();
    assert_eq!(lead.model.as_deref(), Some("gpt-6.3-sol"));
    assert_eq!(lead.effort.as_deref(), Some("high"));
    // An exact model and effort must be listed together.
    let exact = pick(Pick::Sol, Some("gpt-6.2-sol"), Some("low"));
    assert_eq!(
        resolve(Pick::Sol, &facts, Some(&exact)).unwrap().requested,
        "gpt-6.2-sol"
    );
    for (choice, reason) in [
        (
            pick(Pick::Sol, Some("gpt-6.3-sol"), Some("low")),
            EFFORT_GONE,
        ),
        (pick(Pick::Sol, Some("gpt-9-sol"), None), MODEL_GONE),
        (pick(Pick::Sol, None, Some("xhigh")), NO_SOL),
        (pick(Pick::Flash, Some("deepseek/other"), None), MODEL_GONE),
        (pick(Pick::Flash, None, Some("high")), EFFORT_GONE),
        (pick(Pick::Sonnet, Some("opus"), None), MODEL_GONE),
        (pick(Pick::Sonnet, None, Some("max")), EFFORT_GONE),
    ] {
        assert_eq!(
            resolve(choice.lead, &facts, Some(&choice)),
            Err(reason),
            "{choice:?}"
        );
    }
    let flash = pick(Pick::Flash, Some("deepseek/deepseek-chat"), None);
    assert_eq!(
        resolve(Pick::Flash, &facts, Some(&flash))
            .unwrap()
            .model
            .as_deref(),
        Some("deepseek/deepseek-chat")
    );
    // A pick is used alone and never falls back to another lead.
    let all = statuses(&facts, Some(&flash), &[Pick::Flash]);
    let chosen = select(&all, Some(&flash)).unwrap();
    assert_eq!(chosen.model.as_deref(), Some("deepseek/deepseek-chat"));
    let mut no_sandbox = facts.clone();
    no_sandbox.sandbox = false;
    assert_eq!(
        select(
            &statuses(&no_sandbox, Some(&flash), &[Pick::Flash]),
            Some(&flash)
        ),
        Err(NO_OPENCODE_SANDBOX)
    );
    let sol = pick(Pick::Sol, None, None);
    assert_eq!(
        select(&statuses(&facts, Some(&sol), &[Pick::Sol]), Some(&sol))
            .unwrap()
            .id,
        Pick::Sol
    );
    let mut off = facts.clone();
    off.codex.connected = false;
    assert_eq!(
        select(&statuses(&off, Some(&sol), &[Pick::Sol]), Some(&sol)),
        Err(CODEX_OFF)
    );
}

#[test]
fn choice_json_is_strict() {
    let parsed: Choice = serde_json::from_value(json!({"lead":"sol","effort":"low"})).unwrap();
    assert_eq!(parsed.lead, Pick::Sol);
    assert_eq!(
        serde_json::to_value(&parsed).unwrap(),
        json!({"lead":"sol","effort":"low"})
    );
    for bad in [
        json!({"lead":"opus"}),
        json!({"lead":"sol","extra":1}),
        json!({"model":"gpt-6.2-sol"}),
    ] {
        assert!(
            serde_json::from_value::<Choice>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn messages_are_short_fixed_sentences() {
    for m in MESSAGES {
        assert!(m.ends_with('.') && m.len() <= 120, "{m}");
        // One sentence, except the owner's exact wording for no lead.
        if *m != NO_LEAD {
            assert_eq!(m.matches(". ").count(), 0, "{m}");
        }
    }
    assert_eq!(
        NO_LEAD,
        "Research needs Codex, Claude Code or an OpenCode key. Ask DevOps."
    );
}

#[test]
fn the_picker_lists_each_defaults_own_models() {
    let ids = |pick| {
        model_rows(&ready(), pick)
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(Pick::Flash), ["deepseek/deepseek-flash"]);
    assert_eq!(
        ids(Pick::OpenCode),
        [
            "deepseek/deepseek-chat",
            "deepseek/deepseek-flash",
            EXAMPLE_OLLAMA,
            EXAMPLE_PLAIN
        ]
    );
    assert_eq!(ids(Pick::Sol), ["gpt-6.2-sol", "gpt-6.3-sol"]);
    assert_eq!(ids(Pick::Luna), ["gpt-6.9-luna", "gpt-6.10-luna"]);
    assert_eq!(ids(Pick::Sonnet), ["sonnet"]);
    assert_eq!(ids(Pick::Haiku), ["haiku"]);
    assert_eq!(
        model_rows(&ready(), Pick::Sol)[0].efforts,
        ["low", "medium", "high"]
    );
    assert_eq!(
        model_efforts(&ready(), Pick::OpenCode, EXAMPLE_OLLAMA),
        ["high", "low"]
    );
    assert!(model_efforts(&ready(), Pick::OpenCode, EXAMPLE_PLAIN).is_empty());
    let mut keyless = ready();
    keyless.keys.clear();
    assert!(model_rows(&keyless, Pick::OpenCode).is_empty());
}

#[test]
fn haiku_follows_its_alias_and_luna_its_newest_release() {
    let facts = ready();
    let haiku = resolve(
        Pick::Haiku,
        &facts,
        Some(&pick(Pick::Haiku, None, Some("low"))),
    )
    .unwrap();
    assert_eq!(haiku.provider, "claude");
    assert_eq!(haiku.model.as_deref(), Some("haiku"));
    assert_eq!(haiku.resolved.as_deref(), Some("claude-haiku-example"));
    assert_eq!(haiku.run().effort.as_deref(), Some("low"));
    let luna = resolve(Pick::Luna, &facts, None).unwrap();
    assert_eq!(luna.provider, "codex");
    assert_eq!(luna.requested, "luna");
    assert_eq!(luna.model.as_deref(), Some("gpt-6.10-luna"));
    assert_eq!(luna.effort.as_deref(), Some("medium"));
    let exact = pick(Pick::Luna, Some("gpt-6.9-luna"), Some("medium"));
    assert_eq!(
        resolve(Pick::Luna, &facts, Some(&exact)).unwrap().model,
        exact.model
    );
    let mut newest = facts.clone();
    newest.codex.models.push(row("gpt-7-luna", &[]));
    assert_eq!(
        resolve(Pick::Luna, &newest, None).unwrap().model.as_deref(),
        Some("gpt-7-luna")
    );
    assert_eq!(
        resolve(
            Pick::Luna,
            &newest,
            Some(&pick(Pick::Luna, None, Some("high")))
        ),
        Err(EFFORT_GONE)
    );
}

#[test]
fn exact_opencode_picks_use_their_own_keys_and_levels() {
    let mut facts = ready();
    let ollama = pick(Pick::OpenCode, Some(EXAMPLE_OLLAMA), Some("high"));
    let deepseek = pick(Pick::OpenCode, Some("deepseek/deepseek-chat"), None);
    let plain = pick(Pick::OpenCode, Some(EXAMPLE_PLAIN), None);
    for choice in [&ollama, &deepseek, &plain] {
        let lead = select(
            &statuses(&facts, Some(choice), &picks(Some(choice))),
            Some(choice),
        )
        .unwrap();
        assert_eq!(lead.provider, "opencode");
        assert_eq!(lead.model, choice.model);
        assert_eq!(lead.run().effort, choice.effort);
    }
    for model in [EXAMPLE_OLLAMA, EXAMPLE_PLAIN] {
        let unlisted = pick(Pick::OpenCode, Some(model), Some("medium"));
        assert_eq!(
            resolve(Pick::OpenCode, &facts, Some(&unlisted)),
            Err(EFFORT_GONE)
        );
    }
    facts.keys[0].rejected = true;
    assert_eq!(
        resolve(Pick::OpenCode, &facts, Some(&deepseek)),
        Err(AI_KEY_REJECTED)
    );
    assert!(resolve(Pick::OpenCode, &facts, Some(&ollama)).is_ok());
    assert_eq!(
        select(&statuses(&facts, None, &Pick::ORDER), None)
            .unwrap()
            .id,
        Pick::Sol
    );
    facts.closed = true;
    assert_eq!(
        resolve(Pick::OpenCode, &facts, Some(&ollama)),
        Err(AI_KEY_CLOSED)
    );
}

#[test]
fn missing_opencode_levels_keep_the_saved_effort() {
    let mut facts = ready();
    facts.levels.remove(EXAMPLE_OLLAMA);
    let choice = pick(Pick::OpenCode, Some(EXAMPLE_OLLAMA), Some("high"));
    let lead = resolve(choice.lead, &facts, Some(&choice)).unwrap();
    assert_eq!(lead.effort, choice.effort);
}

#[test]
fn old_choices_and_run_records_still_read() {
    let facts = ready();
    for (name, model, effort) in [
        ("flash", "deepseek/deepseek-flash", None),
        ("sol", "gpt-6.2-sol", Some("low")),
        ("sonnet", "sonnet", Some("high")),
    ] {
        for stored in [
            json!({"lead": name}),
            json!({"lead": name, "model": model, "effort": effort}),
        ] {
            let choice: Choice = serde_json::from_value(stored).unwrap();
            let lead = resolve(choice.lead, &facts, Some(&choice)).unwrap();
            assert_eq!(lead.model.as_deref(), Some(model));
        }
        let stored = json!({"id": name, "provider": "example", "requested": model, "model": model, "effort": effort});
        let lead: Lead = serde_json::from_value(stored).unwrap();
        assert_eq!(lead.model.as_deref(), Some(model));
        assert_eq!(lead.effort.as_deref(), effort);
    }
}

#[test]
fn formed_uses_sol_then_sonnet_for_any_opencode_pick() {
    let mut facts = ready();
    for pick in [
        pick(Pick::Flash, None, None),
        pick(Pick::OpenCode, Some(EXAMPLE_OLLAMA), Some("high")),
    ] {
        let (choice, picks) = formed_route(Some(&pick));
        assert_eq!(picks, [Pick::Sol, Pick::Sonnet]);
        assert_eq!(
            select(&statuses(&facts, choice, &picks), choice)
                .unwrap()
                .id,
            Pick::Sol
        );
    }
    facts.codex.connected = false;
    let open = pick(Pick::OpenCode, Some(EXAMPLE_OLLAMA), Some("high"));
    let (choice, picks) = formed_route(Some(&open));
    assert_eq!(
        select(&statuses(&facts, choice, &picks), choice)
            .unwrap()
            .id,
        Pick::Sonnet
    );
    for id in [Pick::Luna, Pick::Haiku] {
        let choice = pick(id, None, None);
        assert_eq!(formed_route(Some(&choice)), (Some(&choice), vec![id]));
    }
}
