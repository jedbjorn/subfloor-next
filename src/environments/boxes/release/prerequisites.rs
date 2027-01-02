//! A release may declare its guest requirements in the reviewed plan. Only
//! executable names cross this boundary. The readiness check belongs to the host.
use super::super::{inventory, queue::tool};
use crate::runner::boxes::{self as transport, Outcome, Target};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Requirements {
    pub platform: String,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub user_namespaces: bool,
}

pub(in crate::environments::boxes) enum Readiness {
    Ready,
    Architecture(String),
    Platform,
    Missing(String),
}

impl Requirements {
    /// Freeze "build" when reading the plan, before saving it for recovery.
    pub(crate) fn resolve(&mut self) -> Result<(), &'static str> {
        if !matches!(self.platform.as_str(), "linux" | "macos") {
            return Err("Use linux or macos for test_box.platform.");
        }
        if self.user_namespaces && self.platform != "linux" {
            return Err("test_box.user_namespaces needs Linux.");
        }
        if self.arch.as_deref() == Some("build") {
            self.arch = Some(std::env::consts::ARCH.into());
        }
        if self.arch.as_ref().is_some_and(|arch| !tool(arch)) {
            return Err("Give test_box.arch as a machine architecture or build.");
        }
        if self.tools.len() > 32 || !self.tools.iter().all(|name| tool(name)) {
            return Err("Give up to 32 executable names in test_box.tools.");
        }
        Ok(())
    }

    pub(in crate::environments::boxes) fn matches_platform(
        &self,
        status: &serde_json::Value,
        target: &Target,
    ) -> bool {
        transport::binding(status, &target.address, target.peer_id.as_deref())
            .is_ok_and(|peer| inventory::platform(peer) == self.platform)
    }

    /// A single bounded round trip under reservation, before any file transfer.
    /// Treat a failed connection or incomplete response as an unavailable guest.
    pub(in crate::environments::boxes) async fn probe(
        &self,
        target: &Target,
    ) -> Result<Readiness, String> {
        let mut command = format!(
            "sh -s -- {} {} {}",
            transport::quote(&self.platform),
            transport::quote(self.arch.as_deref().unwrap_or_default()),
            self.user_namespaces,
        );
        for name in &self.tools {
            command.push(' ');
            command.push_str(&transport::quote(name));
        }
        let ran = transport::exec(
            target,
            &command,
            include_bytes!("prerequisites.sh").to_vec(),
            4096,
            Duration::from_secs(30),
        )
        .await
        .map_err(|error| format!("The server could not read release prerequisites: {error}"))?;
        if ran.outcome != Outcome::Exited(0) || ran.truncated {
            return Err(ran.problem(target, "release prerequisite probe"));
        }
        let line = ran.stdout.trim();
        match line.split_once('=') {
            None if line == "ready" => Ok(Readiness::Ready),
            None if line == "platform" => Ok(Readiness::Platform),
            Some(("arch", arch)) if tool(arch) => Ok(Readiness::Architecture(arch.into())),
            Some(("missing", name))
                if self.tools.iter().any(|t| t == name)
                    || self.user_namespaces && matches!(name, "bwrap" | "user_namespaces") =>
            {
                Ok(Readiness::Missing(name.into()))
            }
            _ => Err(ran.problem(target, "release prerequisite probe")),
        }
    }
}
