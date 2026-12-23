use super::*;

#[test]
fn brief_is_bounded_and_refuses_vault_values() {
    let secret = |s: &str| s.contains("sk-test-secret");
    let ok = Brief::checked("  What changed in Rust 1.100?  ", Some(" ctx "), secret).unwrap();
    assert_eq!(ok.question, "What changed in Rust 1.100?");
    assert_eq!(ok.context, "ctx");
    assert_eq!(Brief::checked("q", None, secret).unwrap().context, "");
    for (q, c, err) in [
        ("", None, QUESTION),
        ("   ", None, QUESTION),
        ("a\0b", None, QUESTION),
        (&"x".repeat(MAX_QUESTION + 1) as &str, None, QUESTION),
        ("q", Some(&"x".repeat(MAX_CONTEXT + 1) as &str), CONTEXT),
        ("q", Some("a\0"), CONTEXT),
        ("use sk-test-secret here", None, SECRET),
        ("q", Some("key sk-test-secret"), SECRET),
    ] {
        assert_eq!(
            Brief::checked(q, c, secret).unwrap_err(),
            err,
            "{q:?} {c:?}"
        );
    }
    // Exactly at the limits is fine (bytes, not characters).
    assert!(
        Brief::checked(
            &"x".repeat(MAX_QUESTION),
            Some(&"y".repeat(MAX_CONTEXT)),
            secret
        )
        .is_ok()
    );
    assert!(Brief::checked(&"é".repeat(MAX_QUESTION / 2 + 1), None, secret).is_err());
}

fn slot(n: u128, login: &str, conversation: Option<u128>) -> Slot {
    Slot {
        id: Uuid::from_u128(n),
        login: login.into(),
        conversation: conversation.map(Uuid::from_u128),
    }
}

#[test]
fn admission_keeps_the_concurrency_limits() {
    let ids = |v: Vec<Uuid>| v.into_iter().map(|u| u.as_u128()).collect::<Vec<_>>();
    // Two per login.
    let queued = [slot(1, "a", None), slot(2, "a", None), slot(3, "a", None)];
    assert_eq!(ids(admit(&[], &queued)), [1, 2]);
    // One per conversation, while other chats of the same login proceed.
    let queued = [
        slot(1, "a", Some(9)),
        slot(2, "a", Some(9)),
        slot(3, "a", Some(8)),
    ];
    assert_eq!(ids(admit(&[], &queued)), [1, 3]);
    assert_eq!(ids(admit(&[slot(7, "a", Some(9))], &queued)), [3]);
    // Four per server, oldest first.
    let queued = [
        slot(1, "a", None),
        slot(2, "b", None),
        slot(3, "c", None),
        slot(4, "d", None),
        slot(5, "e", None),
    ];
    assert_eq!(ids(admit(&[], &queued)), [1, 2, 3, 4]);
    let busy = [
        slot(10, "x", None),
        slot(11, "y", None),
        slot(12, "z", None),
    ];
    assert_eq!(ids(admit(&busy, &queued)), [1]);
    let full = [
        slot(10, "x", None),
        slot(11, "y", None),
        slot(12, "z", None),
        slot(13, "w", None),
    ];
    assert!(admit(&full, &queued).is_empty());
    // A login already at its limit waits; later logins still start.
    let mine = [slot(10, "a", None), slot(11, "a", None)];
    let queued = [slot(1, "a", None), slot(2, "b", None)];
    assert_eq!(ids(admit(&mine, &queued)), [2]);
}

#[test]
fn run_refs_and_failures() {
    let id = Uuid::new_v4();
    assert_eq!(RunRef::parse(&id.to_string()), Some(RunRef::Id(id)));
    assert_eq!(RunRef::parse("12"), Some(RunRef::Number(12)));
    assert_eq!(RunRef::parse("#3"), Some(RunRef::Number(3)));
    for bad in ["", "0", "-1", "x", "1.5", "9999999999999"] {
        assert_eq!(RunRef::parse(bad), None, "{bad}");
    }
    assert_eq!(RunRef::from_json(&json!(4)), Some(RunRef::Number(4)));
    assert_eq!(RunRef::from_json(&json!(true)), None);

    let sql = include_str!("../../migrations/0057_research_runs.sql");
    for f in Failure::ALL {
        assert_eq!(Failure::parse(f.code()), Some(f));
        assert!(sql.contains(&format!("'{}'", f.code())), "{f:?}");
        let m = f.message();
        assert!(m.ends_with('.') && m.len() <= 120, "{m}");
        if f != Failure::NoLead {
            assert_eq!(m.matches(". ").count(), 0, "{m}");
        }
    }
    assert_eq!(
        Failure::not_ready(settings::KEY_REJECTED),
        Failure::KeyRejected
    );
    assert_eq!(
        Failure::not_ready(settings::VAULT_LOCKED),
        Failure::VaultLocked
    );
    assert_eq!(
        Failure::not_ready(settings::KEY_MISSING),
        Failure::KeyMissing
    );
    for m in [
        QUESTION,
        CONTEXT,
        FIELDS,
        QUEUE_FULL,
        NO_PARENT,
        PARENT_OPEN,
        NOT_ACTIVE,
        CANCELLED,
    ] {
        assert!(m.ends_with('.') && m.matches(". ").count() == 0, "{m}");
    }
    // The design's exact wording.
    assert_eq!(SECRET, "That brief contains a vault value. Remove it.");
}

#[test]
fn titles_are_one_short_line() {
    assert_eq!(title("What changed?\nmore"), "What changed?");
    let long = "word ".repeat(40);
    let t = title(&long);
    assert!(t.chars().count() <= 80 && t.ends_with('…'));
}

/// The web client shows a receipt's failure by its code; its sentences must
/// stay the server's.
#[test]
fn web_failure_sentences_match_the_server() {
    let client = include_str!("../../web/src/research.ts");
    for f in Failure::ALL {
        let line = format!("  {}: {},", f.code(), serde_json::json!(f.message()));
        let quoted = line.replace('"', "'");
        assert!(
            client.contains(&line) || client.contains(&quoted),
            "web/src/research.ts lacks {line}"
        );
    }
    assert!(client.contains(&format!("'{CANCELLED}'")));
}

#[test]
fn a_run_can_be_made_larger_or_smaller() {
    let usual = super::Size::default();
    assert_eq!((usual.searches, usual.pages, usual.minutes), (60, 120, 45));
    let large = super::Size {
        searches: 200,
        pages: 480,
        minutes: 180,
    };
    assert!(usual.ok() && large.ok());
    let quick = super::Size::QUICK;
    assert!(quick.ok() && quick.minutes <= 5);
    let limits = large.limits();
    assert_eq!((limits.searches, limits.fetches), (200, 480));
    assert_eq!(limits.wall.as_secs(), 180 * 60);
    assert_eq!(limits.text / usual.limits().text, 4);
    assert!(
        !super::Size {
            minutes: 4,
            ..usual
        }
        .ok()
    );
}
