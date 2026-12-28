use super::*;

fn parse(action: &str) -> Api<Action> {
    let reply = format!(r#"{{"version":1,"turn":"this-turn","operation":{action}}}"#);
    reply::parse(&reply, "this-turn")?.ok_or_else(denied)
}

fn action(value: Value) -> Action {
    parse(&value.to_string()).unwrap_or_else(|e| panic!("{}", e.1))
}

fn proposal(extra: Value) -> Proposal {
    let mut op = json!({"action":"setup","target":"local"});
    op.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let Action::Setup(p) = action(op) else {
        panic!("setup expected")
    };
    p
}

fn saved() -> Settings {
    Settings {
        assignment_id: Uuid::new_v4(),
        revision: 7,
        verify: "make test".into(),
        named_checks: json!([{"label":"Types","script":"make types"},{"label":"Lint","script":"make lint"}]),
        live_drive: "./smoke".into(),
        packs: vec!["linux".into()],
        pack_versions: json!({"linux":1}),
        revit_year: String::new(),
    }
}

#[test]
fn only_a_complete_current_final_can_request_effects() {
    let valid =
        r#"{"version":1,"turn":"this-turn","operation":{"action":"check","target":"local"}}"#;
    assert!(matches!(
        reply::parse(valid, "this-turn"),
        Ok(Some(Action::Check { .. }))
    ));
    for stale in ["", "other-turn"] {
        assert!(reply::parse(valid, stale).is_err());
    }
    for bad in [
        format!("[{valid}]"),
        format!("Example {valid}"),
        format!("\x60\x60\x60json\n{valid}\n\x60\x60\x60"),
        format!("{valid}{valid}"),
        valid.replace("1,", "2,"),
        valid.replace("1,", r#"1,"owner":true,"#),
        valid.replace("1,", r#"1,"version":1,"#),
    ] {
        assert!(!matches!(reply::parse(&bad, "this-turn"), Ok(Some(_))));
    }
    assert!(matches!(
        reply::parse(
            "To configure an isolated machine, sign in once.",
            "this-turn"
        ),
        Ok(None)
    ));
    for malformed in [
        r#"{"action":"check","target":"local","target":"local"}"#,
        r#"{"action":"setup","target":"local","address":"alternate"}"#,
        r#"{"action":"setup","target":"local","grant":"forged"}"#,
        r#"{"action":"setup","target":"local","verify":null}"#,
        r#"{"action":"setup","target":"local","activate":null}"#,
        r#"{"action":"setup","target":"local","named_checks":[["check","go test"]]}"#,
        r#"{"action":"setup","target":"local","named_checks":[{"label":"check","script":"go test","script":"make"}]}"#,
        r#"{"action":"cancel","project":"elsewhere"}"#,
        r#"{"action":"pause","target":"local","revision":1}"#,
        r#"{"action":"shell","command":"pwd"}"#,
        r#"["check","local"]"#,
    ] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn owner_bridge_is_scoped_to_the_current_project() {
    let setup = action(json!({"action":"setup","target":"local"}));
    let attach = action(json!({"action":"attach","target":"dev"}));
    let offer = action(json!({"action":"offer","target":"dev","request":"r1"}));
    let pause = action(json!({"action":"pause","target":"dev"}));
    let request = action(json!({"action":"request","kind":"vm","platform":"linux"}));
    let merging = action(json!({"action":"merging","deploys":true}));
    for owner in [true, false] {
        let adm = Who::Adm { owner };
        assert!(setup.allowed(adm) && request.allowed(adm) && merging.allowed(adm));
        assert_eq!(attach.allowed(adm), owner);
        assert!(!offer.allowed(adm) && !pause.allowed(adm));
    }
    assert!(offer.allowed(Who::Server) && pause.allowed(Who::Server));
    for op in [&setup, &attach, &request, &merging] {
        assert!(!op.allowed(Who::Server));
    }
}

#[test]
fn adm_can_recheck_a_guest_without_server_box_controls() {
    let recheck = action(json!({"action":"test_box","target":"m1","do":"recheck"}));
    for who in [
        Who::Adm { owner: true },
        Who::Adm { owner: false },
        Who::Server,
    ] {
        assert!(recheck.allowed(who));
    }
    for op in SERVER_ONLY.iter().chain(&[
        r#"{"action":"test_box","target":"m1","do":"accept"}"#,
        r#"{"action":"test_box","target":"m1","do":"release"}"#,
    ]) {
        let op = action(serde_json::from_str(op).unwrap());
        assert!(!op.allowed(Who::Adm { owner: true }));
        assert!(!op.allowed(Who::Adm { owner: false }));
    }
    assert!(
        parse(r#"{"action":"test_box","target":"m1","do":"recheck","command":"pwd"}"#).is_err()
    );
}

/// Another admin's DevOps reaches the project's own machines and nothing of
/// the server.
#[test]
fn project_devops_has_a_closed_list() {
    let allowed = [
        json!({"action":"check","target":"m1"}),
        json!({"action":"wait","target":"m1"}),
        json!({"action":"request","kind":"vm","platform":"linux"}),
        json!({"action":"cancel"}),
        json!({"action":"message","to":"ADM","kind":"info","body":"Ready"}),
    ];
    for op in allowed {
        assert!(action(op.clone()).allowed(Who::Project), "{op}");
    }
    for op in SERVER_ONLY.iter().chain(&[
        r#"{"action":"setup","target":"local"}"#,
        r#"{"action":"attach","target":"m1"}"#,
        r#"{"action":"merging","deploys":true}"#,
        r#"{"action":"test_box","target":"m1","do":"accept"}"#,
        r#"{"action":"test_box","target":"m1","do":"recheck"}"#,
        r#"{"action":"test_box","target":"m1","do":"release"}"#,
        r#"{"action":"test_box","target":"m1","do":"retire"}"#,
    ]) {
        let op = action(serde_json::from_str(op).unwrap());
        assert!(!op.allowed(Who::Project));
    }
}

const SERVER_ONLY: &[&str] = &[
    r#"{"action":"test_box","target":"m1","do":"reset"}"#,
    r#"{"action":"test_box","target":"m1","do":"restart"}"#,
    r#"{"action":"test_box","target":"m1","do":"check"}"#,
    r#"{"action":"enroll","target":"m1"}"#,
    r#"{"action":"pause","target":"m1"}"#,
    r#"{"action":"resume","target":"m1"}"#,
    r#"{"action":"offer","target":"m1","request":"r1"}"#,
    r#"{"action":"block","request":"r1","note":"x"}"#,
    r#"{"action":"add_device","device":"d1"}"#,
    r#"{"action":"trust_device","device":"d1","account":"sfdev"}"#,
    r#"{"action":"box_command","target":"m1","command":"ls"}"#,
    r#"{"action":"forget_machine","target":"m1"}"#,
    r#"{"action":"list_vms"}"#,
    r#"{"action":"audit"}"#,
    r#"{"action":"read_repo","project":"p1"}"#,
    r#"{"action":"server_update","do":"check"}"#,
    r#"{"action":"pin_addon","addon":"a1"}"#,
    r#"{"action":"add_project","folder":"~/Repos/app"}"#,
];

/// Without the owner's own request DevOps reads and does what can be undone.
#[test]
fn only_the_owner_reaches_what_cannot_be_undone() {
    for op in [
        json!({"action":"check","target":"m1"}),
        json!({"action":"enroll","target":"m1"}),
        json!({"action":"pause","target":"m1"}),
        json!({"action":"offer","target":"m1","request":"r1"}),
        json!({"action":"test_box","target":"m1","do":"reset"}),
        json!({"action":"test_box","target":"m1","do":"prepare"}),
        json!({"action":"test_box","target":"m1","do":"update"}),
        json!({"action":"test_box","target":"m1","do":"reboot"}),
        json!({"action":"test_box","target":"m1","do":"recheck"}),
        json!({"action":"box_command","target":"m1","command":"ls"}),
        json!({"action":"trust_device","device":"d1","account":"sfdev"}),
        json!({"action":"server_update","do":"check"}),
        json!({"action":"message","to":"p1","kind":"info","body":"Ready"}),
    ] {
        assert!(action(op.clone()).undoable(), "{op}");
    }
    for op in [
        json!({"action":"forget_machine","target":"m1"}),
        json!({"action":"test_box","target":"m1","do":"release"}),
        json!({"action":"test_box","target":"m1","do":"retire"}),
        json!({"action":"pin_addon","addon":"a1"}),
        json!({"action":"server_update","do":"schedule"}),
        json!({"action":"server_update","do":"cancel"}),
        json!({"action":"cli_update","cli":"codex","do":"update"}),
        json!({"action":"add_project","folder":"~/Repos/app"}),
        json!({"action":"import_v1","project":"p1"}),
        json!({"action":"undo_import","project":"p1"}),
        json!({"action":"cancel_work","work":"w1"}),
    ] {
        assert!(!action(op.clone()).undoable(), "{op}");
    }
}

#[test]
fn additive_changes_keep_saved_checks_scenario_and_versions() {
    let old = saved();
    let edit = proposal(
        json!({"packs":["postgres"],"named_checks":[{"label":"Lint","script":"make lint-all"},{"label":"Build","script":"make build"}]}),
    );
    assert!(edit.activate && !edit.test_live());
    let next = edit
        .propose("linux", Some(&old), &old)
        .unwrap_or_else(|e| panic!("{}", e.1));
    assert_eq!(next.verify, old.verify);
    assert_eq!(next.live_drive, old.live_drive);
    assert_eq!(next.named_checks[0], old.named_checks[0]);
    assert_eq!(next.named_checks[1]["script"], "make lint-all");
    assert_eq!(next.named_checks[2]["label"], "Build");
    assert_eq!(next.packs, vec!["linux", "postgres"]);
    assert_eq!(next.pack_versions, json!({"linux":1,"postgres":1}));
    let mut outdated = old.clone();
    outdated.pack_versions["linux"] = json!(0);
    assert!(edit.propose("linux", Some(&outdated), &old).is_err());
    let foreign = proposal(
        json!({"packs":["windows","revit"],"revit_year":"2025","verify":"./check.ps1","activate":false}),
    );
    let windows = foreign
        .propose("windows", None, &old)
        .unwrap_or_else(|e| panic!("{}", e.1));
    assert_eq!(windows.packs, vec!["revit", "windows"]);
    assert_eq!(windows.revit_year, "2025");
    assert_eq!(windows.named_checks, old.named_checks);
    assert!(!foreign.activate);
}

#[test]
fn reject_invalid_proposals_before_registration_or_pairing() {
    let old = saved();
    for invalid in [
        json!({"packs":["revit"]}),
        json!({"revit_year":"2025"}),
        json!({"verify":""}),
        json!({"verify":"# placeholder\ntrue"}),
        json!({"live_drive":"exit 0"}),
        json!({"live_drive":"ignored\u{0}suffix"}),
        json!({"verify":"a".repeat(8193)}),
        json!({"named_checks":[{"label":"Verification","script":"evil"}]}),
        json!({"named_checks":[{"label":"One","script":"go test"},{"label":"onE","script":"go test"}]}),
    ] {
        assert!(
            proposal(invalid.clone())
                .propose("linux", None, &old)
                .is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn server_operations_take_only_a_folder_or_a_handle() {
    for op in [
        json!({"action":"find_v1","folder":"~/Repos"}),
        json!({"action":"add_project","folder":"~/Repos/app"}),
        json!({"action":"export_v1","project":"p1"}),
        json!({"action":"check_export","project":"p1"}),
        json!({"action":"preview_import","project":"p1"}),
        json!({"action":"import_v1","project":"p1"}),
        json!({"action":"import_v1","project":"p1","accept_flagged":true}),
        json!({"action":"undo_import","project":"p1"}),
        json!({"action":"onboard_v1","folder":"~/Repos/app"}),
    ] {
        let parsed = action(op.clone());
        // Server DevOps only: never a project ADM chat or another member.
        assert!(parsed.allowed(Who::Server), "{op}");
        assert!(!parsed.allowed(Who::Adm { owner: true }) && !parsed.allowed(Who::Project));
    }
    for malformed in [
        r#"{"action":"export_v1","project":"p1","program":"/bin/sh"}"#,
        r#"{"action":"export_v1","project":"p1","args":["--output","/tmp/x"]}"#,
        r#"{"action":"find_v1","folder":"~/Repos","command":"ls"}"#,
        r#"{"action":"find_v1"}"#,
        r#"{"action":"import_v1","project":"p1","activate":true}"#,
        r#"{"action":"import_v1","project":"p1","token":"forged"}"#,
        r#"{"action":"onboard_v1","folder":["~/a","~/b"]}"#,
        r#"{"action":"run","program":"subfloor-v1-export"}"#,
    ] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn fleet_operations_take_only_handles_listed_names_and_fixed_words() {
    for op in [
        json!({"action":"add_device","device":"d1"}),
        json!({"action":"rename_machine","target":"m2","name":"Builder"}),
        json!({"action":"forget_machine","target":"m2"}),
        json!({"action":"register_box","target":"m2"}),
        json!({"action":"list_vms"}),
        json!({"action":"adopt_box","target":"m2","vm":"testbox1","snapshot":"clean"}),
        json!({"action":"test_box","target":"m2","do":"reset"}),
        json!({"action":"test_box","target":"m2","do":"restart"}),
        json!({"action":"pin_addon","addon":"a1"}),
        json!({"action":"server_update","do":"schedule"}),
        json!({"action":"cli_update","cli":"codex","do":"check"}),
        json!({"action":"audit"}),
        json!({"action":"audit","parts":["keys","access"]}),
        json!({"action":"cancel_work","work":"w1"}),
        json!({"action":"read_repo","project":"p1"}),
        json!({"action":"wait","target":"m2"}),
        json!({"action":"box_command","target":"m2","command":"ls /opt"}),
        json!({"action":"trust_device","device":"d1","account":"sfdev"}),
    ] {
        let parsed = action(op.clone());
        assert!(parsed.allowed(Who::Server), "{op}");
        assert!(!parsed.allowed(Who::Adm { owner: true }));
    }
    for malformed in [
        r#"{"action":"trust_device","device":"d1","account":"sfdev","host_key":"ssh-ed25519 AAAA"}"#,
        r#"{"action":"test_box","target":"m2","do":"create"}"#,
        r#"{"action":"test_box","target":"m2","do":"snapshot"}"#,
        r#"{"action":"test_box","target":"m2","do":"reset","snapshot":"clean"}"#,
        r#"{"action":"adopt_box","target":"m2","vm":"testbox1"}"#,
        r#"{"action":"adopt_box","target":"m2","vm":"testbox1","snapshot":"clean","uri":"qemu+ssh://elsewhere/system"}"#,
        r#"{"action":"add_device","device":"d1","address":"elsewhere.example.test"}"#,
        r#"{"action":"register_box","target":"m2","account":"root"}"#,
        r#"{"action":"pin_addon","addon":"a1","version":"9.9.9"}"#,
        r#"{"action":"server_update","do":"update"}"#,
        r#"{"action":"cli_update","cli":"codex","do":"update","command":"curl"}"#,
        r#"{"action":"audit","parts":["files"]}"#,
        r#"{"action":"audit","path":"/etc"}"#,
        r#"{"action":"read_repo","project":"p1","args":["show","HEAD:secrets"]}"#,
        r#"{"action":"read_repo","folder":"~/Repos/app"}"#,
        r#"{"action":"cancel_work","run":"00000000-0000-0000-0000-000000000000"}"#,
        r#"{"action":"install_package","name":"nginx"}"#,
        r#"{"action":"create_vm","name":"new"}"#,
    ] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}
