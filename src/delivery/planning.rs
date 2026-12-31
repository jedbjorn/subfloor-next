//! PLN uses two independent read-only sessions, each a step of its own.
//! Publishing the second response is part of the final guarded transaction,
//! never a separate retryable step: a conclusion cut off before it runs again.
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
    /// What PLN wrote where the work had none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    criteria: String,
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
    /// What of the Roadmap card this did not deliver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) left: Option<String>,
    /// The published records. A mini-sprint from before 0110 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spec_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    doc_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Narrative {
    tree: String,
    summary: String,
    #[serde(default)]
    docs: String,
    #[serde(default)]
    left: Option<String>,
    /// What PLN settles of the open flags it was shown (`flags`).
    #[serde(default)]
    flags: Value,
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
        // A mini-sprint's spec is what it was started with.
        let agreed: String;
        let spec = if let Some(corrected) = plan.respecs.last() {
            &corrected.spec
        } else if plan.agreed {
            agreed = sqlx::query_scalar("SELECT prompt FROM runs WHERE id=$1")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
            &agreed
        } else {
            plan.spec().context("Missing approved spec")?
        };
        let ids = planner_records::conclude(tx, id, spec, &self.narrative.docs).await?;
        flags::settle(tx, id, &self.narrative.flags).await?;
        Ok(Conclusion {
            planner: self.planner,
            route_reason: self.route_reason,
            summary: self.narrative.summary,
            left: self.narrative.left.as_deref().and_then(card::left),
            spec_id: serde_json::from_value(ids["spec_id"].clone())?,
            doc_id: serde_json::from_value(ids["doc_id"].clone())?,
        })
    }
}

/// Reviews in a typical reviewed run. Estimates and the preview assume it.
pub(crate) const TYPICAL_REVIEW_ROUNDS: u8 = 4;

impl Plan {
    pub(crate) fn developer_guidance(
        &self,
        verify: &str,
        files: Option<&crate::full::Files>,
    ) -> String {
        let lean = |value| crate::full::lean(files, value);
        format!(
            "Host verification command: {}\nLive drive scenario: {}\nPLN spec: {}\n{}",
            json!(verify),
            json!(self.live_drive),
            lean(json!({"spec":self.spec()}))["spec"],
            self.part.as_ref().map_or_else(String::new, |part| format!(
                "Sprint unit: {}\n",
                lean(part.describe())
            ))
        )
    }
    pub(super) fn spec(&self) -> Option<&str> {
        let corrected = self.respecs.last().map(|r| r.spec.as_str());
        corrected.or_else(|| self.plan.as_ref().map(Specification::spec))
    }
}

impl Specification {
    pub(super) fn feasible(&self) -> bool {
        self.decision.feasible
    }

    pub(super) fn spec(&self) -> &str {
        &self.decision.spec
    }

    pub(super) fn replace_spec(&mut self, spec: String) {
        self.decision.spec = spec;
    }

    /// The checkout PLN inspected.
    pub(super) fn tree(&self) -> &str {
        &self.decision.tree
    }
}

impl Sprint<'_> {
    pub(super) async fn planner(&self, job: &mut Job) -> Result<(Lead, Option<String>)> {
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
        select(self, job, "review", lead.clone()).await?;
        Ok((lead, reason))
    }

    /// Whether neither the assignment nor its card says how to tell it works.
    async fn no_criteria(&self) -> Result<bool> {
        Ok(!self.request.contains("\n\nAcceptance criteria\n")
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM runs r JOIN features f ON f.id=r.feature_id
                 WHERE r.id=$1 AND btrim(f.criteria)<>'')",
            )
            .bind(self.id)
            .fetch_one(&self.app.db)
            .await?)
    }

    /// PLN checks the scope and the test environment and writes the spec.
    pub(super) async fn plan_step(
        &mut self,
        job: &mut Job,
        post_plan: Option<&Value>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        let probe = self
            .probe
            .take()
            .context("The dev target was not inspected.")?;
        current(self.app, self.id).await?;
        self.begin_linked(job).await?;
        let initial = runner::planned_checkout(job).await?;
        let split = self.can_split(&initial).await?;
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
        let unproven = self.no_criteria().await?;
        let criteria = if unproven {
            "Nobody has written acceptance criteria yet. Write them in criteria as a short Markdown list: what a person can see working when this is done. They become part of the spec and are saved on the Roadmap card.\n"
        } else {
            ""
        };
        let mut work = json!({"round":round, "automatic_repair":self.plan.repairs > 0,
            "typical_review_rounds":TYPICAL_REVIEW_ROUNDS, "on_approval":"PLN conclusion"});
        if let Some(history) = post_plan.and_then(crate::progress::planning_history) {
            work["comparable_runs"] = history;
        }
        job.prompt = format!(
            r#"Subfloor. Role PLN. Planning.
{guidance}
{yolo}{communication}
{bounds}
Inspect candidate/ at base {base} and the dev readiness below. Promise no proof it cannot give. The spec is shared with the project and frozen on success: start it with a concise descriptive Markdown heading and write only project-safe behavior, requirements and test guidance. Omit private requests, secrets, paths to operator files, chat and raw logs. Private considerations and next steps go in reason.
{linked}Agreed requirements: {scope}
Dev readiness: {setup}
After planning: {work}
While automatic repair is on, each REV request for changes repeats the round. There is no fixed number of rounds: a typical run takes about typical_review_rounds, so judge how many this scope needs. comparable_runs, if given, is the seconds earlier runs took from DEV through conclusion: private context for your own estimate.
{units}{criteria}Return one JSON object. Copy the tree. Always fill reason; when feasible is false it gives the blocker and a useful next step. When you have the evidence, add estimate_minutes [low,high]: positive whole wall-clock MINUTES of AI agent execution after this plan, including plausible repair and conclusion, without queue waits, human schedules or manual deployment.
{{"tree":"{tree}","feasible":true,"spec":"…","reason":"…"{field}}}"#,
            field = if unproven { r#","criteria":"…""# } else { "" },
            guidance = concat!(
                include_str!("planner.md"),
                "\n",
                include_str!("../design.md")
            ),
            yolo = self.plan.yolo_guidance(),
            communication = self.communication(),
            units = self.plan.planning_units(split),
            linked = self.plan.linked_note(),
            bounds = bounds(job),
            base = initial.base,
            tree = initial.tree,
            scope = self.scope(job).await?
        );
        let role = Phase::Review {
            candidate: &initial,
            repair: None,
            receipt: None,
            proofs: None,
        };
        self.begin(job, "PLN", None, "plan", 0, route_reason.as_deref())
            .await?;
        let mut result = jobs::dispatch(self.app, self.id, self.login, job, role, stop).await?;
        self.keep_liberties(&mut result.answer).await?;
        self.record(job, "plan", &result, route_reason.as_deref())
            .await?;
        runner::confirm_delivery(job, &initial).await?;
        let mut decision=decode::<Feasibility>(&result.answer)
            .filter(|f| f.tree==initial.tree && valid(&f.reason) && (!f.feasible || valid(&f.spec)) && !f.spec.contains('\0'))
            .context("PLN did not supply a valid feasibility decision for this checkout. No implementation started.")?;
        decision.criteria = if unproven && decision.feasible && valid(&decision.criteria) {
            decision.criteria.trim().to_owned()
        } else {
            String::new()
        };
        if !decision.criteria.is_empty() {
            decision.spec = format!(
                "{}\n\n## Acceptance criteria\n\n{}\n",
                decision.spec.trim_end(),
                decision.criteria
            );
            planner_records::criteria(self.app, self.id, &decision.criteria).await?;
        }
        if decision.feasible {
            self.plan.units = std::mem::take(&mut decision.units)
                .schedule(&result.answer, self.plan.max_units)?;
            self.plan.parallel = split && self.plan.units.iter().filter(|u| u.builds()).count() > 1;
        }
        self.plan.plan = Some(Specification {
            planner,
            route_reason,
            decision,
        });
        if self.plan.plan.as_ref().is_some_and(|s| !s.feasible()) {
            self.finish(
                job,
                &initial,
                "blocked",
                "blocked",
                "PLN found a feasibility blocker. Review the plan before starting DEV.",
                None,
            )
            .await
        } else {
            self.save("development", "PLN prepared the spec. Preparing DEV.", None)
                .await
        }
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
        let merged = self.merged_note().await?;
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
        job.prompt = self
            .conclusion_prompt(
                job,
                candidate,
                &format!(
                    "REV has approved this exact candidate. Inspect candidate/ and changes.patch for the result from base {}.{merged} {}",
                    candidate.base,
                    round.proof_guide(job)
                ),
                if self.plan.multi() {
                    "Judge the integrated work against the whole assignment. An investigation report is a private observation: verify it in the checkout and never copy it into shared project material.\n"
                } else {
                    ""
                },
                &format!(
                    "Review history: {}\nHost dev evidence: {}{}",
                    crate::full::lean(job.full.as_ref(), json!(history)),
                    self.evidence(job, round),
                    self.verified_note()
                ),
            )
            .await?;
        let last = self.plan.rounds.len() - 1;
        self.begin(job, "PLN", None, "conclude", last, route_reason.as_deref())
            .await?;
        let round = &self.plan.rounds[last];
        let phase = self.independent(candidate, None, round, None);
        let mut result = jobs::dispatch(self.app, self.id, self.login, job, phase, stop).await?;
        self.keep_liberties(&mut result.answer).await?;
        self.record(job, "conclusion", &result, route_reason.as_deref())
            .await?;
        self.publish_conclusion(
            job,
            candidate,
            &result.answer,
            planner,
            route_reason,
            if self.plan.agreed {
                "REV approved. PLN concluded the mini-sprint and saved the spec and documentation."
            } else {
                "REV approved. PLN concluded the sprint and saved the spec and documentation."
            },
        )
        .await
    }

    pub(super) async fn conclusion_prompt(
        &self,
        job: &Job,
        candidate: &Outcome,
        source: &str,
        unit_guidance: &str,
        evidence: &str,
    ) -> Result<String> {
        let (card, left) = if self.plan.feature_label.is_some() {
            (
                "If this leaves part of the Roadmap card undelivered, say what in left, one line for the shared card; otherwise leave it empty.\n",
                r#","left":"""#,
            )
        } else {
            ("", "")
        };
        let (flags, settled) = flags::to_settle(self.app, self.id).await?;
        let of = if self.plan.agreed {
            " of a mini-sprint. Its size is small: keep the guide as short as the change"
        } else {
            ""
        };
        Ok(format!(
            r#"Subfloor. Role PLN. Conclusion{of}.
{guidance}
{yolo}{communication}
{bounds}
{source}
Write the operator narrative as plain text in summary, and the standalone Markdown guide in docs, beginning with a concise descriptive heading and covering behavior changed by accepted steering. The host freezes the governing spec alongside it.
{unit_guidance}Agreed requirements: {scope}
{evidence}
{card}{flags}Return one JSON object for the exact tree.
{{"tree":"{tree}","summary":"…","docs":"…"{left}{settled}}}"#,
            guidance = include_str!("conclusion.md"),
            yolo = self.plan.yolo_guidance(),
            communication = self.communication(),
            bounds = bounds(job),
            tree = candidate.tree,
            scope = self.scope(job).await?,
        ))
    }

    /// Check what PLN returned for this tree and publish it with the ending.
    pub(super) async fn publish_conclusion(
        &mut self,
        job: &Job,
        candidate: &Outcome,
        answer: &str,
        planner: Lead,
        route_reason: Option<String>,
        message: &str,
    ) -> Result<()> {
        let narrative=decode::<Narrative>(answer)
            .filter(|n|n.tree==candidate.tree && valid(&n.summary) && valid(&n.docs))
            .context("PLN did not supply a valid conclusion and documentation for the approved candidate. Nothing published.")?;
        self.finish(
            job,
            candidate,
            "concluded",
            "verified",
            message,
            Some(Publication {
                planner,
                route_reason,
                narrative,
            }),
        )
        .await
    }
}
