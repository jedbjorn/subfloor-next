//! Live guest identity, account and check reservation authorize the packaged
//! runner. Explicitly bound private SSH connections keep their own checks.
use super::{Machine, enroll};
use crate::{
    App,
    environments::boxes::{exclusion, lease, power, repair},
    runner::boxes::{self as transport, Outcome, Target},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

impl Machine {
    // A configured SSH target or alias stays pinned to its saved address.
    // Only the shared Tailscale route can follow a renamed node.
    fn shared_route(&self, state: &Path) -> bool {
        self.kind == "tailscale"
            && matches!(self.platform.as_str(), "linux" | "macos")
            && (self.runner.is_empty() || !state.join("dev_ssh_config").exists())
            && matches!(self.target(state), Ok(None))
    }

    pub(crate) fn matches_peer(&self, state: &Path, status: &Value, peer: &str) -> bool {
        if self.shared_route(state) {
            transport::binding(status, &self.address, Some(peer)).is_ok()
        } else {
            transport::identity(status, &self.address) == Ok(peer)
        }
    }

    /// An eligibility observation. Dispatch checks live identity again.
    pub(crate) async fn tagged<'a>(
        &self,
        db: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
        state: &Path,
    ) -> bool {
        if self.kind != "tailscale" || !matches!(self.platform.as_str(), "linux" | "macos") {
            return false;
        }
        let Ok(Some(peer)) = sqlx::query_scalar::<_, String>(
            "SELECT b.peer_id FROM box_aliases a JOIN test_boxes b ON b.machine_id=a.box_id
             WHERE a.machine_id=$1 AND b.live AND b.platform=$2 AND b.peer_id IS NOT NULL",
        )
        .bind(self.id)
        .bind(&self.platform)
        .fetch_optional(db)
        .await
        else {
            return false;
        };
        transport::status()
            .await
            .is_ok_and(|status| self.matches_peer(state, &status, &peer))
    }

    pub(crate) fn reserved_tagged(&self) -> bool {
        self.kind == "tailscale"
            && matches!(self.platform.as_str(), "linux" | "macos")
            && exclusion::peer(self.id).is_some()
    }

    pub(super) fn tagged_route(&self, state: &Path) -> Option<Target> {
        if !self.shared_route(state) {
            return None;
        }
        exclusion::reserved(self.id).map(|(_, target)| target)
    }

    /// A saved job waits on host events without holding a check slot. Each
    /// wake confirms the original job still owns its settings and access.
    /// Interactive read-only probes keep the immediate checking() result.
    pub(crate) async fn wait_for_check<F: Future<Output = Result<()>> + Send>(
        &self,
        app: &App,
        run: Option<uuid::Uuid>,
        current: impl Fn() -> F + Send,
    ) -> Result<Option<exclusion::Check>> {
        let mut events = app.events.subscribe();
        loop {
            current().await?;
            if self.kind == "local" {
                return Ok(None);
            }
            match exclusion::reserve(&app.db, self.id, run).await {
                Ok(check) => return Ok(Some(check)),
                Err(message) if !exclusion::waiting(&app.db, self.id, run).await? => {
                    anyhow::bail!(message);
                }
                Err(_) => {
                    // A short fallback also sees a local guard dropped
                    // without an associated database event.
                    let _ = tokio::time::timeout(Duration::from_secs(2), events.recv()).await;
                }
            }
        }
    }

    /// The caller holds its check until inspection finishes. A managed VM
    /// must first boot from Fresh. The claim keeps it up during inspection
    /// and hands it to the release driver even if the caller disappears.
    pub(crate) async fn prepare_tagged_probe(
        &self,
        app: &App,
        check: Option<&exclusion::Check>,
        project: Option<uuid::Uuid>,
    ) -> Result<Option<lease::Claim>> {
        let Some(check) = check else { return Ok(None) };
        if self.platform == "windows" && check.shared() {
            self.windows_runner(app, check).await?;
            return Ok(None);
        }
        let managed = check.managed(app).await?;
        let mut loan = if managed {
            check.paired(app, project).await?
        } else {
            if let Some((machine, target)) = check.guest() {
                power::ready(app, machine, &target).await?;
            }
            None
        };
        let state = &app.cfg.state;
        if self.target(state)?.is_some() {
            return Ok(loan);
        }
        let Some(target) = self.tagged_route(state) else {
            return Ok(loan);
        };
        let (machine, _) =
            exclusion::reserved(self.id).ok_or_else(|| anyhow::anyhow!(exclusion::IN_USE))?;
        let claim = match loan.take() {
            Some(claim) => claim,
            None => {
                lease::Claim::take(machine).ok_or_else(|| anyhow::anyhow!(exclusion::IN_USE))?
            }
        };
        ensure!(
            self.tagged(&app.db, state).await,
            "The tagged dev target changed."
        );
        let probe = self.inspect(state).await;
        ensure!(probe["busy"] != true, "The paired runner is busy.");
        if probe["runner"] == true && (self.platform != "linux" || probe["setup_test"] == true) {
            return Ok(managed.then_some(claim));
        }

        let tools: &[&str] = if self.platform == "linux" {
            &["git", "python3", "bwrap"]
        } else {
            &["git", "python3"]
        };
        let mut missing = vec![];
        for tool in tools {
            if repair::missing(&target, tool)
                .await
                .map_err(anyhow::Error::msg)?
            {
                missing.push((*tool).to_owned());
            }
        }
        if !missing.is_empty() {
            // Complete the failed handoff first. Repair uses a clean image,
            // then the same check boots the independently verified result.
            if managed {
                ensure!(
                    matches!(
                        lease::release(app, &claim, false).await?,
                        lease::Released::Reset
                    ),
                    "The managed dev target could not reset before setup."
                );
            }
            ensure!(
                repair::prerequisites(app, &claim, &missing).await?,
                "The tagged guest still lacks the tools required by the dev runner."
            );
            if managed {
                drop(claim);
                loan = check.paired(app, project).await?;
            } else {
                loan = Some(claim);
            }
        } else {
            loan = Some(claim);
        }
        let probe = self.inspect(state).await;
        ensure!(probe["busy"] != true, "The paired runner is busy.");
        if probe["runner"] != true {
            self.install_runner(app, machine, &target).await?;
        }
        Ok(if managed { loan } else { None })
    }

    async fn install_runner(&self, app: &App, machine: uuid::Uuid, target: &Target) -> Result<()> {
        let state = &app.cfg.state;
        let latest = sqlx::query_scalar::<_, String>(
            "SELECT detail->>'state' FROM box_events WHERE machine_id=$1 AND kind='runner_setup'
             AND detail->>'machine'=$2 ORDER BY id DESC LIMIT 1",
        )
        .bind(machine)
        .bind(self.id.to_string())
        .fetch_optional(&app.db)
        .await?;
        ensure!(
            !matches!(
                latest.as_deref(),
                Some("started" | "uncertain" | "timed_out")
            ),
            "The previous runner installation did not report back. Check its result on the tagged guest."
        );
        // Prerequisite repair can outlive a reservation or a device grant.
        // The transport also checks the live peer and tag at dispatch.
        ensure!(
            self.tagged_route(state).is_some() && self.tagged(&app.db, state).await,
            "The tagged dev target changed."
        );
        let record = sqlx::query_scalar::<_, i64>(
            "INSERT INTO box_events(machine_id,kind,detail)
             VALUES($1,'runner_setup',$2) RETURNING id",
        )
        .bind(machine)
        .bind(json!({"actor":"server-devops","machine":self.id,"state":"started"}))
        .fetch_one(&app.db)
        .await?;
        let mut input =
            serde_json::to_vec(&json!({"protocol":1,"operation":"install","machine":self.id}))?;
        input.push(b'\n');
        input.extend_from_slice(enroll::RUNNER);
        let ran = transport::exec(
            target,
            &enroll::tagged_install(state, self.id),
            input,
            4096,
            Duration::from_secs(30),
        )
        .await;
        let (outcome, code) = match ran.as_ref().map(|r| &r.outcome) {
            Ok(Outcome::Exited(code)) => ("exited", Some(*code)),
            Ok(Outcome::NotStarted(_)) => ("refused", None),
            Ok(Outcome::TimedOut) => ("timed_out", None),
            Ok(Outcome::Uncertain) | Err(_) => ("uncertain", None),
        };
        let receipt = ran
            .ok()
            .filter(|r| code.is_some() && !r.truncated)
            .and_then(|r| serde_json::from_str::<Value>(&r.stdout).ok())
            .unwrap_or_default();
        let paired = code == Some(0)
            && receipt["protocol"] == 1
            && receipt["machine"] == self.id.to_string()
            && receipt["paired"] == true;
        let replaced = paired && receipt["replaced"] == true;
        let verified =
            if paired && self.tagged_route(state).is_some() && self.tagged(&app.db, state).await {
                let probe = self.inspect(state).await;
                probe["runner"] == true && probe["runner_version"] == enroll::bundled_version()
            } else {
                false
            };
        sqlx::query("UPDATE box_events SET detail=detail||$2 WHERE id=$1")
            .bind(record)
            .bind(json!({"state":outcome,"code":code,"verified":verified,"replaced":replaced}))
            .execute(&app.db)
            .await?;
        if code == Some(1) {
            match receipt["blocked"].as_str() {
                Some("busy") => anyhow::bail!("The paired runner is busy."),
                Some("binary") => anyhow::bail!(super::STALE_INSTALL),
                _ => {}
            }
        }
        ensure!(
            verified,
            "The guest answered, but the paired runner did not pass its status check. Check the dedicated account's runner files and pairing."
        );
        enroll::write_pin(state, self.id)
    }
}
