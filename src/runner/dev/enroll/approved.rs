//! Connections the owner approved in the app. The host proposes nothing here:
//! it reads a machine's host key, and after the owner's own tap writes one
//! private entry in the same form as a marked block of dev_ssh_config, so
//! both pass the same checks (`config`). Each entry has its own file and its
//! own known host key, and the server has one key for all of them.
use super::config;
use crate::runner::{dev::program, process};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;
use uuid::Uuid;

/// A machine as the owner sees it on the button, and as it is written down.
pub(crate) struct Entry<'a> {
    pub name: &'a str,
    pub platform: &'a str,
    pub address: &'a str,
    pub account: &'a str,
    /// Type and key, as in a known_hosts line.
    pub host_key: &'a str,
}

pub(super) fn dir(state: &Path) -> PathBuf {
    state.join("trusted-devices")
}

pub(super) fn known_hosts(entry: &Path) -> PathBuf {
    entry.with_extension("known-host")
}

/// The entry files, oldest id first.
pub(super) fn files(state: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir(state))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| Uuid::parse_str(n).is_ok())
        })
        .collect();
    files.sort();
    files
}

fn identity(state: &Path) -> PathBuf {
    state.join("dev-ssh").join("id_ed25519")
}

fn private_dir(path: &Path) -> Result<()> {
    Ok(fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)?)
}

/// Both folders exist before any agent starts: what is there is hidden from
/// agents (src/runner/confine.rs).
pub(crate) fn prepare(state: &Path) -> Result<()> {
    private_dir(&dir(state))?;
    private_dir(&state.join("dev-ssh"))
}

fn write(path: &Path, body: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(body.as_bytes())?;
    file.sync_all()?;
    Ok(fs::rename(tmp, path)?)
}

/// The server's own key for machines approved in the app: its public line.
/// Made once. Nobody types or sees the private half.
pub(crate) async fn public_key(state: &Path) -> Result<String> {
    let path = identity(state);
    if !path.exists() {
        private_dir(path.parent().context("key directory")?)?;
        let mut cmd = process::command(Path::new("/usr/bin/ssh-keygen"), Path::new("/"));
        cmd.args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "subfloor-server",
            "-f",
        ])
        .arg(&path);
        let (status, _, _) = timeout(
            Duration::from_secs(20),
            process::execute(&mut cmd, &[], |p| process::capture(p, 1024)),
        )
        .await
        .context("ssh-keygen")??;
        ensure!(
            status.success(),
            "ssh-keygen could not make the server's key"
        );
    }
    let line = fs::read_to_string(path.with_extension("pub"))?;
    let line = line.trim();
    ensure!(
        line.starts_with("ssh-ed25519 ") && line.len() < 512 && !line.contains('\n'),
        "The server's own key file is damaged"
    );
    Ok(line.to_owned())
}

/// The key as people compare it: SHA256:…
pub(crate) fn fingerprint(host_key: &str) -> Option<String> {
    let blob = host_key.split_ascii_whitespace().nth(1)?;
    let blob = base64::engine::general_purpose::STANDARD
        .decode(blob)
        .ok()?;
    let sum = base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(blob));
    Some(format!("SHA256:{sum}"))
}

/// The machine's host key, read by the server itself. `at` is the tailnet
/// address: the tailnet proves that the device there is the one it lists.
pub(crate) async fn scan(at: &str) -> Result<String> {
    let mut cmd = process::command(
        &program("SF_SSH_KEYSCAN", "/usr/bin/ssh-keyscan"),
        Path::new("/"),
    );
    cmd.args(["-T", "8", "-t", "ed25519,ecdsa,rsa", "--", at]);
    let (_, out, _) = timeout(
        Duration::from_secs(30),
        process::execute(&mut cmd, &[], |p| process::capture(p, 16 * 1024)),
    )
    .await
    .context("The machine did not answer")??;
    let text = String::from_utf8_lossy(&out.bytes).into_owned();
    for kind in ["ssh-ed25519", "ecdsa-sha2-nistp256", "ssh-rsa"] {
        let found = text.lines().find_map(|line| {
            let mut words = line.split_ascii_whitespace();
            let (_, k, key) = (words.next()?, words.next()?, words.next()?);
            (k == kind && !line.starts_with('#')).then(|| format!("{k} {key}"))
        });
        if let Some(key) = found.filter(|k| k.len() < 2048 && fingerprint(k).is_some()) {
            return Ok(key);
        }
    }
    bail!("The machine showed no SSH host key")
}

/// The same for one machine every time, so that approving it again after
/// taking it back finds the machine it was.
pub(crate) fn alias(address: &str) -> String {
    let sum = Sha256::digest(address.to_ascii_lowercase());
    let hex: String = sum[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("dev-{hex}")
}

fn body(state: &Path, e: &Entry) -> Result<String> {
    let alias = alias(e.address);
    let install = if e.platform == "linux" {
        " install"
    } else {
        ""
    };
    // A display name that would not parse, or that repeats the address, is
    // left out: the machine then goes by its handle.
    let label = if config::label(e.name) && !e.name.eq_ignore_ascii_case(e.address) {
        format!(" name={}", e.name)
    } else {
        String::new()
    };
    let text = format!(
        "# subfloor-dev {alias} tailscale {} {}{install}{label}\nHost {alias}\n    HostName {}\n    User {}\n    IdentityFile {}\n    IdentitiesOnly yes\n",
        e.platform,
        e.address,
        e.address,
        e.account,
        identity(state)
            .to_str()
            .context("The server's state folder needs a plain path")?,
    );
    ensure!(
        config::parse(&text, [0; 32])?.len() == 1 && fingerprint(e.host_key).is_some(),
        "This connection cannot be used"
    );
    Ok(text)
}

/// Whether an entry could be written for this machine at all: a named
/// account accepted by the SSH configuration parser, a tailnet address and no production.
pub(crate) fn valid(state: &Path, e: &Entry) -> bool {
    body(state, e).is_ok()
}

/// Write the entry the owner approved. From here the connection is trusted.
pub(crate) fn approve(state: &Path, id: Uuid, e: &Entry) -> Result<()> {
    let text = body(state, e)?;
    private_dir(&dir(state))?;
    let path = dir(state).join(id.to_string());
    write(
        &known_hosts(&path),
        &format!("{} {}\n", e.address, e.host_key),
    )?;
    write(&path, &text)
}

/// Take the entry back. The next connection is refused.
pub(crate) fn remove(state: &Path, id: Uuid) -> Result<()> {
    let path = dir(state).join(id.to_string());
    for file in [path.clone(), known_hosts(&path)] {
        match fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}
