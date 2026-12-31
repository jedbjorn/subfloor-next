//! The merge comes before the ending. Approved work with a planner waits in
//! the stage `merging`, its run open and holding no seat, while its pull
//! request is merged by the host on the person's word (`crate::github::merge`).
//! Then PLN concludes exactly that candidate. Without GitHub there is nothing
//! to wait for. DEV's own mini-sprint has no conclusion: it ends approved, and
//! its pull request merges after that as before.
//!
//! While it waits it can still turn back: a check that fails is repaired
//! (`ci::reopen`), and a default branch that moved in the same files is
//! brought in and judged again (`sync::follow`).
use super::*;

/// Approved work waiting for its merge.
const MERGING: &str = "merging";

impl Plan {
    pub(crate) fn merging(&self) -> bool {
        self.stage == MERGING
    }

    /// The step after an approval nothing is left to check on, for work that
    /// merges before it concludes.
    pub(super) fn approved_next(&self) -> Option<Next> {
        match self.stage.as_str() {
            MERGING => None,
            "concluding" => Some(Next::Conclude),
            // Decides between the two, and records it.
            _ => Some(Next::Settle),
        }
    }

    /// GitHub has the work at this commit of the default branch.
    pub(crate) fn merged_as(&mut self, commit: &str) {
        self.merged = Some(commit.to_owned());
        self.stage = "concluding".into();
    }

    /// Nothing goes to GitHub any more: it concludes as it is.
    pub(crate) fn nowhere_to_merge(&mut self) {
        self.stage = "concluding".into();
    }

    /// Its pull request was closed instead: the person decides what now.
    pub(crate) fn not_merged(&mut self) {
        self.stage = "blocked".into();
    }
}

impl Sprint<'_> {
    /// REV approved and nothing else is due: wait for the merge, or let PLN
    /// conclude where nothing goes to GitHub.
    pub(super) async fn after_approval(&mut self, job: &Job, candidate: &Outcome) -> Result<()> {
        let github = !candidate.diff.is_empty()
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
                     JOIN github_projects g ON g.project_id=c.project_id AND g.repository<>'' WHERE r.id=$1)",
            )
            .bind(self.id)
            .fetch_one(&self.app.db)
            .await?;
        if !github {
            return self
                .save(
                    "concluding",
                    &format!("{}. Preparing PLN closeout.", self.plan.approval()),
                    None,
                )
                .await;
        }
        runner::confirm_delivery(job, candidate).await?;
        self.plan.stage = MERGING.into();
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        runner::drive::confirm_proofs(&mut tx, self.id).await?;
        let line = format!("{}. Opening the pull request.", self.plan.approval());
        self.checkpoint(&mut *tx, &line, None).await?;
        self.sync_units(&mut tx).await?;
        sqlx::query("UPDATE runs r SET review_fingerprint=reviewed_version(r) WHERE r.id=$1")
            .bind(self.id)
            .execute(&mut *tx)
            .await?;
        crate::github::draft::again(&mut *tx, self.id).await?;
        // Approved again as it was (`sync::answered`), nothing is pushed that
        // would bring its merge up.
        sqlx::query(
            "UPDATE pull_requests SET merge_next_at=now() WHERE run_id=$1 AND state='open'",
        )
        .bind(self.id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.app.private_changed(self.login);
        crate::github::draft::wake();
        crate::github::merge::wake();
        crate::conductor::parallel::wake();
        Ok(())
    }

    /// The pull request PLN's conclusion can name.
    pub(super) async fn merged_note(&self) -> Result<String> {
        if self.plan.merged.is_none() {
            return Ok(String::new());
        }
        let number =
            sqlx::query_scalar::<_, i32>("SELECT number FROM pull_requests WHERE run_id=$1")
                .bind(self.id)
                .fetch_optional(&self.app.db)
                .await?;
        Ok(number.map_or_else(String::new, |n| {
            format!(" It is on the default branch, merged as pull request #{n}.")
        }))
    }
}
