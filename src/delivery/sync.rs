//! The default branch moved under work whose pull request is approved and
//! still open. The host merges the two (`runner::merged_onto`) and queues the
//! same work again: its first step moves the worktree. The check that passed
//! and REV's approval stand when no file was changed on both sides; otherwise
//! the check runs on the result and REV looks at it. What does not merge is a
//! DEV repair. None of this counts as a review round, and the branch only
//! grows: the push is a merge commit on what is there (`github::open`).
use super::*;
use crate::changes::What;
use std::path::Path;

/// The merge the host made, for the step that moves the worktree to it.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Moved {
    /// The default branch it was merged with.
    base: String,
    tree: String,
    /// Restore the approved tree before a GitHub repair, without a new round.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    repair: bool,
    #[serde(flatten)]
    synced: Synced,
}

/// A round that comes from the default branch, not from DEV's own work.
#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct Synced {
    /// Files left with conflicts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    conflicts: Vec<String>,
    /// Files changed on both sides, conflicts among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    both: Vec<String>,
    /// DEV resolved the conflicts here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    resolved: bool,
    /// The round whose approval stands for this one, from 1. The database
    /// checks it (`git_handoff`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carried: Option<usize>,
    /// The round whose passing check stands for this one, from 1. The
    /// database checks it as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked: Option<usize>,
    /// It came from the sprint's own branch, not from the default branch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    sprint: bool,
    /// Nothing came in: the person answered a question after the approval.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    answered: bool,
}

impl Moved {
    pub(super) fn new(base: &str, tree: String, synced: Synced) -> Self {
        Self {
            base: base.to_owned(),
            tree,
            repair: false,
            synced,
        }
    }

    pub(super) fn base(&self) -> &str {
        &self.base
    }

    pub(super) fn tree(&self) -> &str {
        &self.tree
    }

    pub(super) fn before_repair(base: String, tree: String) -> Self {
        Self {
            base,
            tree,
            repair: true,
            synced: Synced::default(),
        }
    }
}

/// File names in a prompt, bounded.
fn names(files: &[String]) -> String {
    let mut text = files
        .iter()
        .take(40)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > 40 {
        text += &format!(" and {} more", files.len() - 40);
    }
    text
}

impl Synced {
    /// A unit joined with the ones that landed before it.
    pub(super) fn on_branch(conflicts: Vec<String>, both: Vec<String>) -> Self {
        Self {
            conflicts,
            both,
            sprint: true,
            ..Self::default()
        }
    }

    fn place(&self) -> &'static str {
        if self.sprint {
            "the sprint branch"
        } else {
            "the default branch"
        }
    }

    pub(super) fn conflicted(&self) -> bool {
        !self.conflicts.is_empty() && !self.resolved
    }

    /// Merged without a file changed on both sides.
    fn apart(&self) -> bool {
        self.both.is_empty() && self.conflicts.is_empty() && !self.answered
    }

    /// The round DEV's resolution makes.
    pub(super) fn resolved(&self) -> Self {
        Self {
            resolved: true,
            ..self.clone()
        }
    }

    /// What REV is told about this round.
    fn review(&self) -> String {
        let place = self.place();
        if self.answered {
            "The person answered a question after your approval, and nothing else changed. Their answer is in accepted_updates_in_order. Judge whether the work still fits what they said.".into()
        } else if self.resolved {
            format!(
                "Synced with {place}: DEV resolved conflicts in {}. Check that both sides are kept.",
                names(&self.conflicts)
            )
        } else if self.apart() {
            format!("Synced with {place} since your approval. repair.patch holds what came in.")
        } else {
            format!(
                "Synced with {place} since your approval. Both sides changed {}, or gave a migration there the same number. repair.patch holds what came in. Judge whether the change still does what was agreed.",
                names(&self.both)
            )
        }
    }
}

impl Plan {
    /// Review rounds up to this one, without the ones the default branch made.
    pub(super) fn counted(&self, attempt: usize) -> usize {
        attempt + 1
            - self
                .rounds
                .iter()
                .take(attempt + 1)
                .filter(|r| r.sync.is_some())
                .count()
    }

    /// Why DEV repairs this round, where it did not merge.
    pub(super) fn conflict(&self, attempt: usize) -> Option<String> {
        let sync = self.rounds.get(attempt)?.sync.as_ref()?;
        sync.conflicted()
            .then(|| format!("DEV is resolving the conflicts with {}", sync.place()))
    }

    /// The next step moves this work to that merge.
    pub(super) fn follow_on(&mut self, moved: Moved) {
        self.sync = Some(moved);
        self.stage = "resuming".into();
    }

    /// Whether REV is needed for this round before its check has run.
    pub(super) fn needs_review(&self, attempt: usize) -> bool {
        !self.rounds[attempt]
            .sync
            .as_ref()
            .is_some_and(Synced::apart)
    }

    /// The round whose passing check still says how the last one does, from 1.
    fn standing_check(&self) -> Option<usize> {
        let last = self.rounds.last().filter(|r| r.check == "passed")?;
        let before = last.sync.as_ref().and_then(|s| s.checked);
        Some(before.unwrap_or(self.rounds.len()))
    }

    /// Keep the approval of the round before on a synced one, once its check
    /// and Live drive passed. False when REV has to look.
    fn carry_approval(&mut self, attempt: usize) -> bool {
        let Some((round, before)) = self.rounds[..=attempt].split_last_mut() else {
            return false;
        };
        let (Some(sync), Some(last)) = (&mut round.sync, before.last()) else {
            return false;
        };
        let approved = last
            .assessment
            .as_ref()
            .filter(|a| a.verdict == Verdict::Approved);
        let (true, true, true, Some(approved)) = (
            sync.apart(),
            round.check == "passed",
            self.live_drive.is_none() || round.drive.as_ref().is_some_and(|d| d.passed),
            approved,
        ) else {
            return false;
        };
        sync.carried = Some(
            last.sync
                .as_ref()
                .and_then(|s| s.carried)
                .unwrap_or(attempt),
        );
        round.assessment = Some(approved.carried());
        round.reviewer = last.reviewer.clone();
        round.verified = last.verified.clone();
        round.route_reason = last.route_reason.clone();
        // Checks REV already judged are not a reason to repair again.
        round.ci = last.ci.clone();
        true
    }
}

impl Round {
    /// Whether REV's approval of an earlier round stands for this one.
    pub(super) fn kept(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.carried.is_some())
    }

    /// Whether its check is that of an earlier round, on that round's tree.
    pub(super) fn check_stands(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.checked.is_some())
    }
}

impl Sprint<'_> {
    pub(super) fn sync_note(&self, attempt: usize) -> String {
        self.plan.rounds[attempt]
            .sync
            .as_ref()
            .map(|s| format!("{}\n", s.review()))
            .unwrap_or_default()
    }

    /// Move the worktree to the merge and record it as a round. Run again
    /// after a restart, it ends in the same place.
    pub(super) async fn sync_step(&mut self, job: &Job) -> Result<()> {
        let moved = self.plan.sync.clone().context("Nothing to sync.")?;
        let attempt = self.plan.rounds.len();
        let last = self.plan.rounds.last().context("Nothing to sync.")?;
        let mut candidate = if moved.synced.answered {
            runner::planned_checkout(job).await?
        } else {
            let before = crate::worktrees::before_sync(
                self.app,
                self.id,
                job,
                &last.tree,
                &moved.base,
                &moved.tree,
                self.restarted,
            )
            .await?;
            runner::sync(job, Some(&before), &moved.base, &moved.tree).await?
        };
        if moved.repair {
            self.plan.sync = None;
            return self
                .save(
                    "resuming",
                    "DEV is ready to repair the GitHub checks.",
                    None,
                )
                .await;
        }
        candidate.answer = self.saved_candidate(attempt - 1).await?.answer;
        candidate.readings_saved = true;
        let conflicted = moved.synced.conflicted();
        let place = moved.synced.place();
        let assessment = conflicted.then(|| {
            Assessment::requested(
                &format!("Conflicts with {place}"),
                &format!(
                    "{} hold conflict markers, or only one side, after a merge with {place}. Keep what both sides mean and leave no markers. This work's version: git show {}:<file>. The other: git show {}:<file>.",
                    names(&moved.synced.conflicts),
                    last.tree,
                    moved.base
                ),
            )
        });
        let mut synced = moved.synced;
        let answered = synced.answered;
        if candidate.tree != moved.tree && synced.apart() {
            // Ignore rules that came in leave files out: REV looks.
            synced.both.push(".gitignore".into());
        }
        synced.checked = self.plan.standing_check().filter(|_| synced.apart());
        let checked = synced.checked.map(|n| &self.plan.rounds[n - 1]);
        if let (Some(n), Some(round)) = (synced.checked, checked) {
            candidate.verification += &format!(
                "\nNot run again: {place} changed none of this work's files. This is the check of round {n}.\n\n{}",
                round.verification
            );
        }
        let (checks, verification) = checked.map_or_else(Default::default, |round| {
            (round.checks.clone(), candidate.verification.clone())
        });
        self.plan.rounds.push(Round {
            developer: last.developer.clone(),
            dev_route_reason: None,
            drive: None,
            flags: Vec::new(),
            base: candidate.base.clone(),
            tree: candidate.tree.clone(),
            has_patch: !candidate.diff.is_empty(),
            binary_omitted: candidate
                .diff
                .lines()
                .any(|line| line == "GIT binary patch"),
            // Conflicts are never checked, reviewed or pushed.
            check: if conflicted {
                "blocked"
            } else if synced.checked.is_some() {
                "passed"
            } else {
                "pending"
            }
            .into(),
            checks,
            before: Vec::new(),
            verification,
            // The same files: what was seen working still is.
            verified: synced.answered.then(|| last.verified.clone()).flatten(),
            reviewer: None,
            route_reason: None,
            ci: None,
            sync: Some(synced),
            assessment,
        });
        self.plan.sync = None;
        // With a Live drive the next step runs that first.
        if self.plan.carry_approval(attempt) {
            return self.save("review", KEPT, Some(&candidate)).await;
        }
        self.save(
            "checking",
            &if conflicted {
                format!("Conflicts with {place}. DEV resolves them.")
            } else if answered {
                ANSWERED.into()
            } else {
                format!("Synced with {place}")
            },
            Some(&candidate),
        )
        .await
    }

    /// After a round's check: a synced round may keep REV's approval.
    pub(super) async fn keep_approval(&mut self, attempt: usize) -> Result<()> {
        if self.plan.carry_approval(attempt) {
            self.save("review", KEPT, None).await?;
        }
        Ok(())
    }
}

/// Put reviewed work back in the queue with its plan as it now stands. What
/// it asked, and the seal of an earlier approval, are over.
pub(super) async fn requeue(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &Plan,
    line: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE runs SET delivery=$2,status='queued',finished_at=NULL,review_fingerprint=NULL,
            question=NULL,switch_requested=NULL,progress=$3
         WHERE id=$1 AND NOT cancel_requested RETURNING id",
    )
    .bind(id)
    .bind(Json(plan))
    .bind(line)
    .fetch_one(&mut **tx)
    .await
    .map(drop)
}

pub(super) const KEPT: &str = "Synced with the default branch. REV's approval stands.";

const ANSWERED: &str = "You answered after the approval. REV looks again.";

/// How approved work stands to a default branch that moved.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Follow {
    /// It stands as it is.
    Clean,
    /// Queued to bring the default branch in.
    Back,
    /// Both sides changed the same files, and the work cannot be taken up
    /// again: only the person can say that it is merged like this.
    Stuck,
}

/// The default branch is at `base` now. Queue the work again when its approved
/// pull request has to follow. `always`: also when nothing overlaps, because
/// GitHub wants the branch current.
pub(crate) async fn follow(
    app: &App,
    id: Uuid,
    repo: &Path,
    base: &str,
    always: bool,
) -> Result<Follow> {
    let Json(plan) = sqlx::query_scalar::<_, Json<Plan>>("SELECT delivery FROM runs WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let Some(round) = plan.rounds.last().filter(|r| r.base != base) else {
        return Ok(Follow::Clean);
    };
    let Some(merge) = runner::merged_onto(repo, &round.base, &round.tree, base).await? else {
        return Ok(Follow::Stuck);
    };
    let synced = Synced {
        conflicts: merge.conflicts,
        both: merge.both,
        ..Synced::default()
    };
    let apart = synced.apart();
    if apart && !always {
        return Ok(Follow::Clean);
    }
    let able = !synced.conflicted() || plan.repairs > 0;
    let moved = Moved::new(base, merge.tree, synced);
    let line = "The default branch moved. Queued to sync.";
    Ok(
        if able && take_up(app, id, &round.tree, line, |plan| plan.follow_on(moved)).await? {
            Follow::Back
        } else {
            Follow::Stuck
        },
    )
}

/// The person answered a question of work that waits for its merge: REV looks
/// at it again with the answer. False when it cannot be taken up again.
pub(crate) async fn answered(app: &App, id: Uuid) -> Result<bool> {
    let Json(plan) = sqlx::query_scalar::<_, Json<Plan>>("SELECT delivery FROM runs WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    let Some(round) = plan.rounds.last().filter(|_| plan.merging()) else {
        return Ok(false);
    };
    let synced = Synced {
        answered: true,
        ..Synced::default()
    };
    let moved = Moved::new(&round.base, round.tree.clone(), synced);
    let mut tx = app.db.begin().await?;
    let Some(Json(mut plan)) = sqlx::query_scalar::<_, Json<Plan>>(
        "SELECT r.delivery FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND r.conducted AND r.status='running' AND NOT r.cancel_requested
           AND NOT work_on_hold(r) AND r.delivery->>'stage'='merging' AND unread_answer(r.id)
           AND NOT EXISTS(SELECT FROM pull_requests p LEFT JOIN merges x ON x.pull_request=p.id
               WHERE p.run_id=r.id AND (p.state<>'open' OR x.id IS NOT NULL OR EXISTS(SELECT FROM merge_word(p) g WHERE g.pr_id=p.id)))
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .filter(|Json(plan)| {
        plan.rounds
            .last()
            .is_some_and(|last| last.tree == round.tree)
    }) else {
        return Ok(false);
    };
    crate::standstill::close(&mut tx, id, &crate::standstill::MERGING).await?;
    plan.follow_on(moved);
    requeue(&mut tx, id, &plan, ANSWERED).await?;
    card::take_back(&mut tx, id, &plan).await?;
    tx.commit().await?;
    app.changed_in(What::around(id));
    crate::scheduler::wake();
    Ok(true)
}

/// Queue approved work again with what `change` puts in its plan as the next
/// step. Only where its approval of `tree` still stands, nothing is merged,
/// the chat has not moved on, and the dev settings are the ones REV approved.
pub(super) async fn take_up(
    app: &App,
    id: Uuid,
    tree: &str,
    line: &str,
    change: impl FnOnce(&mut Plan),
) -> Result<bool> {
    let open = format!("SELECT r.delivery {}", ci::OPEN);
    if sqlx::query_scalar::<_, Json<Plan>>(&open)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .is_none()
    {
        return Ok(false);
    }
    crate::worktrees::open_for(app, id).await?;
    let mut tx = app.db.begin().await?;
    let still =
        sqlx::query_scalar::<_, Json<Plan>>(&format!("{open} FOR UPDATE OF r,q FOR SHARE OF c,m"))
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(Json(mut plan)) =
        still.filter(|plan| plan.rounds.last().is_some_and(|r| r.tree == tree))
    else {
        return Ok(false);
    };
    crate::standstill::close(&mut tx, id, &crate::standstill::MERGING).await?;
    change(&mut plan);
    requeue(&mut tx, id, &plan, line).await?;
    card::take_back(&mut tx, id, &plan).await?;
    tx.commit().await?;
    app.changed_in(What::around(id));
    crate::scheduler::wake();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(rounds: Value) -> Plan {
        serde_json::from_value(json!({
            "stage":"review","reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","fallback":null,"rounds":rounds,
            "active_unit":null,"live_drive":null,"planner":null,"planner_workload":null,
            "planner_fallback":null,"plan":null,"conclusion":null,"repairer":null,
            "repair_route_reason":null,"legacy":false
        }))
        .unwrap()
    }

    fn round(check: &str, verdict: Option<&str>, sync: Value) -> Value {
        let mut round = json!({
            "developer":{"provider":"codex","model":null,"effort":null},"dev_route_reason":null,
            "drive":null,"base":"b","tree":"t","has_patch":true,"binary_omitted":false,
            "check":check,"verification":"","reviewer":null,"route_reason":null
        });
        if let Some(verdict) = verdict {
            round["reviewer"] = json!({"provider":"claude","model":null,"effort":null});
            round["verdict"] = json!(verdict);
            round["evidence"] = json!("e");
            round["gaps"] = json!("");
            round["findings"] = json!([]);
        }
        if !sync.is_null() {
            round["sync"] = sync;
        }
        round
    }

    #[test]
    fn an_approval_is_kept_only_where_nothing_overlaps_and_the_check_passed() {
        let approved = || round("passed", Some("approved"), Value::Null);
        let mut clean = plan(json!([approved(), round("passed", None, json!({}))]));
        assert!(!clean.needs_review(1) && clean.carry_approval(1));
        assert_eq!(clean.rounds[1].sync.as_ref().unwrap().carried, Some(1));
        assert!(clean.rounds[1].reviewer.is_some());
        // A second sync still names the round REV judged.
        let next: Round = serde_json::from_value(round("passed", None, json!({}))).unwrap();
        clean.rounds.push(next);
        assert!(clean.carry_approval(2));
        assert_eq!(clean.rounds[2].sync.as_ref().unwrap().carried, Some(1));
        for (check, sync) in [
            ("failed", json!({})),
            ("passed", json!({"both":["a.py"]})),
            (
                "passed",
                json!({"conflicts":["a.py"],"both":["a.py"],"resolved":true}),
            ),
            ("passed", Value::Null),
        ] {
            let mut other = plan(json!([approved(), round(check, None, sync)]));
            assert!(!other.carry_approval(1));
            assert!(other.rounds[1].assessment.is_none());
        }
        // REV approved past a failed check; the same check passed on this round.
        let mut judged = round("failed", Some("approved"), Value::Null);
        judged["unrelated"] = json!({"title":"Old","why":"Red before."});
        let mut kept = plan(json!([judged, round("passed", None, json!({}))]));
        assert!(kept.carry_approval(1) && kept.rounds[0].unrelated().is_some());
        assert!(json!(kept.rounds[1])["unrelated"].is_null());
        let refused = round("passed", Some("changes_requested"), Value::Null);
        assert!(!plan(json!([refused, round("passed", None, json!({}))])).carry_approval(1));
    }

    #[test]
    fn what_the_default_branch_made_is_not_a_review_round() {
        let asked = || round("passed", Some("changes_requested"), Value::Null);
        let conflict = json!({"conflicts":["a.py"],"both":["a.py"]});
        let resolved = json!({"conflicts":["a.py"],"both":["a.py"],"resolved":true});
        let plan = plan(json!([
            asked(),
            asked(),
            asked(),
            round("passed", Some("approved"), Value::Null),
            round("blocked", Some("changes_requested"), conflict),
            round("passed", Some("changes_requested"), resolved),
            asked()
        ]));
        assert_eq!(plan.counted(3), 4);
        assert_eq!(plan.counted(5), 4);
        assert!(!plan.escalation_due(4) && !plan.escalation_due(5));
        assert!(plan.escalation_due(6));
    }
}
