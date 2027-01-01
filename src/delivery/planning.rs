//! PLN uses two independent read-only sessions, each a step of its own.
//! Publishing the second response is part of the final guarded transaction,
//! never a separate retryable step: a conclusion cut off before it runs again.
use super::*;
mod closing;
mod draft;
pub(super) use closing::Closing;
use draft::Draft;

#[derive(Serialize, Deserialize)]
pub(super) struct Specification {
    planner: Lead,
    route_reason: Option<String>,
    #[serde(flatten)]
    decision: Feasibility,
}

#[derive(Serialize, Deserialize)]
struct Feasibility {
    tree: String,
    feasible: bool,
    #[serde(default)]
    spec: String,
    reason: String,
    /// What PLN wrote where the work had none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    criteria: String,
    /// A rough timing hint: never a condition for DEV to start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    estimate_minutes: Option<[u32; 2]>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Conclusion {
    /// Who wrote it. None: a mini-sprint, which ends without a turn of PLN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) planner: Option<Lead>,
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

pub(super) struct Publication {
    planner: Option<Lead>,
    route_reason: Option<String>,
    closing: Closing,
}

impl Publication {
    /// What a mini-sprint ends with: DEV's account, what REV said of the card
    /// and the flags its merge closes.
    pub(super) fn of_mini(
        summary: String,
        left: Option<String>,
        flags: Vec<flags::Settled>,
    ) -> Self {
        Self {
            planner: None,
            route_reason: None,
            closing: Closing::of_mini(summary, left, flags),
        }
    }

    pub(super) async fn publish(
        mut self,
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
        let ids = planner_records::conclude(tx, id, spec, &self.closing.guide).await?;
        let left = flags::settle(tx, id, &self.closing.flags).await?;
        if !left.is_empty() {
            let line = format!("Not changed: {}.", crate::receipt::refused(&left));
            crate::receipt::later(&mut **tx, id, Some("PLN"), &line).await;
            self.closing.summary += &format!("\n\n{line}");
        }
        Ok(Conclusion {
            planner: self.planner,
            route_reason: self.route_reason,
            summary: self.closing.summary,
            left: self.closing.left.as_deref().and_then(card::left),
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

    /// Whether the card, if there is one, does not say how to tell it works.
    async fn no_criteria(&self) -> Result<bool> {
        Ok(!sqlx::query_scalar::<_, bool>(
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
        let (_, route_reason) = self.planner(job).await?;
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
            "If the assignment has no acceptance criteria either, write them with sc plan criteria as a short Markdown list: what a person can see working when this is done. They become part of the spec and are saved on the Roadmap card.\n"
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
Inspect candidate/ at base {base} and the dev readiness below. Promise no proof it cannot give. The spec is shared with the project and frozen on success: start it with a concise descriptive Markdown heading and write only project-safe behavior, requirements and test guidance. Omit private requests, secrets, paths to operator files, chat and raw logs. Private considerations and next steps go with sc plan ready.
{linked}Agreed requirements: {scope}
Dev readiness: {setup}
After planning: {work}
While automatic repair is on, each REV request for changes repeats the round. There is no fixed number of rounds: a typical run takes about typical_review_rounds, so judge how many this scope needs. comparable_runs, if given, is the seconds earlier runs took from DEV through conclusion: private context for your own estimate.
{units}{criteria}Mark the plan with sc: sc plan spec --file PATH, then sc plan ready, or sc plan blocked "THE BLOCKER AND A USEFUL NEXT STEP". When you have the evidence, add sc plan estimate LOW HIGH: positive whole wall-clock MINUTES of AI agent execution after this plan, including plausible repair and conclusion, without queue waits, human schedules or manual deployment. sc plan help has the rest. Then end your turn with a few plain sentences for people."#,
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
            scope = self.scope(job).await?
        );
        self.begin(job, "PLN", None, "plan", 0, route_reason.as_deref())
            .await?;
        let turn = marked::Turn {
            seat: "PLN",
            usage: "plan",
            candidate: &initial,
            repair: None,
            round: None,
            reason: route_reason.as_deref(),
            accept: Some(|draft: &Draft| !draft.spec.is_empty()),
            beside: Default::default(),
        };
        let draft = Draft::new(self.plan.max_units);
        let Some((_, mut draft, planner)) = self.marked(job, &turn, draft, stop).await? else {
            return Ok(());
        };
        runner::confirm_delivery(job, &initial).await?;
        if draft.feasible.is_none() {
            // The person took the spec as it is: one DEV turn.
            draft.feasible = Some(true);
            draft.reason = "You accepted the plan as it was.".into();
            draft.units.clear();
        }
        let feasible = draft.feasible == Some(true);
        if !feasible || !unproven {
            draft.criteria.clear();
        }
        if !draft.criteria.is_empty() {
            draft.spec = format!(
                "{}\n\n## Acceptance criteria\n\n{}\n",
                draft.spec.trim_end(),
                draft.criteria
            );
            planner_records::criteria(self.app, self.id, &draft.criteria).await?;
        }
        if feasible {
            self.plan.units = units::numbered(&draft.units)
                .and_then(|tasks| units::schedule(&tasks, self.plan.max_units))
                .map_err(anyhow::Error::msg)?;
            self.plan.parallel = split && self.plan.units.iter().filter(|u| u.builds()).count() > 1;
        }
        let decision = Feasibility {
            tree: initial.tree.clone(),
            feasible,
            spec: draft.spec,
            reason: draft.reason,
            criteria: draft.criteria,
            estimate_minutes: draft.estimate,
        };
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
        let line = format!("{}. Preparing PLN closeout.", self.plan.approval());
        self.save("concluding", &line, None).await?;
        let (_, route_reason) = self.planner(job).await?;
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
        let closing = self
            .conclusion_prompt(
                job,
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
        self.publish_conclusion(
            job,
            candidate,
            Some(last),
            closing,
            route_reason,
            stop,
            "PLN concluded the sprint and saved the spec and documentation.",
        )
        .await
    }

    pub(super) async fn conclusion_prompt(
        &self,
        job: &mut Job,
        source: &str,
        unit_guidance: &str,
        evidence: &str,
    ) -> Result<Closing> {
        let card = self
            .card_note(
                "Say so: sc conclude built, or sc conclude left with one line for the shared card.",
            )
            .await?;
        let speaks = card.is_some();
        let card = card.unwrap_or_default();
        let (flags, open) = flags::to_settle(self.app, self.id).await?;
        job.prompt = format!(
            r#"Subfloor. Role PLN. Conclusion.
{guidance}
{yolo}{communication}
{bounds}
{source}
Write the operator narrative as plain text, and a standalone Markdown guide that begins with a concise descriptive heading and covers behavior changed by accepted steering. Mark them with sc conclude summary "TEXT" and sc conclude guide --file PATH. The host freezes the governing spec alongside the guide.
{unit_guidance}Agreed requirements: {scope}
{evidence}
{card}{flags}sc conclude help lists the commands. Then end your turn with a sentence for people."#,
            guidance = include_str!("conclusion.md"),
            yolo = self.plan.yolo_guidance(),
            communication = self.communication(),
            bounds = bounds(job),
            scope = self.scope(job).await?,
        );
        Ok(Closing::new(speaks, open))
    }

    /// Run PLN's conclusion and publish what it marked with the ending. It
    /// may wait for the person instead.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn publish_conclusion(
        &mut self,
        job: &mut Job,
        candidate: &Outcome,
        round: Option<usize>,
        closing: Closing,
        route_reason: Option<String>,
        stop: &mut watch::Receiver<bool>,
        message: &str,
    ) -> Result<()> {
        let turn = marked::Turn {
            seat: "PLN",
            usage: "conclusion",
            candidate,
            repair: None,
            round,
            reason: route_reason.as_deref(),
            accept: Some(Closing::acceptable),
            beside: Default::default(),
        };
        let Some((_, closing, planner)) = self.marked(job, &turn, closing, stop).await? else {
            return Ok(());
        };
        let message = match round {
            Some(_) => format!("{}. {message}", self.plan.approval()),
            None => message.to_owned(),
        };
        self.finish(
            job,
            candidate,
            "concluded",
            "verified",
            &message,
            Some(Publication {
                planner: Some(planner),
                route_reason,
                closing: closing.accepted(),
            }),
        )
        .await
    }
}
