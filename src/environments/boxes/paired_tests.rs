//! Exercise the real paired runner's file protocol from a different HOME.
//! Called under the host's check reservation in the handoff fixture.
use super::{App, Target, Uuid, json, lease};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, symlink},
    path::Path,
    process::{Command, Stdio},
};

pub(super) async fn stage(app: &App, machine: Uuid, project: Uuid, home: &Path) {
    let dev = home.with_file_name("sfdev");
    fs::create_dir(&dev).unwrap();
    let runner = || {
        let mut cmd = Command::new("scripts/subfloor-dev-runner");
        cmd.env_clear()
            .env("HOME", &dev)
            .env("PATH", "/usr/bin:/bin");
        cmd
    };
    let pair = runner()
        .arg("--pair")
        .arg(machine.to_string())
        .output()
        .unwrap();
    assert!(pair.status.success());
    let data = b"private paired input";
    let digest = format!("{:x}", Sha256::digest(data));
    let body = json!({"checking":true,"files":[["input",data.len(),digest,true]],"send":[digest]})
        .to_string();
    let header = json!({"protocol":1,"operation":"files","machine":machine,"project":project,"bytes":body.len()});
    let mut child = runner()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    write!(input, "{header}\n{body}").unwrap();
    input.write_all(data).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    let staging = dev.join(".sf-tests");
    let folder = staging.join(&project.to_string()[..8]);
    assert_eq!(fs::read(folder.join("files/input")).unwrap(), data);
    fs::write(folder.join("s/part"), b"interrupted").unwrap();

    let target = Target {
        peer_id: Some("box".into()),
        address: "box.example.ts.net".into(),
        account: "sf-test".into(),
    };
    let withheld = async || {
        lease::tidy(app, machine, &target, None, None)
            .await
            .unwrap()
            .is_some()
    };
    let config = dev.join(".config/subfloor-next");
    let workspace = config.join("drive-workspaces");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&workspace)
        .unwrap();
    let unknown = workspace.join("manual-notes.md");
    fs::write(&unknown, b"keep").unwrap();
    let lock = fs::File::open(config.join("runner.lock")).unwrap();
    lock.try_lock().unwrap();
    assert!(withheld().await);
    drop(lock);
    let marker = config.join("dev-machine");
    fs::write(&marker, Uuid::new_v4().to_string()).unwrap();
    assert!(withheld().await);
    fs::write(&marker, machine.to_string()).unwrap();
    assert!(withheld().await);
    assert_eq!(fs::read(&unknown).unwrap(), b"keep");
    fs::remove_file(&unknown).unwrap();
    let fake = workspace.join("candidate-00000000");
    symlink(home, &fake).unwrap();
    assert!(withheld().await);
    fs::remove_file(fake).unwrap();
    let redirect = staging.join("00000000");
    symlink(home, &redirect).unwrap();
    assert!(withheld().await);
    fs::remove_file(redirect).unwrap();
    assert_eq!(fs::read(folder.join("s/part")).unwrap(), b"interrupted");
    // A legacy copy may have been made before the first runner check.
    fs::remove_file(config.join("runner.lock")).unwrap();
    // Actual removal happens when the paired caller disappears.
}
