use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

const CONFIG: &str =
    "# subfloor-dev dev-builder tailscale linux guest.example.ts.net install name=Builder
Host dev-builder
    HostName guest.example.ts.net
    User sfdev
    IdentityFile ~/.ssh/dev
    IdentitiesOnly yes
";

fn write(path: &Path, bytes: impl AsRef<[u8]>, mode: u32) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn private() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[test]
fn config_uses_only_exact_private_literal_grants() {
    let state = private();
    let config = state.path().join("dev_ssh_config");
    let read = || trusted_targets(state.path());
    assert!(read().unwrap().is_empty());
    write(&config, "Host manual\n    ProxyJump personal-host\n", 0o400);
    assert!(read().unwrap().is_empty());
    fs::remove_file(&config).unwrap();
    for invalid in [
        CONFIG.replace("Host dev-builder", "Host *"),
        CONFIG.replace("Host dev-builder", "Host different"),
        CONFIG.replace("dev-builder", "-oProxyCommand=x"),
        CONFIG.replace("dev-builder", "sf-prod"),
        CONFIG.replace("guest.example", "prod.example"),
        CONFIG.replace("guest.example.ts.net", "a;b"),
        CONFIG.replace(" tailscale ", " unsupported "),
        // Only tailnet devices: no libvirt domain, private or short address.
        CONFIG.replace(" tailscale ", " vm "),
        CONFIG.replace(
            " tailscale linux guest.example.ts.net ",
            " vm linux builder-01 ",
        ),
        CONFIG.replace("guest.example.ts.net", "guest.example.com"),
        CONFIG.replace("guest.example.ts.net", "192.0.2.10"),
        CONFIG.replace("guest.example.ts.net", "guest"),
        CONFIG.replace("HostName guest.example.ts.net", "HostName 192.0.2.10"),
        CONFIG.replace(
            "HostName guest.example.ts.net",
            "HostName other.example.ts.net",
        ),
        CONFIG.replace("linux", "macos"),
        CONFIG.replace("linux", "windows"),
        CONFIG.replace("sfdev", "root"),
        CONFIG.replace("sfdev", "sfdev\n    User other"),
        CONFIG.replace("sfdev", "sfdev\n    ProxyCommand arbitrary"),
        CONFIG.replace("sfdev", "sfdev\n    StrictHostKeyChecking no"),
        CONFIG.replace("sfdev", "sfdev\n    Port 0"),
        CONFIG.replace("~/.ssh/dev", "../../other"),
        CONFIG.replace("~/.ssh/dev", "~/.ssh/%h"),
        CONFIG.replace("guest.example.ts.net", "127.0.0.1"),
        CONFIG.replace("name=Builder", "name=dev-builder"),
        CONFIG.replace("name=Builder", "name=guest.example.ts.net"),
        CONFIG.replace("name=Builder", "name=Local"),
        CONFIG.replace("name=Builder", "name=Injected arg"),
        CONFIG.replace("install", "install install"),
        CONFIG.replace("install", "upgrade"),
        format!("{CONFIG}Host DEV-BUILDER\n"),
        format!("{CONFIG}{CONFIG}"),
    ] {
        write(&config, invalid, 0o600);
        assert!(read().is_err());
    }
    write(&config, CONFIG, 0o644);
    assert!(read().is_err());
    write(
        &config,
        CONFIG.replace("guest.example.ts.net", "100.64.0.7"),
        0o600,
    );
    assert_eq!(read().unwrap()[0].address, "100.64.0.7");
    write(&config, CONFIG, 0o600);
    let old = read().unwrap().remove(0);
    assert_eq!(old.name.as_deref(), Some("Builder"));
    assert!(!format!("{old:?}").contains("dev-builder"));
    old.current(state.path()).unwrap();
    let link = state.path().join("link");
    fs::hard_link(&config, &link).unwrap();
    assert!(read().is_err());
    fs::remove_file(&config).unwrap();
    symlink(&link, &config).unwrap();
    assert!(read().is_err());
    fs::remove_file(&config).unwrap();
    write(&config, CONFIG, 0o600);
    assert!(old.current(state.path()).is_err());
    assert_eq!(read().unwrap()[0].choice, old.choice);
    let checkout = state.path().join(".git");
    fs::create_dir(&checkout).unwrap();
    assert!(read().is_err());
    fs::remove_dir(&checkout).unwrap();
    let other = CONFIG.replace("install ", "").replace("linux", "windows");
    write(&config, other, 0o600);
    let win = read().unwrap().remove(0);
    assert!(!win.install);
    assert!(win.instructions(Uuid::new_v4()).contains(".cmd"));
    fs::set_permissions(state.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(read().is_err());
}

fn machine(target: &Target, id: Uuid) -> Machine {
    Machine {
        id,
        revision: 1,
        kind: target.kind.clone(),
        platform: target.platform.clone(),
        address: target.address.clone(),
        runner: target.runner.clone(),
        target: None,
    }
}

// Use a separate process to pin the transport in a private env without
// racing other tests or ever calling a real transport.
#[tokio::test]
async fn isolated_enrollment() {
    const FAKE: &str = include_str!("../../../../tests/ops_transport.py");
    if std::env::var_os("ENROLL_FIXTURE").is_none() {
        let tmp = private();
        let executable = tmp.path().join("fixture");
        write(&executable, FAKE, 0o700);
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runner::dev::enroll::tests::isolated_enrollment",
                "--nocapture",
            ])
            .env_clear()
            .env("ENROLL_FIXTURE", tmp.path())
            .env("SF_DEV_SSH", &executable)
            .env("SF_TAILSCALE", &executable)
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = std::env::var_os("ENROLL_FIXTURE").unwrap();
    let state = Path::new(&dir);
    for var in ["SF_DEV_SSH", "SF_TAILSCALE"] {
        assert_eq!(program(var, ""), state.join("fixture"));
    }
    assert_eq!(fs::read_to_string(state.join("fixture")).unwrap(), FAKE);
    assert!(!LINUX.contains('\''));
    let config = state.join("dev_ssh_config");
    let home = state.join("guest");
    let root = home.join(".config/subfloor-next");
    let binary = root.join("bin/subfloor-dev-runner");
    let pairing = root.join("dev-machine");
    let contact = state.join("contact");
    // The device is reached only by its tailnet name.
    let inventory = |tags: Value, os: &str, online: bool| {
        write(&state.join("tailnet"), json!({
        "BackendState":"Running", "Peer":{"a":{"Online":online, "OS":os, "DNSName":"guest.example.ts.net.", "Tags":tags}}
    }).to_string(), 0o600)
    };
    fs::create_dir(&home).unwrap();
    write(&config, CONFIG, 0o600);
    let id = Uuid::new_v4();
    let t = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&t, id);
    assert!(!m.bound());
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    m.runner = "--other".into();
    assert!(t.bind(&mut m).is_err());
    m.runner = t.runner.clone();
    m.address = "different".into();
    assert!(t.bind(&mut m).is_err());
    m.address = t.address.clone();
    t.bind(&mut m).unwrap();
    assert!(m.bound());
    inventory(json!(["tag:sf-test"]), "linux", false);
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert_eq!(m.inspect(state).await["runner"], false);
    assert!(!contact.exists() && !root.exists());
    inventory(json!(["tag:sf-test"]), "linux", true);
    assert!(
        t.install(state, &m, async { bail!("Grant revoked") })
            .await
            .is_err()
    );
    assert!(!contact.exists() && !root.exists());
    symlink(state, home.join(".config")).unwrap();
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    fs::remove_file(home.join(".config")).unwrap();
    assert!(!state.join("subfloor-next").exists());
    t.install(state, &m, async { Ok(()) }).await.unwrap();
    let before = (
        binary.metadata().unwrap().ino(),
        pairing.metadata().unwrap().ino(),
    );
    assert_eq!(fs::read(&binary).unwrap(), RUNNER);
    assert_eq!(fs::read_to_string(&pairing).unwrap(), format!("{id}\n"));
    t.install(state, &m, async { Ok(()) }).await.unwrap();
    assert_eq!(
        before,
        (
            binary.metadata().unwrap().ino(),
            pairing.metadata().unwrap().ino()
        )
    );
    assert_eq!(m.inspect(state).await["runner"], true);
    assert_eq!(machine(&t, id).inspect(state).await["runner"], true);

    // A copy this server pinned and nobody changed is replaced by the
    // bundled runner on the next check, and pinned again.
    assert_eq!(read_pin(state, id), Some(digest()));
    let old: &[u8] = b"#!/usr/bin/python3\n# An earlier runner this server installed\n";
    write(&binary, old, 0o700);
    write(
        &pin_path(state, id),
        format!("{:x}", Sha256::digest(old)),
        0o600,
    );
    let probe = m.inspect(state).await;
    assert_eq!(probe["runner"], true, "{probe}");
    assert!(
        probe["detail"]
            .as_str()
            .unwrap()
            .contains("replaced the runner it installed")
    );
    assert_eq!(fs::read(&binary).unwrap(), RUNNER);
    assert_eq!(read_pin(state, id), Some(digest()));
    assert_eq!(
        m.inspect(state).await["detail"],
        "Paired dev runner is online."
    );
    // A copy a person changed is theirs: left alone, with the fix named.
    write(&binary, "changed by a person", 0o700);
    let probe = m.inspect(state).await;
    assert_eq!(probe["runner"], false);
    assert_eq!(probe["detail"], super::super::STALE_INSTALL);
    assert_eq!(fs::read_to_string(&binary).unwrap(), "changed by a person");
    write(&binary, RUNNER, 0o700);
    assert_eq!(m.inspect(state).await["runner"], true);

    m.id = Uuid::new_v4();
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert_eq!(m.inspect(state).await["runner"], false);
    assert_eq!(fs::read_to_string(&pairing).unwrap(), format!("{id}\n"));
    m.id = id;
    fs::remove_file(&contact).unwrap();
    write(&config, CONFIG.replace("sfdev", "other"), 0o600);
    assert_eq!(m.inspect(state).await["runner"], false);
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    fs::remove_file(&config).unwrap();
    assert_eq!(m.inspect(state).await["runner"], false);
    assert!(!contact.exists());

    // Removal between the availability probe and SSH must also fail.
    write(&config, CONFIG, 0o600);
    write(&state.join("remove"), "", 0o600);
    let t = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&t, id);
    t.bind(&mut m).unwrap();
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert!(!contact.exists() && !config.exists());
    fs::remove_file(state.join("remove")).unwrap();

    write(&config, CONFIG, 0o600);
    let t = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&t, id);
    t.bind(&mut m).unwrap();
    // The retired tag:sf-dev and any production tag are refused.
    for tags in [
        json!([]),
        json!(["tag:sf-dev"]),
        json!(["tag:sf-test2"]),
        json!(["tag:sf-test", "tag:sf-prod"]),
        json!(["tag:sf-test", "tag:prod-db"]),
    ] {
        inventory(tags, "linux", true);
        assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
        assert_eq!(m.inspect(state).await["runner"], false);
    }
    inventory(json!(["tag:sf-test"]), "windows", true);
    assert_eq!(m.inspect(state).await["runner"], false);
    assert!(!contact.exists());
    inventory(json!(["tag:sf-test"]), "linux", true);
    assert_eq!(m.inspect(state).await["runner"], true);
    write(&binary, "private file", 0o700);
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert_eq!(m.inspect(state).await["runner"], false);
    assert_eq!(fs::read_to_string(&binary).unwrap(), "private file");
    fs::remove_file(&binary).unwrap();
    symlink(&pairing, &binary).unwrap();
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert_eq!(fs::read_to_string(&pairing).unwrap(), format!("{id}\n"));
    fs::remove_file(&binary).unwrap();

    fs::create_dir(state.join("bin")).unwrap();
    write(&state.join("bin/subfloor-dev-runner"), RUNNER, 0o700);
    assert!(t.install(state, &m, async { Ok(()) }).await.is_err());
    assert!(!binary.exists());
    write(&config, CONFIG.replace(" install", ""), 0o600);
    let manual = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&manual, id);
    manual.bind(&mut m).unwrap();
    assert!(manual.install(state, &m, async { Ok(()) }).await.is_err());
    assert!(manual.instructions(id).contains(&format!("--pair {id}")));
    assert_eq!(m.inspect(state).await["runner"], true);
    write(&config, "Host dev-builder", 0o600);
    assert_eq!(machine(&manual, id).inspect(state).await["runner"], true);
    assert_eq!(m.inspect(state).await["runner"], false);
}
