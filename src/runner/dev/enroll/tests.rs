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
fn windows_runner_lines_fit_cmd() {
    use crate::runner::remote::assert_windows_ssh_line;
    for action in ["run", "install", "upgrade"] {
        assert_windows_ssh_line(action, &windows_runner_line(action));
    }
    assert_windows_ssh_line("manual paired runner", super::super::MANUAL_RUNNER);
}

#[test]
fn tagged_setup_replaces_only_a_paired_known_copy() {
    for platform in ["linux", "darwin"] {
        let state = private();
        let state = state.path();
        let home = private();
        let root = home.path().join(".config/subfloor-next");
        let binary = root.join("bin/subfloor-dev-runner");
        let legacy = home.path().join(".local/bin/subfloor-dev-runner");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let pair = root.join("dev-machine");
        let id = Uuid::new_v4();
        let header = json!({"protocol":1,"operation":"install","machine":id});
        let input = state.join("input");
        write(
            &input,
            [format!("{header}\n").as_bytes(), RUNNER].concat(),
            0o600,
        );
        // Execute the fixed command locally. Only the bootstrap's platform
        // check is simulated for the isolated Mac account.
        let invoke = |command: String| {
            let script = command.replace(
                "import sys\n",
                &format!("import sys\nsys.platform = \"{platform}\"\n"),
            );
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .env_clear()
                .env("HOME", home.path())
                .env("PATH", format!("{}:/usr/bin:/bin", legacy.parent().unwrap().display()))
                .stdin(fs::File::open(&input).unwrap())
                .output()
                .unwrap();
            let receipt: Value = serde_json::from_slice(&out.stdout)
                .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
            assert_eq!(out.status.success(), receipt["blocked"].is_null());
            receipt
        };
        let setup = || invoke(tagged_install(state, id));
        assert!(
            tagged_install(state, id)
                .contains("fe040f9ec9686467a1a298d206dd7424ec2ffd03eb8fd2f13940a062aeafd895")
        );
        if platform == "darwin" {
            let approved = format!("/usr/bin/python3 -IS -c '{LINUX}' install {}", digest());
            assert_eq!(
                invoke(approved),
                json!({"protocol":1,"machine":id,"paired":true})
            );
            assert_eq!(fs::read_to_string(&pair).unwrap().trim(), id.to_string());
        }
        assert_eq!(setup()["paired"], true);
        write(&legacy, b"example hand-installed copy", 0o700);
        fs::remove_file(&binary).unwrap();
        assert_eq!(invoke(tagged_run())["blocked"], "binary");
        assert_eq!(setup()["paired"], true);
        assert_eq!(fs::read(&legacy).unwrap(), b"example hand-installed copy");
        let old = b"previous server bundle";
        write(&binary, old, 0o700);
        assert_eq!(setup()["blocked"], "binary");
        assert_eq!(fs::read(&binary).unwrap(), old);

        write_pin(state, id).unwrap();
        write(
            &pin_path(state, id),
            format!("{:x}", Sha256::digest(old)),
            0o600,
        );
        assert_eq!(invoke(tagged_run())["blocked"], "binary");
        fs::remove_file(&pair).unwrap();
        assert_eq!(setup()["blocked"], "pair");
        assert!(!pair.exists());
        let other = Uuid::new_v4().to_string();
        write(&pair, &other, 0o600);
        assert_eq!(setup()["blocked"], "pair");
        assert_eq!(fs::read_to_string(&pair).unwrap(), other);
        assert_eq!(fs::read(&binary).unwrap(), old);
        write(&pair, id.to_string(), 0o600);
        let marker = pair.metadata().unwrap().ino();
        write(&binary, "person changed this copy", 0o700);
        assert_eq!(setup()["blocked"], "binary");
        assert_eq!(
            fs::read_to_string(&binary).unwrap(),
            "person changed this copy"
        );
        write(&binary, old, 0o700);
        let link = root.join("second-copy");
        fs::hard_link(&binary, &link).unwrap();
        assert_eq!(setup()["blocked"], "account");
        fs::remove_file(link).unwrap();
        let lock = root.join("runner.lock");
        write(&lock, "", 0o600);
        let running = fs::File::open(&lock).unwrap();
        running.try_lock().unwrap();
        assert_eq!(setup()["blocked"], "busy");
        assert_eq!(fs::read(&binary).unwrap(), old);
        // A concurrent fork can still have a copy of the descriptor until exec.
        running.unlock().unwrap();
        let receipt = setup();
        assert_eq!(
            receipt,
            json!({"protocol":1,"machine":id,"paired":true,"replaced":true})
        );
        assert_eq!(fs::read(&binary).unwrap(), RUNNER);
        assert_eq!(binary.metadata().unwrap().mode() & 0o777, 0o700);
        let installed = binary.metadata().unwrap().ino();
        assert_eq!(setup()["paired"], true);
        assert_eq!(binary.metadata().unwrap().ino(), installed);
        assert_eq!(pair.metadata().unwrap().ino(), marker);
    }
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
    for platform in ["macos", "windows"] {
        write(&config, CONFIG.replace("linux", platform), 0o600);
        let target = read().unwrap().remove(0);
        assert!(target.install);
        if platform == "windows" {
            let device = machine(&target, Uuid::nil());
            let command = target.ssh(state.path(), &device, false).unwrap();
            let remote = command.as_std().get_args().last().unwrap().to_string_lossy();
            assert!(remote.len() <= 8191 && !remote.contains(&digest()));
            let request = b"{\"operation\":\"status\"}\n".to_vec();
            assert_eq!(runner_input(Some(&target), request.clone()),
                       [digest().as_bytes(), b"\n", request.as_slice()].concat());
        }
    }
    let other = CONFIG.replace("install ", "").replace("linux", "windows");
    write(&config, other, 0o600);
    let win = read().unwrap().remove(0);
    assert!(!win.install);
    assert!(
        win.instructions(state.path(), Uuid::new_v4())
            .contains(".cmd")
    );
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
        "BackendState":"Running", "Self":{"ID":"host"}, "Peer":{"a":{"ID":"guest","Online":online, "OS":os, "DNSName":"guest.example.ts.net.", "Tags":tags}}
    }).to_string(), 0o600)
    };
    fs::create_dir(&home).unwrap();
    write(&config, CONFIG, 0o600);
    let id = Uuid::new_v4();
    let _reservation = crate::environments::boxes::exclusion::fixture(id, "guest");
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
    let probe = machine(&t, id).inspect(state).await;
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
    let legacy = state.join("bin/subfloor-dev-runner");
    write(&legacy, RUNNER, 0o700);
    t.install(state, &m, async { Ok(()) }).await.unwrap();
    assert_eq!(fs::read(&binary).unwrap(), RUNNER);
    assert_eq!(fs::read(&legacy).unwrap(), RUNNER);
    assert_eq!(fs::read_to_string(&pairing).unwrap(), format!("{id}\n"));
    write(&config, CONFIG.replace(" install", ""), 0o600);
    let manual = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&manual, id);
    manual.bind(&mut m).unwrap();
    assert!(manual.install(state, &m, async { Ok(()) }).await.is_err());
    assert!(
        manual
            .instructions(state, id)
            .contains(&format!("--pair {id}"))
    );
    assert_eq!(m.inspect(state).await["runner"], true);
    write(&config, "Host dev-builder", 0o600);
    assert_eq!(machine(&manual, id).inspect(state).await["runner"], true);
    assert_eq!(m.inspect(state).await["runner"], false);

    // Taking the connection back ends what runs over it. Another entry
    // written beside it does not.
    write(&config, CONFIG, 0o600);
    let t = trusted_targets(state).unwrap().remove(0);
    let mut m = machine(&t, id);
    t.bind(&mut m).unwrap();
    let gate = state.join("hold-transport");
    write(&gate, "", 0o600);
    let call = m.call(state, Some(&t), json!({"operation":"check"}), &[]);
    let owner = async {
        while fs::read_to_string(&gate).unwrap() != "held" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        write(&config, format!("{CONFIG}\nHost another\n"), 0o600);
        tokio::time::sleep(Duration::from_secs(3)).await;
        fs::remove_file(&config).unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
    };
    tokio::pin!(call);
    tokio::select! {
        biased;
        ended = &mut call => {
            assert!(!config.exists(), "{ended:?}");
            assert_eq!(ended.unwrap_err().to_string(), CHANGED);
        }
        () = owner => panic!("the job outlived its connection"),
    }
}

const HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKkBFq0Jm6Xn1i9v1o0q2h2m0b1o8k3m3u0h6y1r2t3s";

fn entry(address: &str) -> approved::Entry<'_> {
    approved::Entry {
        name: "Bench",
        platform: "linux",
        address,
        account: "sfdev",
        host_key: HOST_KEY,
    }
}

/// An entry the owner approved in the app passes the same checks as a
/// hand-written one and pins the host key they saw.
#[test]
fn approved_entries_are_trusted_until_taken_back() {
    let state = private();
    let id = Uuid::new_v4();
    let bench = "bench.example.ts.net";
    approved::approve(state.path(), id, &entry(bench)).unwrap();
    let read = || trusted_targets(state.path()).unwrap();
    let t = read().remove(0);
    assert_eq!(
        (t.address.as_str(), t.name.as_deref()),
        (bench, Some("Bench"))
    );
    assert!(t.install && !t.runner.contains("bench"));
    let known = t.known_hosts.clone().unwrap();
    assert_eq!(
        fs::read_to_string(&known).unwrap(),
        format!("{bench} {HOST_KEY}\n")
    );
    let mut m = machine(&t, id);
    t.bind(&mut m).unwrap();
    let args: Vec<_> = t
        .connect(state.path(), &m)
        .unwrap()
        .as_std()
        .get_args()
        .map(|a| a.to_str().unwrap().to_owned())
        .collect();
    assert!(args.contains(&"-oGlobalKnownHostsFile=/dev/null".to_owned()));
    assert!(args.contains(&format!("-oUserKnownHostsFile={}", known.display())));
    assert!(args.contains(&"-oStrictHostKeyChecking=yes".to_owned()));

    // Another host key is another target: what was bound to it stops.
    fs::write(
        &known,
        format!("{bench} {}\n", HOST_KEY.replace("t3s", "t3t")),
    )
    .unwrap();
    assert!(t.current(state.path()).is_err() && t.connect(state.path(), &m).is_err());
    assert!(read().remove(0).current(state.path()).is_ok());
    // Readable by others, or without its host key: not trusted.
    fs::set_permissions(&known, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read().is_empty());
    fs::remove_file(&known).unwrap();
    assert!(read().is_empty());

    approved::approve(state.path(), id, &entry(bench)).unwrap();
    assert_eq!(read().len(), 1);
    // The owner's own file wins for the same machine.
    write(
        &state.path().join("dev_ssh_config"),
        CONFIG.replace("guest.example.ts.net", bench),
        0o600,
    );
    let kept = read();
    assert!(kept.len() == 1 && kept[0].known_hosts.is_none());
    fs::remove_file(state.path().join("dev_ssh_config")).unwrap();
    approved::remove(state.path(), id).unwrap();
    assert!(read().is_empty());
}

/// Nothing an agent can put in a proposal widens it.
#[test]
fn a_proposal_cannot_carry_more_than_a_dedicated_account() {
    let state = private();
    let ok = |e: &approved::Entry| approved::valid(state.path(), e);
    assert!(ok(&entry("bench.example.ts.net")));
    for address in [
        "bench",
        "prod.example.ts.net",
        "a b.example.ts.net",
        "127.0.0.1",
    ] {
        assert!(!ok(&entry(address)), "{address}");
    }
    for account in ["root", "Administrator", "sf\n    ProxyCommand x", "-oX", ""] {
        let e = approved::Entry {
            account,
            ..entry("bench.example.ts.net")
        };
        assert!(!ok(&e), "{account}");
    }
    // A name that would add a word to the marker is dropped, not written.
    let e = approved::Entry {
        name: "x install\nHost *",
        ..entry("bench.example.ts.net")
    };
    let id = Uuid::new_v4();
    approved::approve(state.path(), id, &e).unwrap();
    let t = trusted_targets(state.path()).unwrap().remove(0);
    assert!(t.name.is_none());
}

#[test]
fn a_fingerprint_reads_as_ssh_prints_it() {
    // SHA256 of the empty key body, as `ssh-keygen -lf` would show it.
    assert_eq!(
        approved::fingerprint("ssh-ed25519 ").as_deref(),
        None,
        "a key needs a body"
    );
    let shown = approved::fingerprint(HOST_KEY).unwrap();
    assert!(shown.starts_with("SHA256:") && shown.len() == 50 && !shown.ends_with('='));
}
