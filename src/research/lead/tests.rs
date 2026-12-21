use super::*;

fn row(id: &str, efforts: &[&str]) -> Row {
    Row {
        id: id.into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        resolved: None,
    }
}

fn owner() -> Facts {
    Facts {
        owner: true,
        native: true,
        sandbox: true,
        opencode: OpenCode::Found,
        flash: FlashKey::Present(vec![
            "deepseek/deepseek-chat".into(),
            "deepseek/deepseek-flash".into(),
        ]),
        codex: Harness {
            connected: true,
            models: vec![
                row("gpt-6.2-sol", &["low", "medium", "high"]),
                row("gpt-6.3-sol", &["high"]),
                row("gpt-6.3-astra", &["medium"]),
            ],
        },
        claude: Harness {
            connected: true,
            models: vec![Row {
                resolved: Some("claude-sonnet-5-5".into()),
                ..row("sonnet", &["low", "medium", "high"])
            }],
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
    let facts = owner();
    // Every lead can run research; the first available one is used.
    let all = statuses(&facts, None, &[]);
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
    no_key.flash = FlashKey::Missing;
    assert_eq!(order(&no_key, &[]), Ok(Pick::Sol));
    no_key.codex.connected = false;
    assert_eq!(order(&no_key, &[]), Ok(Pick::Sonnet));
    no_key.claude.connected = false;
    assert_eq!(order(&no_key, &[]), Err(NO_LEAD));
}

#[test]
fn availability_reasons_are_fixed() {
    let base = owner();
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
    f.flash = FlashKey::Missing;
    assert_eq!(reason(&f, Pick::Flash), Some(NO_AI_KEY));
    f = base.clone();
    f.flash = FlashKey::Rejected;
    assert_eq!(reason(&f, Pick::Flash), Some(AI_KEY_REJECTED));
    f.flash = FlashKey::Present(vec!["deepseek/deepseek-chat".into()]);
    assert_eq!(reason(&f, Pick::Flash), Some(NO_FLASH));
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
    let mut members = f.clone();
    members.owner = false;
    assert_eq!(reason(&members, Pick::Sonnet), Some(MEMBER));

    // Members research with their own Codex only.
    let mut member = base.clone();
    member.owner = false;
    let all = statuses(&member, None, &[]);
    assert_eq!(all[0].reason, Some(MEMBER));
    assert_eq!(all[1].reason, None);
    assert_eq!(all[2].reason, Some(MEMBER));
    // Usage at 90% skips a lead.
    let held = statuses(&base, None, &[Pick::Flash]);
    assert_eq!(held[0].reason, Some(RESERVED));
    assert_eq!(select(&held, None).map(|l| l.id), Ok(Pick::Sol));
    let held = statuses(&base, None, &[Pick::Flash, Pick::Sol]);
    assert_eq!(held[1].reason, Some(RESERVED));
    assert_eq!(select(&held, None).map(|l| l.id), Ok(Pick::Sonnet));
    let held = statuses(&base, None, &[Pick::Flash, Pick::Sol, Pick::Sonnet]);
    assert_eq!(held[2].reason, Some(RESERVED));
    assert_eq!(select(&held, None), Err(NO_LEAD));
}

#[test]
fn a_pick_is_validated_and_used_alone() {
    let facts = owner();
    let pick = |lead, model: Option<&str>, effort: Option<&str>| Choice {
        lead,
        model: model.map(String::from),
        effort: effort.map(String::from),
    };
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
    let all = statuses(&facts, Some(&flash), &[]);
    let chosen = select(&all, Some(&flash)).unwrap();
    assert_eq!(chosen.model.as_deref(), Some("deepseek/deepseek-chat"));
    let mut no_sandbox = facts.clone();
    no_sandbox.sandbox = false;
    assert_eq!(
        select(&statuses(&no_sandbox, Some(&flash), &[]), Some(&flash)),
        Err(NO_OPENCODE_SANDBOX)
    );
    let sol = pick(Pick::Sol, None, None);
    assert_eq!(
        select(&statuses(&facts, Some(&sol), &[]), Some(&sol))
            .unwrap()
            .id,
        Pick::Sol
    );
    let mut off = facts.clone();
    off.codex.connected = false;
    assert_eq!(
        select(&statuses(&off, Some(&sol), &[]), Some(&sol)),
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
        models(&owner(), pick)
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(Pick::Flash), ["deepseek/deepseek-flash"]);
    assert_eq!(ids(Pick::Sol), ["gpt-6.2-sol", "gpt-6.3-sol"]);
    assert_eq!(ids(Pick::Sonnet), ["sonnet"]);
    assert_eq!(
        models(&owner(), Pick::Sol)[0]["efforts"],
        json!(["low", "medium", "high"])
    );
    // Members get Sol only, and nothing lists for a signed-out harness.
    let member = Facts {
        owner: false,
        ..owner()
    };
    assert!(models(&member, Pick::Flash).is_empty() && models(&member, Pick::Sonnet).is_empty());
    assert_eq!(models(&member, Pick::Sol).len(), 2);
    let mut signed_out = owner();
    signed_out.codex.connected = false;
    assert!(models(&signed_out, Pick::Sol).is_empty());
}
