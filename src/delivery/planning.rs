//! PLN uses two independent read-only sessions. Publishing the second response
//! is part of the final guarded transaction, never a separate retryable step.
use super::*;

#[derive(Serialize, Deserialize)]
pub(super) struct Specification {
    planner: Lead,
    route_reason: Option<String>,
    #[serde(flatten)]
    decision: Feasibility,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Feasibility {
    tree: String,
    feasible: bool,
    #[serde(default)]
    spec: String,
    reason: String,
    #[serde(default, skip_serializing)]
    units: units::Proposal,
    #[serde(
        default,
        deserialize_with = "estimate",
        skip_serializing_if = "Option::is_none"
    )]
    estimate_minutes: Option<[u32; 2]>,
}

// A rough timing hint is never a condition for dispatch or an authority
// to extend the assignment budget.
fn estimate<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<[u32; 2]>, D::Error> {
    let value = Value::deserialize(d)?;
    Ok(serde_json::from_value::<[u32; 2]>(value)
        .ok()
        .filter(|[low, high]| *low > 0 && low <= high && *high <= 1440))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Conclusion {
    planner: Lead,
    route_reason: Option<String>,
    summary: String,
    spec_id: Uuid,
    doc_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Narrative {
    tree: String,
    summary: String,
    docs: String,
}
pub(super) struct Publication {
    planner: Lead,
    route_reason: Option<String>,
    narrative: Narrative,
}

impl Publication {
    pub(super) async fn publish(
        self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        plan: &Plan,
    ) -> Result<Conclusion> {
        let spec = &plan
            .plan
            .as_ref()
            .context("Missing approved spec")?
            .decision
            .spec;
        let ids = planner_records::conclude(tx, id, spec, &self.narrative.docs).await?;
        Ok(Conclusion {
            planner: self.planner,
            route_reason: self.route_reason,
            summary: self.narrative.summary,
            spec_id: serde_json::from_value(ids["spec_id"].clone())?,
            doc_id: serde_json::from_value(ids["doc_id"].clone())?,
        })
    }
}

/// Reviews in a typical reviewed run. Estimates and the preview assume it.
pub(crate) const TYPICAL_REVIEW_ROUNDS: u8 = 4;

impl Plan {
    pub(crate) fn developer_guidance(&self, verify: &str) -> String {
        format!(
            "Host verification command: {}\nLive drive scenario: {}\nPLN spec: {}\n",
            json!(verify),
            json!(self.live_drive),
            json!(self.spec())
        )
    }
    pub(super) fn spec(&self) -> Option<&str> {
        self.plan.as_ref().map(|plan| plan.decision.spec.as_str())
    }
}

impl Sprint<'_> {
    async fn planner(&self, job: &mut Job) -> Result<(Lead, Option<String>)> {
        let primary = self
            .plan
            .planner
            .as_ref()
            .context("Planner not authorized")?;
        let policy = self.plan.planner_fallback.clone().map(|fallback| Policy {
            primary: primary.clone(),
            fallback,
        });
        let (lead, reason) = self.route(job, "PLN", None, primary, policy).await?;
        select(self.app, job, "review", lead.clone()).await?;
        Ok((lead, reason))
    }

    pub(crate) fn stopped(&self) -> bool {
        self.plan
            .plan
            .as_ref()
            .is_some_and(|s| !s.decision.feasible)
    }

    pub(crate) async fn preflight(
        &mut self,
        job: &mut Job,
        stop: &mut watch::Receiver<bool>,
        post_plan: Option<&Value>,
    ) -> Result<Option<Outcome>> {
        ensure!(
            self.plan.decision_ids.is_some(),
            "This assignment has no saved decisions. Check the current plan and launch again."
        );
        current(self.app, self.id).await?;
        if self.plan.planner.is_none()
            && self.plan.live_drive.is_none()
            && self.plan.maintenance_base.is_none()
        {
            return Ok(None);
        }
        let machine = sqlx::query_as::<_, runner::dev::Machine>(
            "SELECT m.* FROM dev_machines m JOIN runs r ON r.machine_id=m.id WHERE r.id=$1",
        )
        .bind(self.id)
        .fetch_one(&self.app.db)
        .await?;
        let probe = machine.inspect(&self.app.cfg.state).await;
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
        // A delivery resumed after an escalation keeps its plan and candidate.
        if self.plan.resume_after().is_some() {
            return Ok(None);
        }
        // So does one resuming a step after a limit, unless it stopped while
        // planning. Units continue from the checkout as it is now.
        if let Some(pause) = self.plan.continuing().filter(|p| p.at.step != "plan") {
            return Ok(if pause.at.step == "unit" {
                Some(runner::planned_checkout(job).await?)
            } else {
                None
            });
        }
        if let Some(base) = &self.plan.maintenance_base {
            current(self.app, self.id).await?;
            if let Some(source) = &self.plan.bot_pr {
                let verified = crate::maintenance::recheck(self.app, self.id)
                    .await?
                    .context("The PR could not be confirmed.")?;
                ensure!(
                    &verified.source == source && &source.base == base && job.remote.is_none(),
                    "The PR or local base changed. Sync GitHub and review the current source."
                );
                current(self.app, self.id).await?;
                return Ok(Some(verified.prepare(job).await?));
            }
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
        if self.plan.planner.is_none() {
            return Ok(None);
        }
        current(self.app, self.id).await?;
        let initial = runner::planned_checkout(job).await?;
        let (planner, route_reason) = self.planner(job).await?;
        self.save(
            "planning",
            "PLN is checking the scope and test environment",
            None,
        )
        .await?;
        let mut setup = json!({"target":self.target,"packs":job.packs,"inspection":probe,
            "command":job.verify,"live_drive":self.plan.live_drive});
        if let Some(binding) = &job.named_checks {
            setup["additional_isolated_checks"] = json!(binding.labels);
        }
        let mut round = vec!["DEV", "check"];
        if self.plan.live_drive.is_some() {
            round.push("Live drive");
        }
        round.push("REV");
        let mut work = json!({"round":round, "automatic_repair":self.plan.repairs > 0,
            "typical_review_rounds":TYPICAL_REVIEW_ROUNDS, "on_approval":"PLN conclusion"});
        if let Some(history) = post_plan.and_then(crate::progress::planning_history) {
            work["comparable_runs"] = history;
        }
        job.prompt = format!(
            r#"Subfloor. Role PLN. Planning.
{guidance}
{communication}
{bounds}
Inspect candidate/ at base {base} and the current dev readiness observation. Consider the actual verification command and any requested interaction. Do not promise unavailable proof. Your implementation spec is shared with the project and frozen on success. Start the spec with a concise descriptive Markdown heading. Write only project-safe behavior, requirements and test guidance in spec. Omit private requests, secrets, paths to operator files, chat and raw logs. Keep private considerations and next steps in reason.
Agreed requirements: {scope}
Dev readiness: {setup}
After planning: {work}
While automatic repair is on, each REV request for changes repeats the round. There is no fixed number of rounds; a typical run takes about typical_review_rounds reviews, so estimate for that. Judge likely work for this scope. Any comparable range measures prior successes from DEV through conclusion in seconds. Use it as private context and make your own estimate.
{units}Return one JSON object within 32 KiB. Copy the tree. Choose feasible true or false. Give reasons and a useful next step for any blocker. When justified, add estimate_minutes [low,high] in positive whole wall-clock MINUTES of remaining AI agent execution. Exclude planning already spent, queue waits, human schedules and manual deployment. Omit the estimate when uncertain.
{{"tree":"{tree}","feasible":true,"spec":"…","reason":"…"}}"#,
            guidance = include_str!("planner.md"),
            communication = self.communication(),
            units = self.plan.planning_units(),
            bounds = READ_ONLY,
            base = initial.base,
            tree = initial.tree,
            scope = self.scope().await?
        );
        let role = Phase::Review {
            candidate: &initial,
            repair: None,
            proofs: None,
        };
        self.begin(job, "PLN", None, "plan", 0).await?;
        let result = jobs::dispatch(self.app, self.id, self.login, job, role, stop).await?;
        self.record(job, "plan", &result, route_reason.as_deref())
            .await?;
        runner::confirm_delivery(job, &initial).await?;
        let mut decision=decode::<Feasibility>(&result.answer,32768)
            .filter(|f| f.tree==initial.tree && valid(&f.reason) && (!f.feasible || valid(&f.spec)) && !f.spec.contains('\0'))
            .context("PLN did not supply a valid feasibility decision for this checkout. No implementation started.")?;
        if decision.feasible {
            self.plan.units = std::mem::take(&mut decision.units)
                .schedule(&result.answer, self.plan.max_units)?;
        }
        self.plan.plan = Some(Specification {
            planner,
            route_reason,
            decision,
        });
        if self.stopped() {
            self.finish(
                job,
                &initial,
                "blocked",
                "blocked",
                "PLN found a feasibility blocker. Review the plan before starting DEV.",
                None,
            )
            .await?;
        } else {
            self.save("development", "PLN prepared the spec. Preparing DEV.", None)
                .await?;
        }
        Ok(Some(initial))
    }

    pub(super) async fn conclude(
        &mut self,
        job: &mut Job,
        candidate: &Outcome,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        self.save("concluding", "REV approved. Preparing PLN closeout.", None)
            .await?;
        let (planner, route_reason) = self.planner(job).await?;
        let round = self.plan.rounds.last().context("Missing approved round")?;
        let history: Vec<_> = self
            .plan
            .rounds
            .iter()
            .map(|r| {
                json!({
                    "tree":r.tree,"assessment":r.assessment,"check":r.check,"flags":r.flags
                })
            })
            .collect();
        job.prompt = format!(
            r#"Subfloor. Role PLN. Conclusion.
{guidance}
{communication}
{bounds}
REV has approved this exact candidate. Inspect candidate/ and changes.patch for the result from base {base}. {proofs}
Write the operator narrative for the printable HTML report as plain text in summary. Author a standalone, project-safe Markdown guide in docs beginning with a concise descriptive heading, including any meaningful behavior changes resulting from accepted steering. The host will freeze the exact governing spec alongside the guide.
{unit_guidance}Agreed requirements: {scope}
Review history: {history}
Host dev evidence: {evidence}
Return one JSON object within 32 KiB for the exact tree.
{{"tree":"{tree}","summary":"…","docs":"…"}}"#,
            unit_guidance = if self.plan.multi() {
                "Judge the integrated work against the whole assignment. Treat any investigation report as a private observation to verify against the checkout. Never copy private reports into shared project material.\n"
            } else {
                ""
            },
            guidance = include_str!("conclusion.md"),
            communication = self.communication(),
            bounds = READ_ONLY,
            base = candidate.base,
            tree = candidate.tree,
            proofs = round.proof_guide(job),
            scope = self.scope().await?,
            history = json!(history),
            evidence = self.evidence(job, candidate, round)
        );
        let last = self.plan.rounds.len() - 1;
        self.begin(job, "PLN", None, "conclude", last).await?;
        let round = &self.plan.rounds[last];
        let phase = self.independent(candidate, None, round);
        let result = jobs::dispatch(self.app, self.id, self.login, job, phase, stop).await?;
        self.record(job, "conclusion", &result, route_reason.as_deref())
            .await?;
        let narrative=decode::<Narrative>(&result.answer,32768)
            .filter(|n|n.tree==candidate.tree && valid(&n.summary) && valid(&n.docs))
            .context("PLN did not supply a valid conclusion and documentation for the approved candidate. Nothing published.")?;
        self.finish(
            job,
            candidate,
            "concluded",
            "verified",
            "REV approved. PLN concluded the sprint and saved the spec and documentation.",
            Some(Publication {
                planner,
                route_reason,
                narrative,
            }),
        )
        .await
    }
}
