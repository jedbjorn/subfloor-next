//! A sprint on one branch. Each unit is built, checked and reviewed in a run
//! of its own (`parallel`); once approved it lands on the sprint's local
//! branch (`crate::conductor::landing`), and what needs it starts from there.
//! With every unit on it the sprint's own run takes the joined work as its
//! candidate: one check, one review of how the units fit, one pull request.
//!
//! A unit lands without another look only where it shares no changed file
//! with what landed since it started. Otherwise REV judges the two together
//! first, and DEV resolves what does not merge.
use super::*;
use crate::changes::{About, What};
use sync::{Moved, Synced};

/// Work that ends the way this version does. See `Plan::flow`.
pub(super) const FLOW: u8 = 2;

/// Told to REV on the joined work.
pub(super) const JOINED: &str = "REV approved every unit on its own already. Judge how they fit together and whether the whole meets the assignment; do not repeat the unit reviews or their tests. A unit marked left_out was dropped on the person's word: its absence is no finding. An investigation report is a private observation: verify it in the checkout and never copy it into shared project material.\n";

impl Plan {
    /// Work of this version: one branch and one pull request, checked and
    /// merged before it ends.
    pub(crate) fn one_branch(&self) -> bool {
        self.flow == FLOW && self.part.is_none()
    }

    /// This record holds the joined work of units with runs of their own.
    pub(crate) fn joined(&self) -> bool {
        self.branch.is_some() && !self.parallel
    }

    /// Every unit is on the branch at `tip`: take the whole as this work's
    /// own candidate, on the base PLN planned from.
    pub(crate) fn join(&mut self, base: &str, tip: &str, tree: String) {
        self.parallel = false;
        self.branch = Some(tip.to_owned());
        self.sync = Some(Moved::new(base, tree, Synced::default()));
    }

    /// The checkout PLN planned on.
    pub(crate) fn planned_tree(&self) -> Option<&str> {
        self.plan.as_ref().map(|spec| spec.tree())
    }

    /// The base and tree REV approved, of a unit that ended with that.
    pub(crate) fn approved_tree(&self) -> Option<(&str, &str)> {
        let round = self.rounds.last()?;
        (round.sound()
            && round
                .assessment
                .as_ref()
                .is_some_and(|a| a.verdict == Verdict::Approved))
        .then_some((round.base.as_str(), round.tree.as_str()))
    }
}

impl Sprint<'_> {
    /// The joined units as the first round of the sprint's own candidate. Run
    /// again after a restart, it ends in the same place.
    pub(super) async fn join_step(&mut self, job: &mut Job) -> Result<()> {
        let moved = self.plan.sync.take().context("Nothing to join.")?;
        let corrected = respec::sibling_changes(&self.app.db, self.id).await?;
        self.plan.take_corrections(&corrected);
        let tip = self.plan.branch.clone().context("Nothing to join.")?;
        runner::branch::show(&job.worktree, moved.base(), &tip).await?;
        let mut candidate = runner::sync(job, None, moved.base(), moved.tree()).await?;
        candidate.answer = self.plan.result_text();
        candidate.readings_saved = true;
        if let Some(lead) = self.plan.last_builder() {
            job.provider = lead.provider;
            job.model = lead.model;
            job.effort = lead.effort;
        }
        self.candidate_ready(job, candidate, None, 0).await
    }
}

/// An approved unit that shares files with what landed since it started, or
/// does not merge with it: queue the same work again on the branch at `tip`.
/// REV looks at the result, after DEV where there are conflicts. False when
/// the unit moved on meanwhile.
pub(crate) async fn rejoin(
    app: &App,
    id: Uuid,
    tip: &str,
    before: &str,
    merge: runner::Merged,
) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_scalar::<_, Json<Plan>>(
        "SELECT r.delivery FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND r.status='verified' AND NOT r.cancel_requested
           AND r.delivery#>>'{rounds,-1,tree}'=$2 FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(before)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(Json(mut plan)) = row else {
        return Ok(false);
    };
    plan.follow_on(Moved::new(
        tip,
        merge.tree,
        Synced::on_branch(merge.conflicts, merge.both),
    ));
    sync::requeue(
        &mut tx,
        id,
        &plan,
        "Other units landed first. Queued to join them.",
    )
    .await?;
    tx.commit().await?;
    app.changed_in(What::of(id).on(About::Queue));
    crate::scheduler::wake();
    Ok(true)
}
