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

pub(super) const RUNNER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/subfloor-dev-runner"));
const WINDOWS: &str = include_str!("enroll/windows.py");
const LINUX: &str = include_str!("enroll/linux.py");
const CHANGED: &str = "The trusted dev connection changed. Refresh the device selection.";
const MISMATCH: &str = "Check that the dev box matches its owner-approved connection.";
/// SHA-256 digests of runners shipped in earlier releases.
const INSTALLED_BEFORE: [&str; 9] = [
    "d5aaf8e4f8fd4bd83ce7044244045076adeb4ead6edc00d778d0faf68535ed39", // 1.0.0
    "3f95523ba88623db93d8729994d2dede0ef19424dbac0a0442d29b5b840c541d", // 1.2.0
    "aa3197dda7a1facf07f66848e3164e9dc953384073117e68c69392e1f41d9b3f", // 1.3.0
    "4a83947ffbd03927a75f8a4019981d67bb8b9b373b91cceda971cbec3687ed8e", // 1.5.0
    "78117aef3bb97251f36533be272448c390774cbb86054ed9c3fc5d1fab214039", // 1.5.1
    "b563aefd26a02d9f5d1b486232af00e90697fb76f9d3c331daac27e01d8cfe4c", // 1.6.0
    "fe040f9ec9686467a1a298d206dd7424ec2ffd03eb8fd2f13940a062aeafd895", // 1.7.0 (alpha.25 and alpha.26)
    "583ddcbf0e2edd83e5bd86593174cb372fbd46b9d5adb56e4881dd48078265b3", // 1.7.2
    "63ca534f3566bed295f87d85d47fb9ea55c7f1af7cf6f19918a23663d4a2d233", // 1.7.3
];

fn windows_runner_line(action: &str) -> String {
    super::super::remote::python_line(
        "windows",
        &WINDOWS.replace("@RUNNER_VERSION@", bundled_version()),
        &[action],
    )
}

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

/// The Windows launcher reads this fixed-size pin without consuming any of
/// the runner request that follows on the same connection.
pub(super) fn runner_input(target: Option<&Target>, request: Vec<u8>) -> Vec<u8> {
    if !target.is_some_and(|target| target.install && target.platform == "windows") {
        return request;
    }
    let mut input = digest().into_bytes();
    input.push(b'\n');
    input.extend(request);
    input
}

/// A normal call can only run the exact current bundle. Only setup under
/// the host reservation can install or replace it, on Linux or a tagged Mac.
pub(super) fn tagged_run() -> String {
    format!("/usr/bin/python3 -IS -c '{LINUX}' run {} tagged", digest())
}

pub(super) fn tagged_install(state: &Path, machine: Uuid) -> String {
    format!(
        "/usr/bin/python3 -IS -c '{}' install {} {} tagged",
        LINUX.replace("@RUNNER_VERSION@", bundled_version()),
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

    // Only the packaged runner actions can run here. All device-specific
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
        if self.install && self.platform == "windows" {
            let remote = windows_runner_line(action);
            ensure!(remote.len() <= 8191, "The Windows runner command exceeds the Windows command line limit.");
            cmd.arg(remote);
        } else if self.install {
            let digest = digest();
            let python = if self.platform == "macos" {
                "PATH=/opt/homebrew/bin:/usr/local/bin:$PATH python3"
            } else {
                "/usr/bin/python3"
            };
            let script = LINUX.replace("@RUNNER_VERSION@", bundled_version());
            cmd.arg(match pins {
                Some(pins) => format!("{python} -IS -c '{script}' {action} {digest} {pins}"),
                None => format!("{python} -IS -c '{script}' {action} {digest}"),
            });
        } else {
            cmd.arg(super::MANUAL_RUNNER);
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
        if self.platform == "windows" {
            data.extend_from_slice(previous_digests(state, machine.id).as_bytes());
            data.push(b'\n');
        }
        data.extend_from_slice(RUNNER);
        let data = runner_input(Some(self), data);
        // The inventory probe can outlive a cancellation or a grant.
        authorize.await?;
        let mut cmd = self.ssh(state, machine, true)?;
        let (status, out, err) = timeout(
            Duration::from_secs(45),
            process::execute(&mut cmd, &data, |p| process::capture(p, 1024)),
        )
        .await
        .context("Dev runner installation timed out. Check the SSH connection and retry.")?
        .context("Check SSH access to the approved box account and retry.")?;
        unreached(status, &err);
        let receipt: Value = serde_json::from_slice(&out.bytes).unwrap_or_default();
        if out.truncated || !status.success() {
            bail!(match receipt["blocked"].as_str() {
                Some("busy") if !out.truncated => return Err(super::MachineBusy("The paired runner is busy.").into()),
                Some("binary") =>
                    "A different private runner exists. Ask the server owner to review the installed version.",
                Some("pair") =>
                    "This account belongs to another dev box. Use a fresh dedicated account.",
                Some("tools") =>
                    "Make Git and the platform shell available on the approved box account, then retry.",
                Some("account") =>
                    "Check that the box account has a nonzero UID and its runner files are private and link-free.",
                _ =>
                    "Check the verified SSH host key, approved box account and Python, then retry.",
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

    /// Install the bundled runner beside a legacy launcher or update an
    /// existing copy whose digest or paired status identifies it.
    pub(super) async fn replace(&self, state: &Path, machine: &Machine) -> Result<bool> {
        ensure!(
            self.install && self.matches(machine),
            MISMATCH
        );
        let pins = previous_digests(state, machine.id);
        let mut data = serde_json::to_vec(
            &json!({"protocol":1, "operation":"upgrade", "machine":machine.id}),
        )?;
        data.push(b'\n');
        if self.platform == "windows" {
            data.extend_from_slice(previous_digests(state, machine.id).as_bytes());
            data.push(b'\n');
        }
        data.extend_from_slice(RUNNER);
        let data = runner_input(Some(self), data);
        machine.preflight(state).await?;
        let mut cmd = self.command(state, machine, "upgrade", Some(&pins))?;
        let (status, out, _) = timeout(
            Duration::from_secs(35),
            process::execute(&mut cmd, &data, |p| process::capture(p, 1024)),
        )
        .await
        .context("Replacing the dev runner timed out.")??;
        let receipt: Value = serde_json::from_slice(&out.bytes).unwrap_or_default();
        if !out.truncated && receipt["blocked"] == "busy" {
            return Err(super::MachineBusy("The paired runner is busy.").into());
        }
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
        let step = if self.platform == "windows" && self.install {
            "Check SSH and that Python, Git and PowerShell are on the approved account’s PATH, then retry setup."
        } else if self.known_hosts.is_some() && self.install {
            "Check SSH, /usr/bin/python3 and Git, then retry."
        } else if self.install {
            "Check SSH, /usr/bin/python3 and Git, then retry. To use a manual runner on PATH, remove install from the dev marker."
        } else if self.platform == "windows" {
            "Put scripts/subfloor-dev-runner and scripts/subfloor-dev-runner.cmd from this server’s release package on the dev account’s PATH with Python, Git and PowerShell."
        } else {
            "Put the executable scripts/subfloor-dev-runner from this server’s release package on the dev account’s SSH PATH with Python 3 and Git."
        };
        format!(
            "{key}{step} For manual pairing, run subfloor-dev-runner --pair {id} once on the approved box account and retry."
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
    /// A host operation under the pool's claim can use the owner's SSH
    /// grant directly after confirming the recorded peer.
    pub(crate) async fn approved_box_client(
        &self, app: &crate::App, guest: &super::super::boxes::Target,
    ) -> Result<Option<Command>> {
        let state = &app.cfg.state;
        let Some(device) = self.pool_connection(&app.db, state).await? else { return Ok(None); };
        let status = super::super::boxes::status().await?;
        ensure!(super::super::boxes::authorize(&status, guest).map_err(anyhow::Error::msg)?,
                "The box is offline.");
        let peer = guest.peer_id.as_deref().context("The box has no verified identity.")?;
        ensure!(device.matches_peer(state, &status, peer), "The approved connection identifies a different guest.");
        let target = device.target(state)?;
        let (available, why) = device.route_for(&status, target.is_some(), Some(peer));
        ensure!(available == Some(true), why);
        // Lease and snapshot work already hold the box's physical claim.
        // Keep the live peer checks used by runner commands when opening its client.
        device.connection(state, target, Some(peer)).await.map(Some)
    }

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

    /// Reuse an approved connection on an older registration of this guest.
    pub(crate) async fn pool_connection(
        &self,
        db: &sqlx::PgPool,
        state: &Path,
    ) -> sqlx::Result<Option<Self>> {
        if self.connected(state) {
            return Ok(Some(self.clone()));
        }
        let aliases = sqlx::query_as::<_, Self>(
            "SELECT d.* FROM dev_machines d JOIN box_aliases a ON a.machine_id=d.id
             WHERE a.box_id=$1 AND d.id<>$1 AND d.platform=$2 ORDER BY d.id",
        )
        .bind(self.id)
        .bind(&self.platform)
        .fetch_all(db)
        .await?;
        Ok(aliases.into_iter().find(|alias| alias.connected(state)))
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
