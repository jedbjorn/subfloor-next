//! Reviewed work as steps. What comes next is read from the recorded state
//! alone (`Plan::next`), so a step that ended, or was cut off by a restart,
//! is followed by the right one. Each step writes its results with the
//! record in one transaction; a step whose results are recorded is never
//! run twice. The conductor (`crate::conductor`) queues the steps.
use super::*;
use units::State;

/// The step that comes next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// PLN checks the scope and writes the spec.
    Plan,
    /// DEV assesses a dependency PR read-only (maintenance).
    Assess,
    /// DEV builds a single-unit delivery.
    Develop,
    /// DEV builds (or reports on) one planned unit, by its id.
    Unit(usize),
    /// The host checks round n's candidate (and runs Live drive).
    Check(usize),
    /// REV reviews round n.
    Review(usize),
    /// DEV repairs round n's findings, making round n + 1.
    Repair(usize),
    /// PLN corrects the spec after round n (YOLO, `respec`).
    Respec(usize),
    /// The host brings approved work to a default branch that moved.
    Sync,
    /// PLN concludes the approved work.
    Conclude,
    /// The host records an ending the last step decided.
    Settle,
}

impl Next {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Assess => "assess",
            Self::Develop => "develop",
            Self::Unit(_) => "unit",
            Self::Check(_) => "check",
            Self::Review(_) => "review",
            Self::Repair(_) => "repair",
            Self::Respec(_) => "respec",
            Self::Sync => "sync",
            Self::Conclude => "conclude",
            Self::Settle => "settle",
        }
    }

    pub(crate) fn round(&self) -> Option<usize> {
        match self {
            Self::Check(n) | Self::Review(n) | Self::Repair(n) | Self::Respec(n) => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn unit(&self) -> Option<usize> {
        match self {
            Self::Unit(id) => Some(*id),
            _ => None,
        }
    }

    /// The seat the step takes. No model runs in a check or while settling:
    /// they take none.
    pub(crate) fn seat(&self) -> Option<&'static str> {
        match self {
            Self::Plan | Self::Respec(_) | Self::Conclude => Some("PLN"),
            Self::Review(_) => Some("REV"),
            Self::Check(_) | Self::Settle => None,
            _ => Some("DEV"),
        }
    }

    /// A short label for the step's row.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Plan => "PLN planning".into(),
            Self::Assess => "DEV assessment".into(),
            Self::Develop => "DEV development".into(),
            Self::Unit(id) => format!("DEV unit {id}"),
            Self::Check(n) => format!("Round {} check", n + 1),
            Self::Review(n) => format!("Round {} review", n + 1),
            Self::Repair(n) => format!("Round {} repair", n + 1),
            Self::Respec(_) => "PLN spec correction".into(),
            Self::Sync => "Sync with the default branch".into(),
            Self::Conclude => "PLN conclusion".into(),
            Self::Settle => "Recording the outcome".into(),
        }
    }

    pub(crate) fn from_row(step: &str, round: Option<i32>, unit: Option<i32>) -> Option<Self> {
        let round = || round.and_then(|r| usize::try_from(r).ok());
        Some(match step {
            "plan" => Self::Plan,
            "assess" => Self::Assess,
            "develop" => Self::Develop,
            "unit" => Self::Unit(usize::try_from(unit?).ok()?),
            "check" => Self::Check(round()?),
            // Before 0192 REV had a step of its own to try approved work live.
            "review" | "verify" => Self::Review(round()?),
            "repair" => Self::Repair(round()?),
            "respec" => Self::Respec(round()?),
            "sync" => Self::Sync,
            "conclude" => Self::Conclude,
            // And one for the liberties: what comes next is in the record.
            "settle" | "liberties" => Self::Settle,
            _ => return None,
        })
    }
}

/// An ending a step decided, recorded before it is written so a restart in
/// between still writes it.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Ending {
    stage: String,
    status: String,
    message: String,
}

/// What a REV verdict leads to.
enum After {
    Conclude,
    Repair,
    Escalate,
    End(&'static str, &'static str, &'static str),
}

impl Plan {
    /// The step that comes next, from the recorded state alone. None once
    /// nothing more can run without the operator.
    pub(crate) fn next(&self) -> Option<Next> {
        // A step stopped by a limit or a switch resumes where it stopped.
        if let Some(pause) = self.continuing() {
            return match pause.at.step.as_str() {
                "plan" => Some(Next::Plan),
                "unit" => pause.at.unit.map(Next::Unit),
                "develop" => Some(Next::Develop),
                "repair" => Some(Next::Repair(pause.at.round)),
                "review" | "verify" => Some(Next::Review(pause.at.round)),
                "respec" => Some(Next::Respec(pause.at.round)),
                "conclude" => Some(Next::Conclude),
                _ => None,
            };
        }
        if self.sync.is_some() {
            return Some(Next::Sync);
        }
        // The operator said keep going after a review check-in.
        if let Some(round) = self.resume_after() {
            return Some(Next::Repair(round));
        }
        if self.stage == respec::STAGE {
            return self.rounds.len().checked_sub(1).map(Next::Respec);
        }
        if self.ending.is_some() {
            return Some(Next::Settle);
        }
        if self.planner.is_some() && !self.agreed && self.plan.is_none() {
            return Some(Next::Plan);
        }
        if self.plan.as_ref().is_some_and(|s| !s.feasible()) {
            return Some(Next::Settle);
        }
        if self.parallel {
            return self.sprint_step();
        }
        let Some((attempt, round)) = self.rounds.iter().enumerate().next_back() else {
            if self.bot_pr.is_some() {
                return Some(Next::Assess);
            }
            if self.multi() {
                return self.ready_unit().map(Next::Unit);
            }
            return Some(Next::Develop);
        };
        let driving = self.live_drive.is_some()
            && round.drive.is_none()
            && matches!(round.check.as_str(), "passed" | "failed");
        if round.check == "pending" || driving {
            return Some(Next::Check(attempt));
        }
        let Some(assessment) = &round.assessment else {
            return Some(Next::Review(attempt));
        };
        match self.after(assessment.verdict, attempt, &round.tree) {
            After::Conclude if self.conclusion.is_none() => self.approved_next(),
            After::Repair => Some(Next::Repair(attempt)),
            _ => Some(Next::Settle),
        }
    }

    /// The next unit to build where units share the sprint's checkout: one
    /// at a time, in their planned order. With a checkout each they run side by
    /// side instead (`sprint_step`).
    fn ready_unit(&self) -> Option<usize> {
        let mut units: Vec<_> = self.units.iter().collect();
        units.sort_by_key(|u| u.order);
        units
            .into_iter()
            .find(|u| u.state != State::Done)
            .map(|u| u.id)
    }

    // A check can prevent delivery without replacing REV's verdict or findings.
    pub(super) fn checks_allow_approval(&self, round: &Round) -> bool {
        let check = match round.check.as_str() {
            "unavailable" => self.maintenance_base.is_none(),
            _ => round.sound(),
        };
        check
            && match (&self.live_drive, &round.drive) {
                (None, None) => true,
                (Some(_), Some(d)) => d.passed,
                _ => false,
            }
    }

    fn after(&self, verdict: Verdict, attempt: usize, tree: &str) -> After {
        match verdict {
            Verdict::Approved if !self.checks_allow_approval(&self.rounds[attempt]) => After::End(
                "blocked",
                "blocked",
                "REV approved, but the required check or Live drive did not pass.",
            ),
            // Approved, but a check on GitHub failed that REV has not judged.
            Verdict::Approved if self.red(attempt) => {
                if self.escalation_due(attempt) {
                    After::Escalate
                } else {
                    After::Repair
                }
            }
            Verdict::Approved if self.fell_through(attempt) => {
                if self.repairs == 0 {
                    After::End(
                        "changes_requested",
                        "blocked",
                        "The verification failed. Automatic repair is off.",
                    )
                } else if self.escalation_due(attempt) {
                    After::Escalate
                } else {
                    After::Repair
                }
            }
            Verdict::Approved if self.planner.is_some() => After::Conclude,
            Verdict::Approved => After::End(
                "approved",
                "verified",
                if self.rounds[attempt].kept() {
                    sync::KEPT
                } else if self.rounds[attempt].unrelated().is_some() {
                    "REV approved this candidate. The failed check is not from this change."
                } else if self.rounds[attempt].check == "unavailable" {
                    "REV approved. The saved check could not run."
                } else if self.accepted() {
                    "Saved check passed and you accepted this candidate."
                } else {
                    "Saved check passed and REV approved this candidate."
                },
            ),
            Verdict::Stalled => After::End(
                "stalled",
                "blocked",
                "REV called a stall. Check the evidence and what would unblock progress.",
            ),
            Verdict::Failed => After::End(
                "failed",
                "failed",
                "REV rejected this delivery. Inspect the findings and saved candidate.",
            ),
            Verdict::Inconclusive => After::End(
                "blocked",
                "blocked",
                "Independent review needs more evidence.",
            ),
            Verdict::ChangesRequested if self.repairs == 0 => After::End(
                "changes_requested",
                "blocked",
                if self.bot_pr.is_some() && self.rounds[0].tree == tree {
                    "REV still requests changes. The PR tree is unchanged. Check the findings and the lead's editing support."
                } else {
                    "REV requests changes. Automatic repair is off."
                },
            ),
            Verdict::ChangesRequested if self.escalation_due(attempt) => After::Escalate,
            Verdict::ChangesRequested => After::Repair,
        }
    }

    /// An earlier round whose check already answered for exactly this tree.
    fn checked_before(&self, attempt: usize) -> Option<usize> {
        let (round, before) = self.rounds[..=attempt].split_last()?;
        before.iter().rposition(|r| {
            r.base == round.base
                && r.tree == round.tree
                && matches!(r.check.as_str(), "passed" | "failed")
                && !r.check_stands()
        })
    }

    /// The preset lead of a seat, for a step not yet started.
    pub(crate) fn seat_lead(&self, seat: Option<&str>) -> Option<Lead> {
        match seat? {
            "PLN" => self.planner.clone(),
            "REV" => Some(self.reviewer.clone()),
            _ => None,
        }
    }

    /// Units read back from their rows.
    pub(crate) fn set_units(&mut self, units: Vec<units::Unit>) {
        self.units = units;
    }
}

/// What a DEV step starts from: the chat's context, built for this turn.
pub(crate) struct Start {
    pub prompt: String,
    pub session: Option<Uuid>,
    pub handoff: Option<String>,
    /// The route reason of the run's first DEV choice.
    pub initial_reason: Option<String>,
    pub post_plan: Option<Value>,
}

impl Sprint<'_> {
    /// Read what earlier steps recorded: units from their rows, sessions
    /// earlier steps used, whether usage readings were all saved, and the
    /// step a limit or a switch stopped.
    pub(crate) async fn enter(&mut self, step: &crate::conductor::Step) -> Result<()> {
        if let Some(units) = crate::conductor::items::load(&self.app.db, self.id).await? {
            self.plan.units = units;
        }
        self.sessions = sqlx::query_scalar(
            "SELECT session_id FROM runs WHERE parent_run=$1 AND id<>$2 AND session_id IS NOT NULL",
        )
        .bind(self.id)
        .bind(step.id)
        .fetch_all(&self.app.db)
        .await?;
        self.readings_saved = !self.plan.readings_lost;
        self.step = Some(step.id);
        self.load_wait(step).await?;
        self.opening = step.opening;
        Ok(())
    }

    /// Whether this step's turn takes the run's own routing policy: the
    /// first DEV turn of work that has not started building.
    pub(crate) fn first_dev(&self, next: &Next) -> bool {
        if self.plan.continuing().is_some() || self.restarted {
            return false;
        }
        match next {
            Next::Develop => true,
            Next::Unit(id) => self
                .plan
                .units
                .iter()
                .filter(|u| u.started_ms.is_some())
                .all(|u| u.id == *id),
            _ => false,
        }
    }

    /// The dev target and source checks a turn of reviewed work made before
    /// it began, now made by the first step after the work starts or resumes.
    pub(crate) async fn opening(&mut self, job: &mut Job, next: &Next) -> Result<()> {
        ensure!(
            self.plan.decision_ids.is_some(),
            "This assignment has no saved decisions. Check the current plan and launch again."
        );
        current(self.app, self.id).await?;
        let checks = (self.plan.planner.is_some() && !self.plan.agreed)
            || self.plan.live_drive.is_some()
            || self.plan.maintenance_base.is_some();
        if checks && !self.plan.is_merged() && (self.opening || *next == Next::Plan) {
            self.probe = Some(match self.inspect(job).await {
                Ok(probe) => probe,
                Err(error) if error.is::<runner::dev::MachineBusy>() && self.plan.maintenance_base.is_none() =>
                    json!({"available": null, "detail": "Busy now. The saved check waits for it. This is no blocker."}),
                Err(error) if error.is::<runner::dev::MachineBusy>() => return Err(error),
                Err(error) if self.plan.maintenance_base.is_none() => {
                    current(self.app, self.id).await?;
                    json!({"available": false, "detail": crate::vault::scrub::scrub_owned(error.to_string())})
                }
                Err(error) => return Err(error),
            });
        }
        Ok(())
    }

    /// Run this step, then hand a limit or a switch to `settle`.
    pub(crate) async fn run_step(
        mut self,
        mut job: Job,
        next: Next,
        context: Start,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        let result = self.step(&mut job, &next, context, stop).await;
        self.settle(&job, result).await
    }

    async fn step(
        &mut self,
        job: &mut Job,
        next: &Next,
        context: Start,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        // A step stopped by a limit or a switch resumes where it stopped,
        // without a review round of its own.
        self.carry = self.plan.continuing().cloned();
        if self.carry.is_some() {
            self.plan.paused = None;
        }
        let kind = job.kind.clone();
        if !matches!(next, Next::Develop | Next::Unit(_) | Next::Repair(_)) {
            job.background = None;
        }
        // Every model of this step has all project rules, for its own seat.
        job.hold(
            next.seat()
                .map(|seat| crate::rules::Rules::new(self.app, self.project, seat)),
        );
        match next {
            Next::Plan => {
                job.session = None;
                self.plan_step(job, context.post_plan.as_ref(), stop).await
            }
            Next::Assess => {
                job.session = None;
                job.inbox = None;
                let initial = self.prepared_pr(job).await?;
                let reason = context.initial_reason;
                let candidate = self.assess_pr(job, initial, stop).await?;
                self.candidate_ready(job, candidate, reason, 0).await
            }
            Next::Develop => {
                self.base_unchanged(job).await?;
                let (candidate, reason) = self
                    .develop_initial(
                        job,
                        context.handoff.as_deref(),
                        context.initial_reason,
                        stop,
                    )
                    .await?;
                self.candidate_ready(job, candidate, reason, 0).await
            }
            Next::Unit(id) => {
                let Some(done) = self.develop_unit(job, *id, context, stop).await? else {
                    return Ok(());
                };
                let (candidate, reason) = done;
                self.candidate_ready(job, candidate, reason, 0).await
            }
            Next::Check(attempt) => {
                job.session = None;
                job.inbox = None;
                self.check_step(job, *attempt, stop).await
            }
            Next::Review(attempt) => {
                job.session = None;
                self.review_step(job, *attempt, stop).await
            }
            Next::Repair(attempt) => {
                job.session = None;
                let saved = self.saved_candidate(*attempt).await?;
                let repaired = self.repair(job, &kind, &saved, *attempt, stop).await?;
                let reason = self.plan.repair_route_reason.clone();
                self.candidate_ready(job, repaired, reason, attempt + 1)
                    .await
            }
            Next::Respec(attempt) => {
                job.session = None;
                self.respec_step(job, *attempt, stop).await
            }
            Next::Sync => {
                job.session = None;
                job.inbox = None;
                if self.plan.rounds.is_empty() {
                    return self.join_step(job).await;
                }
                self.sync_step(job).await
            }
            Next::Conclude => {
                job.session = None;
                let last = self.plan.rounds.len().saturating_sub(1);
                let saved = self.saved_candidate(last).await?;
                if !self.plan.is_merged() {
                    if self.plan.maintenance_base.is_some() {
                        runner::confirm_delivery(job, &saved).await?;
                    }
                    if self.checks_first().await? {
                        return Ok(());
                    }
                }
                self.conclude(job, &saved, stop).await
            }
            Next::Settle => {
                job.session = None;
                job.inbox = None;
                self.settle_step(job).await
            }
        }
    }

    /// The dev target, as a turn of reviewed work used to inspect it first.
    async fn inspect(&self, job: &Job) -> Result<Value> {
        use crate::environments::boxes::exclusion::Work;

        let machine = sqlx::query_as::<_, runner::dev::Machine>(
            "SELECT m.* FROM dev_machines m JOIN runs r ON r.machine_id=m.id WHERE r.id=$1",
        )
        .bind(self.id)
        .fetch_one(&self.app.db)
        .await?;
        let work = if self.plan.maintenance_base.is_some() {
            self.step.map_or(Work::Request, Work::Step)
        } else {
            Work::Request
        };
        let probe = machine.ready(self.app, work, Some(self.id), Some(self.project),
            true, false, || current(self.app, self.id)).await?.finish(self.app).await?;
        ensure!(
            probe["runner"] == true && probe["available"] == true,
            "Dev target unavailable. {}",
            probe["detail"]
        );
        ensure!(
            job.packs.iter().all(|p| probe["tools"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == p))),
            "Install the selected verification add-ons on the dev target."
        );
        ensure!(
            job.named_checks.is_none() || job.remote.is_none() || probe["named_checks"] == true,
            "Update the paired runner to enable named checks."
        );
        ensure!(
            self.plan.live_drive.is_none() || probe["live_drive"] == true,
            "This target cannot run Live drive. Update the paired runner or install Python 3 on Linux."
        );
        Ok(probe)
    }

    /// A maintenance change starts from its registered local base.
    async fn base_unchanged(&self, job: &Job) -> Result<()> {
        if self.carry.is_some() || self.restarted {
            return Ok(());
        }
        if let Some(base) = &self.plan.maintenance_base
            && self.plan.bot_pr.is_none()
            && self.opening
        {
            current(self.app, self.id).await?;
            let checkout = runner::planned_checkout(job).await?;
            ensure!(
                &checkout.base == base && checkout.diff.is_empty(),
                "The local base changed while queued. Review HEAD and prepare the fix again."
            );
            ensure!(
                crate::maintenance::recheck(self.app, self.id)
                    .await?
                    .is_none(),
                "The maintenance source changed."
            );
        }
        Ok(())
    }

    /// The exact PR tree a maintenance assessment starts from.
    async fn prepared_pr(&self, job: &mut Job) -> Result<Outcome> {
        let base = self
            .plan
            .maintenance_base
            .as_ref()
            .context("Missing the maintenance base.")?;
        let source = self.plan.bot_pr.as_ref().context("Missing PR source.")?;
        current(self.app, self.id).await?;
        let verified = crate::maintenance::recheck(self.app, self.id)
            .await?
            .context("The PR could not be confirmed.")?;
        ensure!(
            &verified.source == source && &source.base == base && job.remote.is_none(),
            "The PR or local base changed. Sync GitHub and review the current source."
        );
        current(self.app, self.id).await?;
        let initial = verified.prepare(job).await?;
        runner::confirm_delivery(job, &initial).await?;
        Ok(initial)
    }

    /// The candidate a DEV step made: record its round and save it for the
    /// check, or stop for the operator's question.
    pub(super) async fn candidate_ready(
        &mut self,
        job: &Job,
        candidate: Outcome,
        dev_route_reason: Option<String>,
        attempt: usize,
    ) -> Result<()> {
        self.plan.rounds.push(Round {
            developer: Lead {
                provider: job.provider.clone(),
                model: job.model.clone(),
                effort: job.effort.clone(),
            },
            dev_route_reason,
            drive: None,
            flags: Vec::new(),
            base: candidate.base.clone(),
            tree: candidate.tree.clone(),
            has_patch: !candidate.diff.is_empty(),
            binary_omitted: candidate
                .diff
                .lines()
                .any(|line| line == "GIT binary patch"),
            check: "pending".into(),
            checks: Vec::new(),
            before: Vec::new(),
            verification: String::new(),
            verified: None,
            reviewer: None,
            route_reason: None,
            ci: None,
            sync: attempt
                .checked_sub(1)
                .and_then(|n| self.plan.rounds[n].sync.as_ref())
                .filter(|s| s.conflicted())
                .map(sync::Synced::resolved),
            assessment: None,
        });
        if candidate.question.is_some() {
            let round = &mut self.plan.rounds[attempt];
            round.check = "blocked".into();
            round.verification = candidate.verification.clone();
            return self
                .save("blocked", crate::checkin::WAITING, Some(&candidate))
                .await;
        }
        if self.plan.bot_pr.is_some() && candidate.diff.is_empty() {
            let reason = "The local repair left no patch. Inspect the checkout and confirm the maintenance lead supports editing.";
            let round = &mut self.plan.rounds[attempt];
            round.check = "blocked".into();
            round.assessment = Some(Assessment::missing(reason));
            return self
                .end(job, &candidate, "blocked", "blocked", reason)
                .await;
        }
        self.save(
            "checking",
            "Saving the candidate for verification",
            Some(&candidate),
        )
        .await
    }

    /// Record an ending, then write it. A restart in between writes it on
    /// the next start.
    async fn end(
        &mut self,
        job: &Job,
        candidate: &Outcome,
        stage: &str,
        status: &str,
        message: &str,
    ) -> Result<()> {
        self.plan.ending = Some(Ending {
            stage: stage.into(),
            status: status.into(),
            message: message.into(),
        });
        let mut tx = self.app.db.begin().await?;
        self.checkpoint(&mut *tx, message, Some(candidate)).await?;
        tx.commit().await?;
        self.plan.ending = None;
        self.finish(job, candidate, stage, status, message, None)
            .await
    }

    /// The candidate of round n as the DEV step left it, for its check.
    async fn unchecked(&self, attempt: usize) -> Result<Outcome> {
        let round = &self.plan.rounds[attempt];
        let (answer, diff, verification) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT answer,diff,verification FROM runs WHERE id=$1",
        )
        .bind(self.id)
        .fetch_one(&self.app.db)
        .await?;
        Ok(Outcome {
            base: round.base.clone(),
            tree: round.tree.clone(),
            answer,
            diff,
            verification,
            readings_saved: true,
            ..Outcome::default()
        })
    }

    /// The host checks round n's candidate for REV, then runs Live drive.
    /// Run again after a restart, it repeats only what is not recorded.
    async fn check_step(
        &mut self,
        job: &mut Job,
        attempt: usize,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        if self.plan.rounds[attempt].check == "pending" {
            let mut candidate = self.unchecked(attempt).await?;
            let checkout = runner::planned_checkout(job).await?;
            if (candidate.base.as_str(), candidate.tree.as_str())
                != (checkout.base.as_str(), checkout.tree.as_str())
            {
                let round = &mut self.plan.rounds[attempt];
                round.base = checkout.base.clone();
                round.tree = checkout.tree.clone();
                round.has_patch = !checkout.diff.is_empty();
                round.binary_omitted = checkout.diff.lines().any(|line| line == "GIT binary patch");
                round.verified = None;
                round.sync = None;
                candidate = Outcome {
                    answer: candidate.answer,
                    ..checkout
                };
                self.save(
                    "checking",
                    "Checking the current checkout",
                    Some(&candidate),
                )
                .await?;
            }
            let known = self.plan.checked_before(attempt);
            // What an earlier round found on the same base still holds.
            candidate.before = self.plan.rounds[..attempt]
                .iter()
                .filter(|r| r.base == candidate.base)
                .flat_map(|r| r.before.iter().cloned())
                .collect();
            // Confirm availability before running checks on behalf of REV.
            // Legacy review-only sprints check first, as before.
            if known.is_none() && !self.plan.legacy && self.plan.needs_review(attempt) {
                self.select_reviewer(job, attempt).await?;
                self.save(
                    "checking",
                    &format!("Round {} · Running the saved check for REV", attempt + 1),
                    None,
                )
                .await?;
            }
            let mut candidate = if let Some(known) = known {
                let round = &self.plan.rounds[known];
                candidate.verified = round.check == "passed";
                candidate.verification = round.verification.clone();
                candidate.checks = round.checks.clone();
                candidate
            } else {
                let mut check_job = job.clone();
                if let Some(step) = self.step.filter(|_| self.plan.maintenance_base.is_none()) {
                    let (tries, waiting) = sqlx::query_as::<_, (i32, bool)>(
                        "SELECT tries,machine_wait_since IS NOT NULL FROM runs WHERE id=$1",
                    )
                    .bind(step)
                    .fetch_one(&self.app.db)
                    .await?;
                    if let Some(alternate) =
                        runner::dev::Remote::alternate(self.app, self.id, tries, waiting, step).await?
                    {
                        check_job.remote = (alternate.machine.kind != "local").then_some(alternate);
                    }
                }
                let fallback = Outcome {
                    base: candidate.base.clone(),
                    tree: candidate.tree.clone(),
                    answer: candidate.answer.clone(),
                    diff: candidate.diff.clone(),
                    blocked: true,
                    ..Outcome::default()
                };
                match jobs::dispatch(
                    self.app,
                    self.id,
                    self.login,
                    &check_job,
                    Phase::Check(Box::new(candidate)),
                    stop,
                )
                .await
                {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        current(self.app, self.id).await?;
                        if *stop.borrow() {
                            return Err(error);
                        }
                        if error.is::<runner::dev::MachineBusy>() {
                            return Err(error);
                        }
                        Outcome {
                            verification: crate::vault::scrub::scrub_owned(format!(
                                "The check could not run. {error}"
                            )),
                            ..fallback
                        }
                    }
                }
            };
            if candidate.blocked
                && let Some(step) = self.step
                && crate::conductor::retry_step(
                    self.app,
                    self.id,
                    step,
                    "The saved check could not run. It will try again.",
                    false,
                )
                .await?
            {
                return Ok(());
            }
            let round = &mut self.plan.rounds[attempt];
            // A preflight choice is not a review receipt. A later reserve
            // or login failure must leave the evidence without a reviewer.
            round.reviewer = None;
            round.route_reason = None;
            round.checks = std::mem::take(&mut candidate.checks);
            round.before = if candidate.verified {
                Vec::new()
            } else {
                std::mem::take(&mut candidate.before)
            };
            round.verification = candidate.verification.replace('\0', "");
            round.check = if candidate.verified {
                "passed"
            } else if candidate.blocked
                && !round.checks.iter().any(|check| check.status == "failed")
            {
                "unavailable"
            } else {
                "failed"
            }
            .into();
            self.save("checking", "Recording dev evidence", Some(&candidate))
                .await?;
            let binary = self.plan.rounds[attempt].binary_omitted;
            if self.plan.legacy && binary {
                let reason = "This patch includes binary data. Inspect the download and verify the binary changes separately.";
                self.plan.rounds[attempt].assessment = Some(Assessment::missing(reason));
                return self
                    .end(job, &candidate, "blocked", "blocked", reason)
                    .await;
            }
        }
        if self.plan.live_drive.is_some()
            && self.plan.rounds[attempt].drive.is_none()
            && self.plan.rounds[attempt].check != "unavailable"
        {
            let candidate = self.saved_candidate(attempt).await?;
            self.drive(job, &candidate, attempt).await?;
            self.save("driving", "Recording Live drive evidence", None)
                .await?;
        }
        self.keep_approval(attempt).await
    }

    /// REV reviews round n, and its verdict decides what comes next.
    async fn review_step(
        &mut self,
        job: &mut Job,
        attempt: usize,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        // Checked and going to REV: CI starts on it at the same time. Nothing
        // here waits for GitHub or fails with it.
        if let Err(e) = crate::github::draft::again(&self.app.db, self.id).await {
            eprintln!("Draft pull request of {} not queued: {e}", self.id);
        }
        crate::questions::reviewed(self.app, self.id).await?;
        let mut candidate = self.saved_candidate(attempt).await?;
        if self.plan.maintenance_base.is_some() && (self.restarted || self.carry.is_some()) {
            runner::confirm_delivery(job, &candidate).await?;
        }
        if !self.plan.legacy && self.plan.rounds[attempt].binary_omitted {
            // runs.diff already holds the full Git export. Restrict model
            // input (both inline and on disk) to paths and text changes.
            candidate.diff = runner::review_diff(job, &candidate.base, &candidate.tree).await?;
        }
        let Some((assessment, verified)) = self.review(job, &candidate, attempt, stop).await?
        else {
            return Ok(());
        };
        let verdict = assessment.verdict;
        self.weigh_checks(attempt, verdict).await;
        self.assess(job, &candidate, attempt, assessment, verified)
            .await?;
        candidate.verified = self.plan.rounds[attempt].sound();
        self.verdict(job, &candidate, attempt, verdict).await
    }

    pub(super) async fn verdict(
        &mut self,
        job: &Job,
        candidate: &Outcome,
        attempt: usize,
        verdict: Verdict,
    ) -> Result<()> {
        match self.plan.after(verdict, attempt, &candidate.tree) {
            // A repair after the conclusion: what PLN published stays.
            After::Conclude if self.plan.conclusion.is_some() => {
                self.finish(
                    job,
                    candidate,
                    "concluded",
                    "verified",
                    "REV approved the repair. PLN's conclusion stands.",
                    None,
                )
                .await
            }
            After::Conclude if self.plan.ends_itself() => self.close(job, candidate).await,
            After::Conclude => self.after_approval(job, candidate).await,
            After::Repair => Ok(()),
            After::Escalate => self.escalate(attempt).await,
            After::End(stage, status, message) => {
                self.finish(job, candidate, stage, status, message, None)
                    .await
            }
        }
    }

    /// Write the ending the last step decided but did not get to write.
    async fn settle_step(&mut self, job: &Job) -> Result<()> {
        let last = self.plan.rounds.len().checked_sub(1);
        let candidate = match last {
            Some(attempt) => self.saved_candidate(attempt).await?,
            None => runner::planned_checkout(job).await?,
        };
        if let Some(ending) = self.plan.ending.take() {
            return self
                .finish(
                    job,
                    &candidate,
                    &ending.stage,
                    &ending.status,
                    &ending.message,
                    None,
                )
                .await;
        }
        if self.plan.plan.as_ref().is_some_and(|s| !s.feasible()) {
            return self
                .finish(
                    job,
                    &candidate,
                    "blocked",
                    "blocked",
                    "PLN found a feasibility blocker. Review the plan before starting DEV.",
                    None,
                )
                .await;
        }
        let attempt = last.context("Nothing to record.")?;
        let verdict = self.plan.rounds[attempt]
            .assessment
            .as_ref()
            .context("Nothing to record.")?
            .verdict;
        self.verdict(job, &candidate, attempt, verdict).await
    }

    /// The first DEV turn of a single-unit delivery, on the routed model.
    async fn develop_initial(
        &mut self,
        job: &mut Job,
        handoff: Option<&str>,
        initial_reason: Option<String>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(Outcome, Option<String>)> {
        let current = Lead {
            provider: job.provider.clone(),
            model: job.model.clone(),
            effort: job.effort.clone(),
        };
        let primary = self
            .dev_policy
            .as_ref()
            .map_or(current.clone(), |p| p.primary.clone());
        let (lead, reason) = self
            .route(job, "DEV", None, &primary, self.dev_policy.clone())
            .await?;
        let reason = if lead == current && self.carry.is_none() {
            initial_reason
        } else {
            reason
        };
        if lead != current {
            let kind = job.kind.clone();
            select(self, job, &kind, lead.clone()).await?;
            // Another provider cannot resume this session: start it fresh
            // from the conversation, as a work unit would.
            if job.session.take().is_some() {
                job.prompt = handoff
                    .context("Missing DEV handoff for a model switch")?
                    .to_owned();
            }
            sqlx::query(
                "UPDATE runs SET provider=$2,model=$3,effort=$4,route_reason=$5 WHERE id=$1",
            )
            .bind(self.id)
            .bind(&lead.provider)
            .bind(&lead.model)
            .bind(&lead.effort)
            .bind(&reason)
            .execute(&self.app.db)
            .await?;
        }
        if self.waited.is_some() {
            // The whole prompt, for when this step's own session is not
            // worth going on in (`open`).
            self.chat = None;
            if job.session.take().is_some() {
                job.prompt = handoff
                    .context("Missing DEV handoff after a wait")?
                    .to_owned();
            }
        }
        if lead != current && self.carry.is_none() {
            job.prompt += &format!(
                "\nModel switch from {} ({}) to {} ({}). Continue the same conversation from the person’s messages and final answers.\n",
                current.provider,
                current.model.as_deref().unwrap_or("default"),
                lead.provider,
                lead.model.as_deref().unwrap_or("default")
            );
        }
        if self.carry.is_some() {
            let note = self.carry_note(&lead, true);
            job.prompt += &note;
            // Like a unit or repair, leave the routing checkpoint before
            // opening the inbox. Steering belongs to this same DEV round.
            self.save("development", "DEV is continuing the build", None)
                .await?;
        }
        // A new session after a wait has nothing the person said to the turn
        // before it, and the chat's history leaves this run out.
        if self.plan.part.is_some() || self.waited.is_some() {
            let said = self.updates(None).await?;
            if !said.is_empty() {
                let said: Vec<_> = said.into_iter().map(|(body, _)| body).collect();
                let since = if self.plan.part.is_some() {
                    "What the person answered since the sprint was planned."
                } else {
                    "What the person said while this work ran."
                };
                job.prompt += &format!("\n{since} Follow it: {}\n", json!(said));
            }
        }
        job.prompt += self.restart_note();
        self.begin(job, "DEV", None, "develop", 0, reason.as_deref())
            .await?;
        if self.waited.is_some() {
            job.session = self.own_session(&lead);
        }
        let candidate = self.develop(job, stop).await?;
        self.record(job, "lead", &candidate, reason.as_deref())
            .await?;
        Ok((candidate, reason))
    }

    /// The note an editing step starts with after the server restarted
    /// during its previous turn.
    pub(super) fn restart_note(&self) -> &'static str {
        if self.broke_off {
            "\nThe server restarted during the previous turn on this step. Its edits are in this checkout: inspect the worktree and continue the same task.\n"
        } else {
            ""
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(extra: Value) -> Plan {
        let mut base = json!({
            "stage":"development","reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","fallback":null,"rounds":[],
            "active_unit":null,"live_drive":null,"planner":null,"planner_workload":null,
            "planner_fallback":null,"plan":null,"conclusion":null,"repairer":null,
            "repair_route_reason":null,"repairs":2
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    fn round(check: &str, verdict: Option<&str>) -> Value {
        let mut round = json!({
            "developer":{"provider":"codex","model":null,"effort":null},"dev_route_reason":null,
            "drive":null,"base":"b","tree":"t","has_patch":true,"binary_omitted":false,
            "check":check,"verification":"","reviewer":null,"route_reason":null
        });
        if let Some(verdict) = verdict {
            round.as_object_mut().unwrap().extend(
                json!({"verdict":verdict,"evidence":"e","gaps":"","findings":[]})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
        }
        round
    }

    #[test]
    fn steps_round_trip_through_their_rows() {
        for next in [
            Next::Plan,
            Next::Assess,
            Next::Develop,
            Next::Unit(3),
            Next::Check(0),
            Next::Review(4),
            Next::Repair(2),
            Next::Sync,
            Next::Conclude,
            Next::Settle,
        ] {
            let round = next.round().map(|r| r as i32);
            let unit = next.unit().map(|u| u as i32);
            assert_eq!(Next::from_row(next.kind(), round, unit), Some(next.clone()));
        }
        assert_eq!(Next::Review(0).seat(), Some("REV"));
        assert_eq!(limits::stage_seat("verifying"), Some("REV"));
        assert_eq!(Next::Conclude.seat(), Some("PLN"));
        assert_eq!(Next::Check(0).seat(), None);
        assert_eq!(Next::Settle.seat(), None);
        assert_eq!(Next::from_row("review", None, None), None);
        // A step from before 0192 that a restart takes up again.
        let old = |step| Next::from_row(step, Some(1), None);
        assert_eq!(old("verify"), Some(Next::Review(1)));
        assert_eq!(old("liberties"), Some(Next::Settle));
    }

    #[test]
    fn the_next_step_follows_the_record() {
        // A single delivery: develop, check, review, then repair or end.
        assert_eq!(plan(json!({})).next(), Some(Next::Develop));
        let checking = plan(json!({"rounds":[round("pending", None)]}));
        assert_eq!(checking.next(), Some(Next::Check(0)));
        let reviewing = plan(json!({"rounds":[round("passed", None)]}));
        assert_eq!(reviewing.next(), Some(Next::Review(0)));
        let repair = plan(json!({"rounds":[round("passed", Some("changes_requested"))]}));
        assert_eq!(repair.next(), Some(Next::Repair(0)));
        let approved = plan(json!({"rounds":[round("passed", Some("approved"))]}));
        assert_eq!(approved.next(), Some(Next::Settle));
        // Live drive runs after the check, in the same step.
        let driving = plan(json!({"rounds":[round("passed", None)],"live_drive":"script"}));
        assert_eq!(driving.next(), Some(Next::Check(0)));
        // A planned sprint plans first.
        let planner = json!({"provider":"claude","model":null,"effort":null});
        assert_eq!(plan(json!({"planner":planner})).next(), Some(Next::Plan));
        // A mini-sprint's spec was agreed before launch: it builds at once,
        // and ends without PLN.
        let mini = plan(json!({"planner":planner,"agreed":true}));
        assert_eq!(mini.next(), Some(Next::Develop));
        let mini = plan(json!({"planner":planner,"agreed":true,
            "rounds":[round("passed", Some("approved"))]}));
        assert_eq!(mini.next(), Some(Next::Settle));
        // The operator's go after a check-in repairs the round REV judged.
        let resumed = plan(json!({"stage":"resuming",
            "rounds":[round("passed", Some("changes_requested"))],
            "escalations":[{"round":1,"objections":"x","rewrite":false,"choice":"go"}]}));
        assert_eq!(resumed.next(), Some(Next::Repair(0)));
        // A step stopped by a limit resumes as the same step.
        let paused = plan(
            json!({"stage":"continuing","rounds":[round("passed", None)],
            "paused":{"seat":"REV","unit":null,"step":"review","round":0,
                "lead":{"provider":"codex","model":null,"effort":null},
                "provider":"codex","reset_at":null,"choice":null}}),
        );
        assert_eq!(paused.next(), Some(Next::Review(0)));
        // Without automatic repair a request for changes ends the work.
        let no_repair =
            plan(json!({"repairs":0,"rounds":[round("passed", Some("changes_requested"))]}));
        assert_eq!(no_repair.next(), Some(Next::Settle));
        // YOLO's auto go after a check-in repairs, as the operator's would.
        let auto = plan(json!({"yolo":true,"stage":"resuming",
            "rounds":[round("passed", Some("changes_requested"))],
            "escalations":[{"round":1,"objections":"x","rewrite":false,"choice":"go","auto":true}]}));
        assert_eq!(auto.next(), Some(Next::Repair(0)));
        // Where the spec is the likely problem PLN corrects it first.
        let correcting = plan(json!({"yolo":true,"stage":"correcting",
            "rounds":[round("passed", Some("changes_requested"))]}));
        let step = correcting.next().unwrap();
        assert_eq!((&step, step.seat()), (&Next::Respec(0), Some("PLN")));
        assert_eq!(Next::from_row("respec", Some(0), None), Some(step));
    }

    #[test]
    fn a_corrected_spec_replaces_the_one_before() {
        let planner = json!({"provider":"claude","model":null,"effort":null});
        let mut sprint = plan(
            json!({"planner":planner,"plan":{"planner":planner,"route_reason":null,
            "tree":"t","feasible":true,"spec":"Add tax.","reason":"r"}}),
        );
        sprint.take_corrections(&[]);
        assert_eq!(sprint.spec(), Some("Add tax."));
        sprint.take_corrections(&[(2, "Tax is shown per line.".into())]);
        let spec = sprint.spec().unwrap();
        assert!(
            spec.starts_with("Add tax.\n") && spec.ends_with("- Unit 2: Tax is shown per line.\n")
        );
        // The spec that is published is the record's own.
        let mut saved = serde_json::to_value(&sprint).unwrap();
        assert_eq!(saved["plan"]["spec"], spec);
        // A mini-sprint has no planned spec: the correction is its first.
        saved["plan"] = Value::Null;
        saved["respecs"] = json!([{"round":8,"spec":"Add tax once.","changes":"c"}]);
        assert_eq!(plan(saved).spec(), Some("Add tax once."));
    }

    #[test]
    fn what_failed_live_goes_back_and_the_rest_is_merged() {
        let planner = json!({"provider":"claude","model":null,"effort":null});
        let used = |results: &[&str]| {
            let mut round = round("passed", Some("approved"));
            let criteria: Vec<_> = results
                .iter()
                .map(|r| json!({"criterion":r,"result":r}))
                .collect();
            round["verified"] = json!({"lead":{"provider":"codex","model":null,"effort":null},
                "summary":"s","criteria":criteria});
            round
        };
        let work = |stage: &str, rounds: Value| {
            plan(
                json!({"planner":planner,"agreed":true,"flow":2,"stage":stage,"rounds":rounds,
                "live_check":true}),
            )
        };
        let mut fresh = work("review", json!([round("passed", Some("approved"))]));
        assert_eq!(fresh.next(), Some(Next::Settle));
        assert!(fresh.may_try(0) && fresh.live_note(0).starts_with("The person wants"));
        // Without a request for it REV says whether there is one.
        fresh.live_check = false;
        assert!(fresh.live_note(0).starts_with("If the person asked"));
        let mut mixed = used(&["failed", "flagged", "noted"]);
        mixed["findings"] = json!([
            {"severity":"note","title":"Wrap","body":"No loss.","settled":true},
            {"severity":"note","title":"Missing row","body":"Suspected from code."},
            {"severity":"low","title":"Export","body":"Could not run."}
        ]);
        mixed["verified"]["criteria"][1]["settled"] = json!(true);
        mixed["verified"]["criteria"][2]["settled"] = json!(true);
        let result = work("verifying", json!([mixed]));
        assert_eq!(result.next(), Some(Next::Repair(0)));
        assert_eq!(result.settled_titles(), ["flagged", "noted", "wrap"]);
        assert_eq!(result.not_working(0), "failed");
        // A tree that was tried is not tried again.
        assert!(!result.may_try(0) && result.live_note(0).is_empty());
        let only = work("verifying", json!([used(&["flagged", "noted"])]));
        assert_eq!(only.next(), Some(Next::Settle));
        assert!(only.settled_titles().is_empty());
        // What cannot be shown here holds nothing up.
        let fine = json!([used(&["seen", "production", "not_verified"])]);
        assert_eq!(work("verifying", fine.clone()).next(), Some(Next::Settle));
        assert!(!work("verifying", fine.clone()).seen_working());
        // It waits for its merge outside of any step, then the app ends it.
        assert_eq!(work("merging", fine.clone()).next(), None);
        assert_eq!(work("concluding", fine).next(), Some(Next::Settle));
        // A failure is DEV's, counts as a round, and "stop" never merges it.
        let failed = json!([used(&["seen", "failed"])]);
        let mut broken = work("verifying", failed.clone());
        assert_eq!(broken.next(), Some(Next::Repair(0)));
        assert_eq!(broken.open_points(0), "failed when it was used: failed");
        assert!(!broken.accept_checks());
        broken.review_rounds = 1;
        assert!(matches!(
            broken.after(Verdict::Approved, 0, "t"),
            After::Escalate
        ));
        // REV approval does not reset either live-check stretch.
        let failed_round = used(&["failed"]);
        let mut repeated = work("verifying", json!(vec![failed_round; 8]));
        assert!(matches!(
            repeated.after(Verdict::Approved, 4, "t"),
            After::Escalate
        ));
        repeated.continued_after = 5;
        assert!(matches!(
            repeated.after(Verdict::Approved, 5, "t"),
            After::Repair
        ));
        assert!(matches!(
            repeated.after(Verdict::Approved, 7, "t"),
            After::Escalate
        ));
        // A repair that changed nothing is neither checked nor used again.
        let mut same = work(
            "review",
            json!([used(&["failed"]), round("passed", Some("approved"))]),
        );
        assert_eq!(same.checked_before(1), Some(0));
        assert_eq!(same.next(), Some(Next::Settle));
        // After a sync that kept an earlier check, nothing ran on this tree.
        same.rounds[0].sync = serde_json::from_value(json!({"carried":1,"checked":1})).unwrap();
        assert_eq!(same.checked_before(1), None);
        same.rounds[0].sync = None;
        same.rounds[1].tree = "repaired".into();
        assert_eq!(same.checked_before(1), None);
        assert!(same.may_try(1) && same.live_note(1).contains("\"failed\""));
    }

    #[test]
    fn a_red_check_repairs_an_approved_round_until_someone_judges_it() {
        let red = |judged: bool| {
            let mut round = round("passed", Some("approved"));
            round["ci"] = json!({"failing":["test"],"judged":judged});
            round
        };
        // Approved, but red: DEV repairs it as it would a finding.
        assert_eq!(
            plan(json!({"rounds":[red(false)]})).next(),
            Some(Next::Repair(0))
        );
        // REV approved knowing it: final.
        assert_eq!(
            plan(json!({"rounds":[red(true)]})).next(),
            Some(Next::Settle)
        );
        // Without automatic repair the approval ends the work.
        assert_eq!(
            plan(json!({"repairs":0,"rounds":[red(false)]})).next(),
            Some(Next::Settle)
        );
        // The same rounds count: at the check-in the person is asked.
        let due = plan(json!({"review_rounds":1,"rounds":[red(false)]}));
        assert_eq!(due.next(), Some(Next::Settle));
        assert!(matches!(
            due.after(Verdict::Approved, 0, "t"),
            After::Escalate
        ));
        assert_eq!(due.open_points(0), "failing on GitHub: test");
        // A go from an earlier round does not answer for this one.
        let reopened = plan(json!({"stage":"resuming",
            "rounds":[round("passed", Some("changes_requested")),red(false)],
            "escalations":[{"round":1,"objections":"x","rewrite":false,"choice":"go"}]}));
        assert_eq!(reopened.next(), Some(Next::Repair(1)));
        // "Stop" keeps an approved result.
        let mut kept = plan(json!({"stage":"resuming","rounds":[red(false)]}));
        assert!(kept.accept_checks());
        assert_eq!(kept.next(), Some(Next::Settle));
        // A concluded sprint repairs, then settles without concluding again.
        let planner = json!({"provider":"claude","model":null,"effort":null});
        let spec = json!({"planner":planner,"route_reason":null,
            "tree":"t","feasible":true,"spec":"s","reason":"r"});
        let sprint = plan(json!({"planner":planner,"plan":spec,"rounds":[red(false)]}));
        assert_eq!(sprint.next(), Some(Next::Repair(0)));
        let sprint = plan(json!({"planner":planner,"plan":spec,"rounds":[red(true)]}));
        assert_eq!(sprint.next(), Some(Next::Settle));
        let sprint =
            plan(json!({"planner":planner,"plan":spec,"stage":"concluding","rounds":[red(true)]}));
        assert_eq!(sprint.next(), Some(Next::Conclude));
    }
}
