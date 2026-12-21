//! One owner-authorized device can serve many projects. A selection made
//! from a snapshot must survive a fresh comparison at each SSH boundary.
mod config;
pub(crate) use config::trusted_targets;

use super::{Machine, process, program};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fmt, path::Path, time::Duration};
use tokio::{process::Command, time::timeout};
use uuid::Uuid;

const RUNNER: &[u8] = include_bytes!("../../../scripts/subfloor-dev-runner");
const LINUX: &str = include_str!("enroll/linux.py");
const CHANGED: &str = "The trusted dev connection changed. Refresh the device selection.";
const MISMATCH: &str = "Check that the dev machine matches its owner-approved connection.";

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
        ensure!(
            self.matches(machine) && (!install || self.install),
            MISMATCH
        );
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
            "-oStrictHostKeyChecking=yes",
            "-oUpdateHostKeys=no",
            "-oIdentitiesOnly=yes",
            "-oPreferredAuthentications=publickey",
        ])
        .arg(format!("-oHostName={}", self.hostname))
        .arg(format!("-oUser={}", self.user))
        .arg(format!("-oPort={}", self.port))
        .arg(format!("-oIdentityFile={}", self.identity))
        .args(["--", &self.runner]);
        if self.install {
            let action = if install { "install" } else { "run" };
            cmd.arg(format!(
                "/usr/bin/python3 -IS -c '{LINUX}' {action} {:x}",
                Sha256::digest(RUNNER)
            ));
        } else {
            cmd.arg("subfloor-dev-runner");
        }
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
        let (status, out, _) = timeout(
            Duration::from_secs(15),
            process::execute(&mut cmd, &data, |p| process::capture(p, 1024)),
        )
        .await
        .context("Dev runner installation timed out. Check the SSH connection and retry.")?
        .context("Check SSH access to the dedicated dev account and retry.")?;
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
                    "Check that the dedicated Linux account is unprivileged and its runner files are private and link-free.",
                _ =>
                    "Check the verified SSH host key, dedicated dev account and /usr/bin/python3, then retry.",
            });
        }
        ensure!(
            receipt == json!({"protocol":1,"machine":machine.id,"paired":true}),
            "Check the installed dev runner and pairing before retrying."
        );
        self.current(state)
    }

    pub fn instructions(&self, id: Uuid) -> String {
        let step = if self.install {
            "Check SSH, /usr/bin/python3 and Git, then retry. To use a manual runner on PATH, remove install from the dev marker."
        } else if self.platform == "windows" {
            "Put scripts/subfloor-dev-runner and subfloor-dev-runner.cmd on the dev account’s PATH with Python, Git and PowerShell."
        } else {
            "Put the executable scripts/subfloor-dev-runner on the dev account’s SSH PATH with Python 3 and Git."
        };
        format!(
            "{step} For manual pairing, run subfloor-dev-runner --pair {id} once on the isolated dev account and retry."
        )
    }
}

impl Machine {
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

    pub(super) async fn preflight(&self, state: &Path) -> Result<Option<Target>> {
        let target = self.target(state)?;
        if target.is_some() {
            let (available, why) = self.availability(true).await;
            ensure!(available == Some(true), why);
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests;
