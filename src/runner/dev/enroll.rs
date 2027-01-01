//! One owner-authorized device can serve many projects. A selection made
//! from a snapshot must survive a fresh comparison at each SSH boundary.
pub(crate) mod approved;
mod config;
pub(crate) use config::trusted_targets;

use super::{ALIVE, Machine, process, program, unreached};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fmt, path::Path, time::Duration};
use tokio::{process::Command, time::timeout};
use uuid::Uuid;

pub(super) const RUNNER: &[u8] = include_bytes!("../../../scripts/subfloor-dev-runner");
const LINUX: &str = include_str!("enroll/linux.py");
const CHANGED: &str = "The trusted dev connection changed. Refresh the device selection.";
const MISMATCH: &str = "Check that the dev machine matches its owner-approved connection.";
/// Runners earlier servers bundled and installed, by SHA-256. A copy that
/// still matches one is exactly what a server put there. Add the outgoing
/// digest here whenever scripts/subfloor-dev-runner changes.
const INSTALLED_BEFORE: [&str; 15] = [
    "d5aaf8e4f8fd4bd83ce7044244045076adeb4ead6edc00d778d0faf68535ed39", // 1.0.0
    "98f4d28570b7b73d020c12d6435f9e48cc15cb94ca28f5fd01d58082709a2d64", // 1.1.0
    "aed5d0720cfb6392ff58892ba6accac3a09cfb9b0e3b10e94cd4027848f3e87a", // 1.2.0
    "3f95523ba88623db93d8729994d2dede0ef19424dbac0a0442d29b5b840c541d", // 1.2.0
    "aa3197dda7a1facf07f66848e3164e9dc953384073117e68c69392e1f41d9b3f", // 1.3.0
    "4a83947ffbd03927a75f8a4019981d67bb8b9b373b91cceda971cbec3687ed8e", // 1.5.0
    "78117aef3bb97251f36533be272448c390774cbb86054ed9c3fc5d1fab214039", // 1.5.1
    "b563aefd26a02d9f5d1b486232af00e90697fb76f9d3c331daac27e01d8cfe4c", // 1.6.0
    "fe040f9ec9686467a1a298d206dd7424ec2ffd03eb8fd2f13940a062aeafd895", // 1.7.0 (alpha.25 and alpha.26)
    "be2df9779b7ffdb386b1ecb7fff83c8190b2d79a474cafed344914f8ac4cb749", // 1.7.1
    "16ae22649dcc624694439fca19aad0bfa8348570a98605703574466303e04783", // 1.7.2
    "8d541dd84275beabfe25886bb09cd7642c3122cdfe206d376afaed3c2a3c20ba", // 1.7.2
    "583ddcbf0e2edd83e5bd86593174cb372fbd46b9d5adb56e4881dd48078265b3", // 1.7.2
    "63ca534f3566bed295f87d85d47fb9ea55c7f1af7cf6f19918a23663d4a2d233", // 1.7.3
    "5da2a75787ed2c02e2f3bd48408b5863864e5479cc999082462439e515a40732", // 1.7.4
];

/// The bundled runner's version, as it reports itself.
pub(crate) fn bundled_version() -> &'static str {
    std::str::from_utf8(RUNNER)
        .ok()
        .and_then(|s| s.split("RUNNER_VERSION = \"").nth(1))
        .and_then(|s| s.split('"').next())
        .unwrap_or("current")
}

fn digest() -> String {
    format!("{:x}", Sha256::digest(RUNNER))
}

/// A normal call can only run the exact current bundle. Only setup under
/// the host reservation can install or replace it, on Linux or a tagged Mac.
pub(super) fn tagged_run() -> String {
    format!("/usr/bin/python3 -IS -c '{LINUX}' run {} tagged", digest())
}

pub(super) fn tagged_install(state: &Path, machine: Uuid) -> String {
    format!(
        "/usr/bin/python3 -IS -c '{LINUX}' install {} {} tagged",
        digest(),
        previous_digests(state, machine)
    )
}

/// What this server installed on a machine, kept in its private state.
fn pin_path(state: &Path, machine: Uuid) -> std::path::PathBuf {
    state.join("runner-pins").join(machine.to_string())
}

fn read_pin(state: &Path, machine: Uuid) -> Option<String> {
    let pin = std::fs::read_to_string(pin_path(state, machine)).ok()?;
    let pin = pin.trim();
    (pin.len() == 64 && pin.bytes().all(|c| c.is_ascii_hexdigit())).then(|| pin.to_owned())
}

fn previous_digests(state: &Path, machine: Uuid) -> String {
    let mut pins = INSTALLED_BEFORE.join(",");
    if let Some(pin) = read_pin(state, machine) {
        pins.push(',');
        pins.push_str(&pin);
    }
    pins
}

pub(super) fn write_pin(state: &Path, machine: Uuid) -> Result<()> {
    use std::{
        fs,
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    };
    let path = pin_path(state, machine);
    let dir = path.parent().context("pin directory")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(dir)?;
    let tmp = dir.join(format!(".{machine}.tmp"));
    let _ = fs::remove_file(&tmp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(digest().as_bytes())?;
    file.sync_all()?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Target {
    pub kind: String,
    pub platform: String,
    pub install: bool,
    pub address: String,
    pub runner: String,
    pub choice: String,
    pub name: Option<String>,
    pin: [u8; 32],
    hostname: String,
    user: String,
    port: u16,
    identity: String,
    /// The host key of a connection approved in the app. Without it, the
    /// server account's own known hosts.
    known_hosts: Option<std::path::PathBuf>,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Target")
            .field("choice", &self.choice)
            .finish_non_exhaustive()
    }
}

impl Target {
    pub fn current(&self, state: &Path) -> Result<()> {
        ensure!(trusted_targets(state)?.contains(self), CHANGED);
        Ok(())
    }

    /// Whether the owner still grants this very connection. Another entry
    /// written beside it changes nothing.
    pub(crate) fn granted(&self, state: &Path) -> bool {
        trusted_targets(state).is_ok_and(|all| {
            all.into_iter()
                .any(|t| Self { pin: self.pin, ..t } == *self)
        })
    }

    /// Another entry for the same machine, alias or display name.
    fn repeats(&self, other: &Self) -> bool {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        same(&self.address, &other.address)
            || same(&self.runner, &other.runner)
            || matches!((&self.name, &other.name), (Some(a), Some(b)) if same(a, b))
    }

    pub fn matches(&self, machine: &Machine) -> bool {
        self.kind == machine.kind
            && self.platform == machine.platform
            && self.address == machine.address
            && self.runner == machine.runner
    }

    pub fn bind(&self, machine: &mut Machine) -> Result<()> {
        ensure!(
            self.matches(machine) && machine.target.as_ref().is_none_or(|t| t == self),
            MISMATCH
        );
        machine.target = Some(self.clone());
        Ok(())
    }

    // Only the two packaged Linux actions can run here. All device-specific
    // values, including the UUID, stay out of remote command text.
    pub(super) fn ssh(&self, state: &Path, machine: &Machine, install: bool) -> Result<Command> {
        self.command(
            state,
            machine,
            if install { "install" } else { "run" },
            None,
        )
    }

    fn command(
        &self,
        state: &Path,
        machine: &Machine,
        action: &str,
        pins: Option<&str>,
    ) -> Result<Command> {
        ensure!(
            self.matches(machine) && (action == "run" || self.install),
            MISMATCH
        );
        let mut cmd = self.connect(state, machine)?;
        if self.install {
            let digest = digest();
            cmd.arg(match pins {
                Some(pins) => format!("/usr/bin/python3 -IS -c '{LINUX}' {action} {digest} {pins}"),
                None => format!("/usr/bin/python3 -IS -c '{LINUX}' {action} {digest}"),
            });
        } else {
            cmd.arg("subfloor-dev-runner");
        }
        Ok(cmd)
    }

    /// The SSH client for this connection, still without a remote command.
    pub(super) fn connect(&self, state: &Path, machine: &Machine) -> Result<Command> {
        ensure!(self.matches(machine), MISMATCH);
        self.current(state)?;
        let mut cmd = process::command(&program("SF_DEV_SSH", "/usr/bin/ssh"), Path::new("/"));
        cmd.args([
            "-F",
            "none",
            "-T",
            "-oBatchMode=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "-oConnectTimeout=5",
            ALIVE[0],
            ALIVE[1],
            "-oStrictHostKeyChecking=yes",
            "-oUpdateHostKeys=no",
            "-oIdentitiesOnly=yes",
            "-oPreferredAuthentications=publickey",
        ])
        .arg(format!("-oHostName={}", self.hostname))
        .arg(format!("-oUser={}", self.user))
        .arg(format!("-oPort={}", self.port))
        .arg(format!("-oIdentityFile={}", self.identity));
        if let Some(known) = &self.known_hosts {
            cmd.arg(format!("-oUserKnownHostsFile={}", known.display()))
                .arg("-oGlobalKnownHostsFile=/dev/null")
                .arg(format!("-oHostKeyAlias={}", self.hostname));
        }
        cmd.args(["--", &self.runner]);
        Ok(cmd)
    }

    pub async fn install(
        &self,
        state: &Path,
        machine: &Machine,
        authorize: impl Future<Output = Result<()>> + Send,
    ) -> Result<()> {
        ensure!(
            self.install && machine.target.as_ref() == Some(self) && self.matches(machine),
            MISMATCH
        );
        machine.preflight(state).await?;
        let mut data = serde_json::to_vec(
            &json!({"protocol":1, "operation":"install", "machine":machine.id}),
        )?;
        data.push(b'\n');
        data.extend_from_slice(RUNNER);
        // The inventory probe can outlive a cancellation or a grant.
        authorize.await?;
        let mut cmd = self.ssh(state, machine, true)?;
        let (status, out, err) = timeout(
            Duration::from_secs(15),
            process::execute(&mut cmd, &data, |p| process::capture(p, 1024)),
        )
        .await
        .context("Dev runner installation timed out. Check the SSH connection and retry.")?
        .context("Check SSH access to the dedicated dev account and retry.")?;
        unreached(status, &err);
        let receipt: Value = serde_json::from_slice(&out.bytes).unwrap_or_default();
        if out.truncated || !status.success() {
            bail!(match receipt["blocked"].as_str() {
                Some("manual") =>
                    "A runner already exists on PATH. Remove install from the dev marker and use manual pairing.",
                Some("binary") =>
                    "A different private runner exists. Have the owner review the installed version.",
                Some("pair") =>
                    "This account belongs to another dev machine. Use a fresh dedicated account.",
                Some("tools") =>
                    "Install Git and a POSIX shell on the Linux dev account and retry.",
                Some("account") =>
                    "Check that the Linux account has a nonzero UID and its runner files are private and link-free.",
                _ =>
                    "Check the verified SSH host key, dedicated dev account and /usr/bin/python3, then retry.",
            });
        }
        ensure!(
            receipt == json!({"protocol":1,"machine":machine.id,"paired":true}),
            "Check the installed dev runner and pairing before retrying."
        );
        // Remember what was installed, so a later server can tell its own
        // unchanged copy from one a person replaced.
        write_pin(state, machine.id)?;
        self.current(state)
    }

    /// Replace an installed runner with the bundled one, only when the
    /// copy on the machine is one a server installed and nobody changed.
    /// True when it was replaced.
    pub(super) async fn replace(&self, state: &Path, machine: &Machine) -> Result<bool> {
        ensure!(
            self.install && machine.target.as_ref() == Some(self) && self.matches(machine),
            MISMATCH
        );
        let pins = previous_digests(state, machine.id);
        let mut data = serde_json::to_vec(
            &json!({"protocol":1, "operation":"upgrade", "machine":machine.id}),
        )?;
        data.push(b'\n');
        data.extend_from_slice(RUNNER);
        machine.preflight(state).await?;
        let mut cmd = self.command(state, machine, "upgrade", Some(&pins))?;
        let (status, out, _) = timeout(
            Duration::from_secs(15),
            process::execute(&mut cmd, &data, |p| process::capture(p, 1024)),
        )
        .await
        .context("Replacing the dev runner timed out.")??;
        let receipt: Value = serde_json::from_slice(&out.bytes).unwrap_or_default();
        if out.truncated || !status.success() || receipt["machine"] != machine.id.to_string() {
            return Ok(false);
        }
        write_pin(state, machine.id)?;
        self.current(state)?;
        Ok(receipt["replaced"] == true)
    }

    pub fn instructions(&self, state: &Path, id: Uuid) -> String {
        // A public line, for a machine without Tailscale SSH.
        let key = self
            .known_hosts
            .as_ref()
            .and_then(|_| std::fs::read_to_string(state.join("dev-ssh/id_ed25519.pub")).ok())
            .map(|line| {
                format!(
                    "If the machine does not let the server in, turn on Tailscale SSH there, or add this line to ~/.ssh/authorized_keys of {} on it: {} ",
                    self.user,
                    line.trim()
                )
            })
            .unwrap_or_default();
        let step = if self.known_hosts.is_some() && self.install {
            "Check SSH, /usr/bin/python3 and Git, then retry."
        } else if self.install {
            "Check SSH, /usr/bin/python3 and Git, then retry. To use a manual runner on PATH, remove install from the dev marker."
        } else if self.platform == "windows" {
            "Put scripts/subfloor-dev-runner and subfloor-dev-runner.cmd on the dev account’s PATH with Python, Git and PowerShell."
        } else {
            "Put the executable scripts/subfloor-dev-runner on the dev account’s SSH PATH with Python 3 and Git."
        };
        format!(
            "{key}{step} For manual pairing, run subfloor-dev-runner --pair {id} once on the isolated dev account and retry."
        )
    }
}

/// Ends once the owner took the connection back, so what runs over it stops
/// too. Seen twice: a file being saved can be unreadable for a moment.
pub(crate) async fn withdrawn(granted: Option<&Target>, state: &Path) {
    let Some(target) = granted else {
        return std::future::pending().await;
    };
    let mut missing = 0;
    while missing < 2 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        missing = if target.granted(state) {
            0
        } else {
            missing + 1
        };
    }
}

/// Work over an approved connection. It is dropped, and with it the SSH client
/// and what it runs, when the connection is taken back.
pub(super) async fn while_granted<T>(
    granted: Option<&Target>,
    state: &Path,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        done = work => done,
        () = withdrawn(granted, state) => bail!(CHANGED),
    }
}

impl Machine {
    /// The owner-approved connection this machine uses now, if it has one.
    pub(crate) fn granted(&self, state: &Path) -> Option<Target> {
        self.target(state).ok().flatten()
    }

    /// Whether the owner approved a connection to this machine that is valid
    /// now, or set one up by hand.
    pub(crate) fn connected(&self, state: &Path) -> bool {
        trusted_targets(state).is_ok_and(|all| {
            all.iter().any(|t| {
                t.platform == self.platform && t.address.eq_ignore_ascii_case(&self.address)
            })
        }) || !self.runner.is_empty() && self.runner != approved::alias(&self.address)
    }

    pub fn bound(&self) -> bool {
        self.kind == "local" || self.target.as_ref().is_some_and(|t| t.matches(self))
    }

    pub(super) fn target(&self, state: &Path) -> Result<Option<Target>> {
        if let Some(t) = &self.target {
            ensure!(t.matches(self), MISMATCH);
            t.current(state)?;
            return Ok(Some(t.clone()));
        }
        if self.kind == "local" || self.runner.is_empty() {
            return Ok(None);
        }
        // Keep ordinary Build, review and manual checks working on a machine
        // installed through enrollment. Never downgrade a marked alias.
        let opted = trusted_targets(state)?.into_iter().find(|t| {
            t.runner.eq_ignore_ascii_case(&self.runner)
                || (t.kind == self.kind && t.address.eq_ignore_ascii_case(&self.address))
        });
        ensure!(opted.as_ref().is_none_or(|t| t.matches(self)), MISMATCH);
        Ok(opted)
    }

    pub(crate) async fn preflight(&self, state: &Path) -> Result<Option<Target>> {
        let target = self.target(state)?;
        let (available, why) = self.availability(state, target.is_some()).await;
        ensure!(available == Some(true), why);
        Ok(target)
    }
}

#[cfg(test)]
mod tests;
