//! The host supplies the exact patch for the initial round. DEV assesses it
//! in a fresh read-only role. Only a REV request can authorize local edits.
use super::*;
use crate::github::{Boundary, observe};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    tree: String,
    summary: String,
}

impl Sprint<'_> {
    pub(super) async fn confirm_source(&self) -> Result<()> {
        if let Some(source) = &self.plan.bot_pr {
            current(self.app, self.id).await?;
            observe(self.app, self.id, source, Boundary::Dispatch).await?;
        }
        Ok(())
    }

    pub(super) async fn assess_pr(
        &mut self,
        job: &mut Job,
        mut candidate: Outcome,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Outcome> {
        let source = self.plan.bot_pr.as_ref().context("Missing PR source.")?;
        ensure!(
            candidate.tree == source.tree
                && candidate.base == source.base
                && !candidate.diff.is_empty()
                && job.bot_pr
                && job.mixed.is_none(),
            "The prepared candidate differs from the original PR."
        );
        let named = Lead {
            provider: job.provider.clone(),
            model: job.model.clone(),
            effort: job.effort.clone(),
        };
        let (lead, reason) = self
            .route(job, "DEV", None, &named, self.dev_policy.clone())
            .await?;
        select(self, job, "review", lead).await?;
        let inline = review::inline_changes(&candidate.diff, None);
        let changes = inline.as_deref().unwrap_or(
            "Read the complete changes.patch on disk in ranges before assessing the candidate.",
        );
        job.prompt = format!(
            r#"Subfloor. Role DEV. Read-only Dependabot assessment.
{bounds}
{communication}
Inspect candidate/ and changes.patch for the proposed change from base {base}. Give a short factual assessment of the change, outstanding risks and limitations. The host will run the saved checks and REV will give an independent judgment. Do not claim that a lockfile establishes package safety.
Agreed requirements: {scope}
Candidate patches: {changes}
Return one JSON object within 16 KiB for the supplied tree.
{{"tree":"{tree}","summary":"…"}}"#,
            bounds = bounds(job),
            communication = self.communication(&job.provider),
            base = source.base,
            tree = source.tree,
            scope = self.scope().await?
        );
        self.check_lead(job).await?;
        let observed = observe(self.app, self.id, source, Boundary::Assessment).await?;
        self.plan.bot_receipt = Some(observed.historical());
        self.save(
            "development",
            "DEV is assessing the exact PR read-only",
            None,
        )
        .await?;
        let phase = Phase::Review {
            candidate: &candidate,
            repair: None,
            proofs: None,
        };
        let role = jobs::dispatch(self.app, self.id, self.login, job, phase, stop).await?;
        self.record(job, "lead", &role, reason.as_deref()).await?;
        runner::confirm_delivery(job, &candidate).await?;
        ensure!(
            inline.is_some() || role.review_read,
            "The patch exceeds 64 KiB and DEV did not confirm a patch read."
        );
        let assessment = decode::<Reading>(&role.answer, 16384)
            .filter(|reply| reply.tree == candidate.tree && valid(&reply.summary))
            .context("DEV did not return an assessment for the exact PR tree.")?;
        candidate.answer = assessment.summary;
        // Never resume the isolated assessment as an editing session.
        Ok(candidate)
    }
}
