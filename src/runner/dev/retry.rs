//! Only a saved verification can be repeated. The original invocation
//! stays on this stack, never in a restartable command queue.
use super::{Checkout, Remote, Verification};
use crate::{environments::boxes::repair, runner::git};
use anyhow::{Result, ensure};
use serde_json::Value;

#[derive(PartialEq)]
pub(super) enum Guard {
    // These have their own grant, settings and HEAD locks in authorized().
    Pinned,
    Current { settings: Value, head: String },
}

impl Guard {
    pub(super) async fn capture(
        remote: &Remote,
        checkout: &Checkout,
        mode: Verification<'_>,
    ) -> Option<Self> {
        if remote.acceptance || matches!(mode, Verification::Baseline(_)) {
            return Some(Self::Pinned);
        }
        let settings = sqlx::query_scalar(
            "SELECT jsonb_build_array(m.grant_id,p.environment_revision,p.verify,r.verify,r.named_checks,
                   r.packs,r.worktree,d.revision,d.address,d.runner,d.platform,e.revision,e.assignment_id)
             FROM runs r JOIN conversations c ON r.conversation_id=c.id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             JOIN projects p ON p.id=c.project_id JOIN dev_machines d ON d.id=p.machine_id
             JOIN project_environments e ON e.machine_id=d.id AND e.project_id=p.id
             WHERE r.id=$1 AND p.id=$2 AND p.machine_id=$3 AND p.environment_revision=r.environment_revision
                AND d.revision=$4 AND NOT r.cancel_requested AND r.status='running'",
        ).bind(remote.run).bind(remote.project).bind(remote.machine.id).bind(remote.machine.revision)
            .fetch_optional(&remote.app.db).await.ok()??;
        let head = git::query(&checkout.path, &["rev-parse", "--verify", "HEAD"])
            .await
            .ok()?;
        Some(Self::Current { settings, head })
    }

    pub(super) async fn check(
        &self,
        remote: &Remote,
        checkout: &Checkout,
        tree: &str,
        mode: Verification<'_>,
    ) -> Result<()> {
        remote.authorized(mode).await?;
        ensure!(
            Self::capture(remote, checkout, mode).await.as_ref() == Some(self)
                && (matches!(self, Self::Pinned) || checkout.snapshot().await? == tree),
            "The candidate, settings or access changed. The host did not retry the check."
        );
        Ok(())
    }
}

/// A verified exit and a shell diagnostic must agree. Independent probing
/// of the named executable on the actual guest is still required.
pub(super) fn missing<'a>(receipt: &'a Value, platform: &str) -> Option<&'a str> {
    if receipt["passed"] != false || receipt["unchanged"] != true || receipt["code"] != 127 {
        return None;
    }
    let tool = receipt["log"].as_str()?.lines().rev().find_map(|line| {
        let prefix = line
            .trim_end()
            .strip_suffix(": command not found")
            .or_else(|| line.trim_end().strip_suffix(": not found"))?;
        let (shell, tool) = prefix.rsplit_once(": ")?;
        (!shell.is_empty() && repair::supported(tool)).then_some(tool)
    })?;
    repair::installable(platform, tool).then_some(tool)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    #[test]
    fn a_saved_check_needs_an_installer_on_the_selected_platform() {
        for tool in ["bwrap", "Xvfb", "chromium"] {
            let receipt = json!({"code":127,"unchanged":true,"passed":false,
                                 "log":format!("sh: jq: not found\nsh: {tool}: not found")});
            assert_eq!(super::missing(&receipt, "macos"), None);
            assert_eq!(super::missing(&receipt, "linux"), Some(tool));
        }
    }

    #[test]
    fn only_a_confirmed_missing_program_can_repeat() {
        let mut receipt = json!({"code":127,"unchanged":true,"passed":false,
                                 "log":"sh: 1: jq: not found\n"});
        assert_eq!(super::missing(&receipt, "linux"), Some("jq"));
        for (field, value) in [
            ("code", json!(1)),
            ("code", json!(null)),
            ("passed", json!(true)),
            ("unchanged", json!(false)),
            ("log", json!("application assertion")),
            ("log", json!("sh: 1: project-script: not found")),
            ("log", json!("sh: 1: jq; reboot: not found")),
        ] {
            let previous = receipt[field].take();
            receipt[field] = value;
            assert_eq!(super::missing(&receipt, "linux"), None);
            receipt[field] = previous;
        }
    }
}
