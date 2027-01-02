//! YOLO work that keeps failing review or verification. From `escalation::SPEC_ROUNDS` on
//! the spec is the likely problem: PLN corrects it, and the work goes on by
//! itself. Every `AGAIN_AFTER` rounds after that PLN looks again, up to `LIMIT`
//! corrections in the same work. The person is asked when PLN says no spec can
//! help, or when the next check-in comes after `LIMIT` corrections and REV still
//! objects. Without YOLO nothing here runs: the work stops and asks.
use super::*;
use crate::marks::{Args, Mark};

/// One correction. Its spec replaces the one before.
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Respec {
    /// The review round it followed.
    pub(super) round: usize,
    pub(super) spec: String,
    /// What changed and why, for DEV, REV and the person.
    pub(super) changes: String,
}

/// What PLN marks about it: `sc spec`.
#[derive(Serialize, Deserialize)]
enum Correction {
    Open,
    Made {
        spec: String,
        changes: String,
    },
    /// What a person has to decide or supply.
    Asked(String),
}

impl Mark for Correction {
    const WORD: &'static str = "spec";
    const HELP: &'static str = r#"sc spec correct "WHAT CHANGED AND WHY" --file PATH   the whole corrected spec in Markdown (or - for standard input)
sc spec ask "WHAT IS NEEDED"                         no spec can help: a person has to decide or supply something
Marking again replaces what you marked before."#;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "correct" => {
                let changes = args.text("what changed and why")?;
                let spec = args.document("spec")?;
                *self = Self::Made { spec, changes };
                Ok("Marked: the spec is corrected. DEV goes on with it.".into())
            }
            "ask" => {
                *self = Self::Asked(args.text("what is needed")?);
                Ok("Marked: the person is asked.".into())
            }
            other => Err(format!("sc spec has no “{other}”.")),
        }
    }

    fn missing(&self) -> Option<String> {
        matches!(self, Self::Open).then(|| {
            "You have not marked the correction: sc spec correct, or sc spec ask when a person has to decide.".into()
        })
    }
}

/// The stage of work whose next step is PLN's correction.
pub(super) const STAGE: &str = "correcting";
/// Usable spec corrections one work gets before its next check-in stops for the
/// person. Counted in `Plan::respecs`, saved in the run's delivery record, so a
/// restart keeps it.
pub(super) const LIMIT: usize = 3;

impl Sprint<'_> {
    /// PLN's model: its seat on this work, or the project's own where the
    /// work has none (a unit, DEV's mini-sprint).
    async fn corrector(&self) -> Result<(Lead, Option<Policy>)> {
        let (primary, fallback) = if let Some(planner) = &self.plan.planner {
            (planner.clone(), self.plan.planner_fallback.clone())
        } else {
            let mut tx = self.app.db.begin().await?;
            let seat = models::seat(&mut tx, self.project, self.login, "PLN", "big").await?;
            let (lead, _, fallback) = models::select(
                self.app,
                &mut tx,
                self.project,
                self.login,
                "PLN",
                None,
                Some(&seat),
            )
            .await
            .map_err(|e| anyhow::anyhow!("{}", e.1))?;
            (lead, fallback)
        };
        let policy = fallback.map(|fallback| Policy {
            primary: primary.clone(),
            fallback,
        });
        Ok((primary, policy))
    }

    /// PLN corrects the spec after round `attempt`, or hands it to the person.
    pub(super) async fn respec_step(
        &mut self,
        job: &mut Job,
        attempt: usize,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        if !self.plan.may_respec(attempt) {
            return self.ask_person(attempt, None).await;
        }
        let candidate = self.saved_candidate(attempt).await?;
        let seen = self.plan.counted(attempt);
        let Ok((primary, policy)) = self.corrector().await else {
            return self.ask_person(attempt, None).await;
        };
        let (lead, reason) = self.route(job, "PLN", None, &primary, policy).await?;
        select(self, job, "review", lead).await?;
        self.save(
            STAGE,
            &format!("PLN is correcting the spec after round {seen} of review"),
            None,
        )
        .await?;
        let round = &self.plan.rounds[attempt];
        let history: Vec<_> = self
            .plan
            .rounds
            .iter()
            .map(|r| json!({"tree":r.tree,"assessment":r.assessment,"check":r.check,"used":r.verified}))
            .collect();
        job.prompt = format!(
            r#"Subfloor. Role PLN. Spec correction.
{guidance}
{yolo}{communication}
{bounds}
The work is still being sent back after {seen} rounds. {returned} That many rounds usually mean the spec is the problem: it asks for something unclear, contradictory, out of reach or beside the point. Inspect candidate/, changes.patch and the review history, find what keeps sending it back and correct the spec so that DEV can finish. Settle what is unclear, change or drop what does not hold, and keep what the person asked for. If repairs are clearing real defects, keep the requirements intact. The round number alone never justifies relaxing them. DEV goes on from the current candidate with your spec, and REV judges against it.
{unit}Agreed requirements: {scope}
Review history: {history}
Host dev evidence: {evidence}
Mark it with sc spec correct "WHAT CHANGED AND WHY" --file PATH, where the file is the whole corrected spec in Markdown. Both are shared with the project: only behavior, requirements and test guidance, no private requests, secrets, paths to the person’s files, chat or logs. Only when no spec can help, because a person has to decide or supply something, mark sc spec ask "WHAT IS NEEDED" instead."#,
            guidance = crate::roles::planner(),
            yolo = self.plan.yolo_guidance(),
            communication = self.communication(),
            bounds = bounds(job),
            returned = if self.plan.fell_through(attempt) {
                "REV approved this candidate, but it failed when used. In the review history, used is the live check after approval."
            } else {
                "REV requested changes on this candidate."
            },
            unit = if self.plan.part.is_some() {
                "This is one unit of a sprint: correct what concerns this unit and leave the rest of the spec as it is.\n"
            } else {
                ""
            },
            scope = self.scope(job).await?,
            history = crate::full::lean(job.full.as_ref(), json!(history)),
            evidence = self.evidence(job, round),
        );
        self.begin(job, "PLN", None, "respec", attempt, reason.as_deref())
            .await?;
        let turn = marked::Turn {
            seat: "PLN",
            usage: "plan",
            candidate: &candidate,
            repair: None,
            round: Some(attempt),
            reason: reason.as_deref(),
            accept: None,
            beside: Default::default(),
        };
        let done = self.marked(job, &turn, Correction::Open, stop).await?;
        let (spec, changes) = match done.map(|(_, mark, _)| mark) {
            Some(Correction::Made { spec, changes }) => (spec, changes),
            Some(Correction::Asked(need)) => return self.ask_person(attempt, Some(need)).await,
            _ => return self.ask_person(attempt, None).await,
        };
        let objections = self.plan.open_points(attempt);
        self.plan.correct(attempt + 1, spec, changes);
        self.plan
            .escalations
            .push(Escalation::corrected(attempt + 1, objections));
        self.plan.continued_after = seen;
        self.save(
            "resuming",
            &format!("PLN corrected the spec after round {seen} of review"),
            None,
        )
        .await
    }

    /// What corrections DEV, REV and PLN are told of: this work's own, and
    /// for a unit those the sprint's other units led to.
    pub(super) async fn corrections(&self) -> Result<Option<Value>> {
        let own = self.plan.respecs.iter();
        let mut made: Vec<_> = own
            .map(|r| json!({"after_round":r.round,"changes":r.changes,"in_spec":true}))
            .collect();
        if self.plan.part.is_some() {
            made.extend(
                sibling_changes(&self.app.db, self.id)
                    .await?
                    .into_iter()
                    .map(|(unit, changes)| json!({"unit":unit,"changes":changes})),
            );
        }
        Ok((!made.is_empty()).then(|| {
            json!({"note":"PLN corrected the spec while it was built. Where the spec, the assignment or an older finding says otherwise, the correction counts.",
                "made":made})
        }))
    }
}

/// The corrections of the units of the sprint this run is, or is a unit of,
/// without its own.
pub(super) async fn sibling_changes(
    db: impl sqlx::PgExecutor<'_>,
    run: Uuid,
) -> sqlx::Result<Vec<(i32, String)>> {
    sqlx::query_as(
        "SELECT i.unit,x.item->>'changes' FROM runs me
         JOIN work_items i ON i.run_id=coalesce(me.sprint_run,me.id)
         JOIN runs u ON u.id=i.unit_run AND u.id<>me.id
         CROSS JOIN LATERAL jsonb_array_elements(coalesce(u.delivery->'respecs','[]')) WITH ORDINALITY x(item,n)
         WHERE me.id=$1 ORDER BY i.unit,x.n",
    )
    .bind(run)
    .fetch_all(db)
    .await
}

impl Plan {
    /// Whether PLN may correct the spec under YOLO for round `attempt`: YOLO
    /// work whose checks are not red only on GitHub, with fewer than `LIMIT`
    /// usable corrections made so far. Work without YOLO already asks.
    pub(super) fn may_respec(&self, attempt: usize) -> bool {
        self.yolo
            && self.maintenance_base.is_none()
            && !self.red(attempt)
            && self.respecs.len() < LIMIT
    }

    fn correct(&mut self, round: usize, spec: String, changes: String) {
        if let Some(plan) = &mut self.plan {
            plan.replace_spec(spec.clone());
        }
        self.respecs.push(Respec {
            round,
            spec,
            changes: changes.trim().into(),
        });
    }

    /// The joined sprint takes over what its units' reviews corrected, so its
    /// own review and the published spec have it.
    pub(super) fn take_corrections(&mut self, made: &[(i32, String)]) {
        let (false, Some(plan)) = (made.is_empty(), &mut self.plan) else {
            return;
        };
        let lines: String = made
            .iter()
            .map(|(unit, changes)| format!("- Unit {unit}: {changes}\n"))
            .collect();
        plan.replace_spec(format!(
            "{}\n\n## Corrected while it was built\n\nWhere the text above says otherwise, this counts.\n\n{lines}",
            plan.spec().trim_end()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(verdict: &str) -> Value {
        json!({
            "developer":{"provider":"codex","model":null,"effort":null},
            "base":"b","tree":"t","has_patch":true,"binary_omitted":false,
            "check":"passed","verification":"ok",
            "verdict":verdict,"evidence":"e","gaps":"Still open.",
            "findings":[{"severity":"medium","title":"Open point","body":"Still open."}]
        })
    }

    fn plan(extra: Value) -> Plan {
        let mut base = json!({
            "stage":"review","reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","rounds":(0..17).map(|_| round("changes_requested")).collect::<Vec<_>>(),
            "legacy":false,"repairs":1
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    fn corrections(n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| json!({"round":8 + 3 * i,"spec":format!("# Spec {i}"),"changes":"c"}))
            .collect()
    }

    #[test]
    fn respec_limit_allows_three_corrections_and_counts_saved_ones_after_restart() {
        for made in 0..LIMIT {
            let p = plan(json!({"yolo":true,"respecs":corrections(made),"continued_after":14}));
            assert!(p.may_respec(16), "{made} corrections made still allows one");
        }
        let three = plan(json!({"yolo":true,"respecs":corrections(LIMIT),"continued_after":14}));
        assert_eq!(three.respecs.len(), 3);
        assert!(!three.may_respec(16));
        // Reloaded from its saved delivery record, as after a server restart.
        let saved = serde_json::to_value(&three).unwrap();
        let reloaded: Plan = serde_json::from_value(saved).unwrap();
        assert_eq!(reloaded.respecs.len(), 3);
        assert!(!reloaded.may_respec(16));
        // Earlier rounds of the same work are past correcting too.
        assert!(!reloaded.may_respec(14));
    }

    #[test]
    fn respec_never_for_non_yolo_maintenance_or_github_only_red() {
        for yolo in [false, true] {
            for made in [0, LIMIT] {
                let p = plan(json!({"yolo":yolo,"respecs":corrections(made)}));
                assert_eq!(p.may_respec(16), yolo && made < LIMIT);
            }
        }
        let maintenance = plan(json!({
            "yolo":true,"maintenance_base":"b0","respecs":corrections(0)
        }));
        assert!(!maintenance.may_respec(16));
        // REV approved and only GitHub checks fail: asked, not corrected.
        let mut red_round = round("approved");
        red_round["ci"] = json!({"failing":["Tests"]});
        let red = plan(json!({"yolo":true,"rounds":[red_round]}));
        assert!(red.red(0) && !red.may_respec(0));
    }
}
