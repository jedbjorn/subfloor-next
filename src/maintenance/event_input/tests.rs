use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const DATE: &str = "2026-03-04T11:12:13Z";
const ALERT: &str = "dependabot_alert";
const PR: &str = "pull_request";

fn fixture() -> Profile {
    Profile {
        installation_id: 17,
        secret: Uuid::new_v4().simple().to_string(),
        pin: Vec::new(),
    }
}

fn alert() -> Value {
    json!({
        "action":"created","repository":{"id":21,"full_name":"sample/app"},"installation":{"id":17},
        "alert":{"number":4,"updated_at":DATE,"state":"open",
            "url":"https://api.github.com/repos/sample/app/dependabot/alerts/4",
            "security_advisory":{"description":"Private ⚠️"}}
    })
}

fn pull() -> Value {
    let repo = json!({"id":21,"full_name":"sample/app"});
    json!({
        "action":"opened","repository":repo,"installation":{"id":17},"number":4,
        "pull_request":{"id":10,"number":4,"updated_at":DATE,"state":"open",
            "url":"https://api.github.com/repos/sample/app/pulls/4",
            "user":{"id":49699333,"login":"dependabot[bot]","type":"Bot"},
            "head":{"repo":repo,"sha":"a".repeat(40),"ref":"PRIVATE"},"base":{"repo":repo},
            "body":"PRIVATE","title":"PRIVATE"}
    })
}

impl Profile {
    fn signed(&self, event: &str, body: &[u8]) -> Value {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).unwrap();
        mac.update(body);
        json!({"event":event,"delivery":Uuid::new_v4(),
            "signature":format!("sha256={:x}",mac.finalize().into_bytes()),
            "body_base64":STANDARD.encode(body)})
    }
    fn check(&self, event: &str, payload: &Value) -> Option<Event> {
        self.verify(
            self.signed(event, payload.to_string().as_bytes())
                .to_string()
                .as_bytes(),
        )
    }
}

#[test]
fn original_bytes_and_independent_digest() {
    let profile = fixture();
    let raw = format!(" {}\r\n", serde_json::to_string_pretty(&alert()).unwrap());
    let mut packet = profile.signed(ALERT, raw.as_bytes());
    let verify = |p: &Value| profile.verify(p.to_string().as_bytes());
    let first = verify(&packet).unwrap();
    assert_eq!(first.digest, Sha256::digest(raw.as_bytes()).to_vec());
    assert_eq!(first.number, 4);
    assert_eq!(first.updated_at, DATE);
    assert_eq!(first.repository_id, 21);
    assert!(matches!(first.kind, Kind::Alert));
    packet["delivery"] = json!(Uuid::new_v4());
    let second = verify(&packet).unwrap();
    assert_ne!(first.delivery, second.delivery);
    assert_eq!(first.digest, second.digest);
    assert!(fixture().verify(packet.to_string().as_bytes()).is_none());
    packet["event"] = json!(PR);
    assert!(verify(&packet).is_none());
    packet["event"] = json!(ALERT);
    packet["body_base64"] = json!(STANDARD.encode(raw.trim_end()));
    assert!(verify(&packet).is_none());
    let ambiguous = raw.replacen('{', r#"{"action":"created","#, 1);
    assert!(verify(&profile.signed(ALERT, ambiguous.as_bytes())).is_none());
}

#[test]
fn exact_alert_identity_and_open_state() {
    let profile = fixture();
    for (field, invalid) in [
        ("/action", json!("fixed")),
        ("/repository/id", json!(0)),
        ("/repository/full_name", json!("sample/../app")),
        ("/installation/id", json!(18)),
        ("/installation", json!([17])),
        ("/alert/number", json!(5)),
        (
            "/alert/url",
            json!("https://api.github.com/repos/sample/app/code-scanning/alerts/4"),
        ),
        ("/alert/state", json!("dismissed")),
        ("/alert/updated_at", json!("2026-02-29T11:12:13Z")),
        ("/alert/updated_at", json!("2026-03-04T11:12:13Z\n")),
        ("/alert/updated_at", json!("2026-03-04T11:12:13+01:00")),
        ("/alert/updated_at", json!("2026-03-04T25:00:00Z")),
    ] {
        let mut payload = alert();
        *payload.pointer_mut(field).unwrap() = invalid;
        assert!(profile.check(ALERT, &payload).is_none(), "{field}");
    }
    let mut payload = alert();
    payload["action"] = json!("reopened");
    assert!(profile.check(ALERT, &payload).is_some());
    payload["pull_request"] = pull()["pull_request"].clone();
    assert!(profile.check(ALERT, &payload).is_none());
    assert!(profile.check(PR, &payload).is_none());
}

#[test]
fn exact_dependabot_pull_identity() {
    let profile = fixture();
    for action in ["opened", "reopened", "synchronize"] {
        let mut payload = pull();
        payload["action"] = json!(action);
        let pr = profile.check(PR, &payload).unwrap();
        assert!(matches!(pr.kind, Kind::Pull{id:10, head} if head=="a".repeat(40)));
        assert!(profile.check(ALERT, &payload).is_none());
    }
    for (field, invalid) in [
        ("/action", json!("closed")),
        ("/number", json!(5)),
        ("/pull_request/id", json!(0)),
        ("/pull_request/user/id", json!(12)),
        ("/pull_request/user/login", json!("other")),
        ("/pull_request/user/type", json!("User")),
        ("/pull_request/head/sha", json!("short")),
        ("/pull_request/base/repo/id", json!(22)),
        ("/pull_request/head/repo/full_name", json!("fork/app")),
    ] {
        let mut payload = pull();
        *payload.pointer_mut(field).unwrap() = invalid;
        assert!(profile.check(PR, &payload).is_none(), "{field}");
    }
}

#[test]
fn private_file_reinstallation_pairing_and_checkout_boundaries() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = dir.join("profile");
    let pairing = dir.join("serve.json");
    let install = |file: &Path| {
        let f = tempfile::NamedTempFile::new_in(dir).unwrap();
        fs::write(
            f.path(),
            json!({"installation_id":17,"secret":"a".repeat(32)}).to_string(),
        )
        .unwrap();
        f.persist(file).unwrap();
    };
    let pin = |file: &Path| Profile::open(file, dir, None, b"owner").map(|p| p.pin);
    install(&path);
    let initial = pin(&path).unwrap();
    assert_eq!(pin(&path).unwrap(), initial);
    install(&path);
    assert_ne!(pin(&path).unwrap(), initial);
    assert_ne!(
        Profile::open(&path, dir, None, b"changed").unwrap().pin,
        pin(&path).unwrap()
    );
    let paired = || Profile::open(&path, dir, Some(&pairing), b"owner").map(|p| p.pin);
    assert!(paired().is_none());
    install(&pairing);
    let old = paired().unwrap();
    assert_ne!(pin(&path).unwrap(), old);
    install(&pairing);
    assert_ne!(paired().unwrap(), old);

    let link = dir.join("link");
    symlink(&path, &link).unwrap();
    assert!(pin(&link).is_none());
    fs::remove_file(&link).unwrap();
    fs::hard_link(&path, &link).unwrap();
    assert!(pin(&path).is_none());
    fs::remove_file(&link).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(pin(&path).is_none());
    install(&path);
    let worktrees = dir.join("worktrees");
    fs::create_dir(&worktrees).unwrap();
    let inside = worktrees.join("profile");
    install(&inside);
    assert!(pin(&inside).is_none());
    assert!(pin(&worktrees.join("../profile")).is_none());
    let marker = dir.join(".git");
    fs::create_dir(&marker).unwrap();
    assert!(pin(&path).is_none());
    fs::remove_dir(&marker).unwrap();
    fs::write(&marker, b"gitdir: fixture").unwrap();
    assert!(pin(&path).is_none());
    fs::remove_file(&marker).unwrap();
    assert!(pin(&path).is_some());
    for bytes in [
        json!({"installation_id":17,"secret":"a".repeat(31)}).to_string(),
        json!({"installation_id":17,"secret":"a".repeat(32),"extra":true}).to_string(),
        json!({"installation_id":0,"secret":"a".repeat(32)}).to_string(),
        json!([17, "a".repeat(32)]).to_string(),
        " ".repeat(4097),
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(pin(&path).is_none());
    }
}

#[test]
fn signed_check_and_pull_deliveries_are_hints_only() {
    let profile = fixture();
    let repo = json!({"id":21,"full_name":"sample/app"});
    let head = "c".repeat(40);
    let run = json!({"action":"completed","repository":repo,"installation":{"id":17},
        "check_run":{"head_sha":head,"name":"PRIVATE","pull_requests":[{"number":7}]}});
    let hint = |event: &str, payload: &Value| {
        profile.hint(
            profile
                .signed(event, payload.to_string().as_bytes())
                .to_string()
                .as_bytes(),
        )
    };
    let found = hint("check_run", &run).unwrap();
    assert_eq!(
        (found.repository.as_str(), found.numbers.as_slice()),
        ("sample/app", &[7][..])
    );
    assert_eq!(found.heads, std::slice::from_ref(&head));
    // A check run is never a Dependabot event.
    assert!(profile.check("check_run", &run).is_none());
    let suite = json!({"action":"completed","repository":repo,"installation":{"id":17},
        "check_suite":{"head_sha":head,"pull_requests":[]}});
    assert_eq!(
        hint("check_suite", &suite).unwrap().heads,
        std::slice::from_ref(&head)
    );
    let status = json!({"repository":repo,"installation":{"id":17},"sha":head,"state":"failure"});
    assert!(hint("status", &status).unwrap().numbers.is_empty());
    let mut ours = pull();
    ours["action"] = json!("closed");
    ours["pull_request"]["user"] = json!({"id":5,"login":"PRIVATE","type":"User"});
    assert_eq!(hint(PR, &ours).unwrap().numbers, [4]);
    // Unsigned, another installation, a bad head or a mismatched number: nothing.
    let mut packet = profile.signed("check_run", run.to_string().as_bytes());
    packet["signature"] = json!(format!("sha256={}", "0".repeat(64)));
    assert!(profile.hint(packet.to_string().as_bytes()).is_none());
    for (event, mut payload, field, invalid) in [
        ("check_run", run.clone(), "/installation/id", json!(18)),
        (
            "check_run",
            run.clone(),
            "/check_run/head_sha",
            json!("C".repeat(40)),
        ),
        ("status", status.clone(), "/sha", json!("short")),
        (PR, ours.clone(), "/number", json!(5)),
    ] {
        *payload.pointer_mut(field).unwrap() = invalid;
        if event == "check_run" && field == "/check_run/head_sha" {
            payload["check_run"]["pull_requests"] = json!([]);
        }
        assert!(hint(event, &payload).is_none(), "{field}");
    }
    assert!(hint(ALERT, &alert()).is_none());
    assert!(hint("check_run", &status).is_none());
}
