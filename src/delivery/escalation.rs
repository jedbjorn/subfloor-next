//! No number of review rounds ends a delivery on its own. After a stretch of
//! rounds without approval the host pauses the work, holding no model turn,
//! and asks the operator. Only the operator's answer moves it on.
use super::*;
use crate::{auth::Operator, changes::What};
use axum::extract::{Extension, Path, State};

/// Rounds per stretch before the operator is asked, unless saved otherwise.
pub(crate) const REVIEW_ROUNDS: u8 = 5;
/// From here the question says the spec is the likely problem and offers to
/// cancel and rewrite it.
pub(crate) const SPEC_ROUNDS: usize = 8;
const QUESTION_LIMIT: usize = 360;
/// Review rounds between check-ins after the operator says keep going.
pub(crate) const AGAIN_AFTER: usize = 3;

pub(crate) fn review_rounds() -> u8 {
    REVIEW_ROUNDS
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Escalation {
    /// The review round that ended without approval.
    pub(crate) round: usize,
    /// REV's outstanding objections, in a line or two.
    pub(crate) objections: String,
    /// Whether "Cancel and rewrite the spec" was offered.
    pub(crate) rewrite: bool,
    /// The step nobody marked (`marked`): review, plan or conclude.
    /// None is a check-in after review rounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<String>,
    /// Whether "Accept as it is" was offered for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) accept: bool,
    /// go, stop or rewrite, and for a step again, accept or stop, once the
    /// operator answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) choice: Option<String>,
    /// YOLO said go for the person, who was not asked (`yolo`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) auto: bool,
    /// PLN corrected the spec first (`respec`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) corrected: bool,
}

impl Escalation {
    /// One that waits for the person.
    pub(super) fn new(round: usize, objections: String) -> Self {
        Self {
            round,
            objections,
            rewrite: false,
            step: None,
            accept: false,
            choice: None,
            auto: false,
            corrected: false,
        }
    }

    /// One nobody was asked about, or that a person just settled.
    pub(super) fn gone(round: usize, objections: String, auto: bool) -> Self {
        Self {
            choice: Some("go".into()),
            auto,
            ..Self::new(round, objections)
        }
    }

    pub(super) fn corrected(round: usize, objections: String) -> Self {
        Self {
            corrected: true,
            ..Self::gone(round, objections, true)
        }
    }
}

/// The Check in question. It changes with how far the work has gone.
pub(crate) fn question(round: usize, objections: &str, rewrite: bool) -> String {
    asking(round, " REV still objects: ", objections, rewrite)
}

fn asking(round: usize, lead: &str, objections: &str, rewrite: bool) -> String {
    let opening = if round >= SPEC_ROUNDS {
        format!(
            "Round {round} of review ended without approval. This many rounds usually means the spec is the problem."
        )
    } else if round >= usize::from(REVIEW_ROUNDS) {
        format!(
            "Round {round} of review ended without approval. That is past the usual 3 or 4 rounds, so it may have stopped moving forward."
        )
    } else {
        format!("Round {round} of review ended without approval, the point you set for a check-in.")
    };
    let close = if rewrite {
        " Keep going, stop, or cancel and rewrite the spec?"
    } else {
        " Keep going or stop?"
    };
    let objections = objections.split_whitespace().collect::<Vec<_>>().join(" ");
    let room =
        QUESTION_LIMIT - opening.chars().count() - close.chars().count() - lead.chars().count() - 1;
    let mut text = opening;
    if !objections.is_empty() {
        text.push_str(lead);
        if objections.chars().count() > room {
            text.extend(objections.chars().take(room - 1));
            text.push('…');
        } else {
            text.push_str(&objections);
        }
        if !text.ends_with(['.', '…', '!', '?']) {
            text.push('.');
        }
    }
    text.push_str(close);
    text
}

/// The same check-in when REV approved and only checks on GitHub still fail.
fn checks_question(round: usize, failing: &str) -> String {
    let failing: String = failing.chars().take(200).collect();
    format!(
        "Round {round} was approved, but checks are still {failing}. Keep repairing, or stop and keep the approved result?"
    )
}

/// The same check-in when REV approved and it still fails in use.
fn verify_question(round: usize, failing: &str) -> String {
    let failing: String = failing.chars().take(200).collect();
    format!(
        "Round {round} was approved, but it still fails when it is used: {failing}. Nothing is merged. Keep repairing or stop?"
    )
}

impl Plan {
    /// The zero-based round to repair when the operator said keep going.
    pub(crate) fn resume_after(&self) -> Option<usize> {
        (self.stage == "resuming")
            .then(|| self.escalations.last())
            .flatten()
            // An older go is not about this round (`ci::reopen`).
            .filter(|e| e.choice.as_deref() == Some("go") && e.round == self.rounds.len())
            .map(|e| e.round - 1)
    }

    /// The person takes this step as far as it was marked.
    pub(super) fn takes(&self, at: Option<&limits::Step>) -> bool {
        self.escalations.last().zip(at).is_some_and(|(e, at)| {
            e.step.as_deref() == Some(&at.step)
                && e.choice.as_deref() == Some("accept")
                && e.round == self.rounds.len()
        })
    }

    /// The person took the last review as it is.
    pub(super) fn accepted(&self) -> bool {
        let last = self.rounds.last().and_then(|r| r.assessment.as_ref());
        last.is_some_and(|a| a.accepted)
    }

    /// Who approved the candidate, for a progress line.
    pub(super) fn approval(&self) -> &'static str {
        if self.accepted() {
            "You accepted the work"
        } else {
            "REV approved"
        }
    }

    /// Whether this request for changes ends a stretch of review rounds: the
    /// first after `review_rounds`, then every `AGAIN_AFTER` rounds past a go
    /// (5, 8, 11… by default, so the spec check-in lands on round 8).
    pub(super) fn escalation_due(&self, attempt: usize) -> bool {
        let next = if self.continued_after == 0 {
            usize::from(self.review_rounds.max(1))
        } else {
            self.continued_after + AGAIN_AFTER
        };
        // What the default branch made never ends a stretch.
        self.rounds.get(attempt).is_none_or(|r| r.sync.is_none()) && self.counted(attempt) >= next
    }
}

impl Sprint<'_> {
    /// The candidate REV last judged, rebuilt from the saved round.
    pub(super) async fn saved_candidate(&self, attempt: usize) -> Result<Outcome> {
        let round = self.plan.rounds.get(attempt).context(
            "The saved review round is missing. Inspect the record and start a fresh sprint.",
        )?;
        let (answer, diff) =
            sqlx::query_as::<_, (String, String)>("SELECT answer,diff FROM runs WHERE id=$1")
                .bind(self.id)
                .fetch_one(&self.app.db)
                .await?;
        Ok(Outcome {
            base: round.base.clone(),
            tree: round.tree.clone(),
            answer,
            diff,
            verification: round.verification.clone(),
            verified: round.sound(),
            success: round.sound(),
            readings_saved: true,
            ..Outcome::default()
        })
    }

    pub(super) async fn escalate(&mut self, attempt: usize) -> Result<()> {
        let seen = self.plan.counted(attempt);
        // YOLO is the person's go given in advance. Where the spec is the
        // likely problem PLN corrects it first (`respec`).
        if self.plan.yolo && seen < SPEC_ROUNDS {
            let points = self.plan.open_points(attempt);
            self.plan
                .escalations
                .push(Escalation::gone(attempt + 1, points, true));
            self.plan.continued_after = seen;
            return self
                .save(
                    "resuming",
                    &format!("YOLO · Kept going after round {seen} of review"),
                    None,
                )
                .await;
        }
        // Checks that fail only on GitHub are no fault of the spec. PLN gets
        // `respec::LIMIT` corrections; past that, REV still objects and the
        // work stops for the person like any other YOLO check-in it cannot
        // settle.
        if self.plan.may_respec(attempt) {
            return self
                .save(
                    super::respec::STAGE,
                    &format!("YOLO · PLN corrects the spec after round {seen} of review"),
                    None,
                )
                .await;
        }
        self.ask_person(attempt, None).await
    }

    /// Stop and ask the person, holding no model turn. `need`: what PLN says
    /// they have to decide or supply.
    pub(super) async fn ask_person(&mut self, attempt: usize, need: Option<String>) -> Result<()> {
        let round = attempt + 1;
        // What the person is told leaves out rounds the default branch made.
        let seen = self.plan.counted(attempt);
        let objections = self.plan.open_points(attempt);
        // Rewriting a spec means cancelling this work and planning again on
        // its feature.
        let rewrite = seen >= SPEC_ROUNDS
            && self.plan.maintenance_base.is_none()
            && sqlx::query_scalar::<_, bool>("SELECT feature_id IS NOT NULL FROM runs WHERE id=$1")
                .bind(self.id)
                .fetch_one(&self.app.db)
                .await?;
        let text = if self.plan.fell_through(attempt) {
            verify_question(seen, &self.plan.not_working(attempt))
        } else if self.plan.red(attempt) {
            checks_question(seen, &objections)
        } else if let Some(need) = need {
            asking(seen, " PLN needs from you: ", &need, rewrite)
        } else {
            question(seen, &objections, rewrite)
        };
        self.plan.escalations.push(Escalation {
            rewrite,
            ..Escalation::new(round, objections)
        });
        let line = format!("Waiting for you after round {seen} of review.");
        self.wait_for_person(&text, &line).await
    }

    /// Hold no model turn until the person answers the open escalation.
    pub(super) async fn wait_for_person(&mut self, question: &str, line: &str) -> Result<()> {
        self.plan.stage = "escalated".into();
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        sqlx::query(
            "UPDATE runs SET delivery=$2,progress=$3,question=$4,question_set_aside=false,
                status='blocked',finished_at=clock_timestamp()
             WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
        )
        .bind(self.id)
        .bind(Json(&self.plan))
        .bind(line)
        .bind(question)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        self.app.private_changed_in(self.login, What::of(self.id));
        Ok(())
    }
}

/// The card for a step two models left unmarked. The same words each time:
/// nothing the agents said decides anything.
fn step_question(step: &str, accept: bool) -> String {
    let (who, again, take) = match step {
        "review" => (
            "REV looked at the work twice and marked no result",
            "Review again",
            "accept the work as it is",
        ),
        "plan" => (
            "PLN planned twice and did not mark the plan as ready",
            "Ask again",
            "start DEV with the spec as it is, in one turn",
        ),
        _ => (
            "PLN concluded twice and did not mark all of its conclusion",
            "Ask again",
            "accept it as it is",
        ),
    };
    let take = if accept {
        format!(", {take},")
    } else {
        String::new()
    };
    format!("{who}. Nothing finished is lost. {again}{take} or stop?")
}

impl Sprint<'_> {
    /// Ask about the step that runs now, which nobody marked.
    pub(super) async fn ask_about(&mut self, accept: bool) -> Result<()> {
        let step = self.at.as_ref().context("Missing the step that marks.")?;
        let step = step.step.clone();
        if step == "review"
            && let Some(round) = self.plan.rounds.last_mut()
        {
            // An earlier verdict on this tree would end the work before the
            // answer is used.
            round.assessment = None;
        }
        self.plan.escalations.push(Escalation {
            step: Some(step.clone()),
            accept,
            ..Escalation::new(self.plan.rounds.len(), String::new())
        });
        let line = match step.as_str() {
            "review" => "Waiting for you: REV did not mark its review.",
            "plan" => "Waiting for you: PLN did not mark its plan.",
            _ => "Waiting for you: PLN did not mark its conclusion.",
        };
        self.wait_for_person(&step_question(&step, accept), line)
            .await
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Answer {
    /// go, stop or rewrite; for a step nobody marked again (or go), accept
    /// or stop
    choice: String,
    /// The round the operator saw, so a stale page cannot answer a later one.
    round: usize,
}

impl Plan {
    /// The round after which this work waits for the person.
    pub(super) fn open_escalation(&self) -> Option<usize> {
        (self.stage == "escalated")
            .then(|| self.escalations.last().filter(|e| e.choice.is_none()))
            .flatten()
            .map(|e| e.round)
    }
}

impl Plan {
    /// The person's answer about a step nobody marked. Returns the line the
    /// work shows.
    pub(super) fn answer_step(
        &mut self,
        step: &str,
        choice: &str,
        accept: bool,
    ) -> Api<&'static str> {
        // Work that is merged already goes back to PLN, not to its merge.
        let on = if step == "conclude" {
            "concluding"
        } else {
            "resuming"
        };
        let (choice, stage, line) = match choice {
            // "Keep going", said to the planner.
            "go" | "again" if step == "review" => ("again", on, "Queued for another review"),
            // Asked before 0192: its review tries the work now.
            "go" | "again" if step == "verify" => {
                if let Some(round) = self.rounds.last_mut() {
                    round.assessment = None;
                }
                ("again", on, "Queued for another review")
            }
            "go" | "again" => ("again", on, "Queued to ask PLN again"),
            "accept" if accept => ("accept", on, "You accepted it as it is"),
            "stop" => (
                "stop",
                "blocked",
                "You stopped it. What was finished is saved.",
            ),
            _ => return Err(crate::bad("Choose again or stop.")),
        };
        if let Some(open) = self.escalations.last_mut() {
            open.choice = Some(choice.into());
        }
        self.stage = stage.into();
        Ok(line)
    }
}

/// The liberties of work the person ends.
async fn ended(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &Plan,
) -> sqlx::Result<Option<super::yolo::Report>> {
    if !plan.yolo {
        return super::yolo::decided(&mut **tx, id).await;
    }
    super::yolo::listed(&mut **tx, id, plan, super::yolo::ENDED)
        .await
        .map(Some)
}

/// The person's "keep going", said to the planner.
pub(super) async fn go(app: &App, login: &str, id: Uuid, round: usize) -> Api<()> {
    let choice = "go".into();
    answer(
        State(app.clone()),
        Extension(Operator(login.to_owned())),
        Path(id),
        axum::Json(Answer { choice, round }),
    )
    .await
    .map(drop)
}

/// The person ended it here: it stays as it is, and asks nothing more.
async fn stopped(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &Plan,
    line: &str,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE runs SET delivery=$2,question=NULL,progress=$3 WHERE id=$1")
        .bind(id)
        .bind(Json(plan))
        .bind(line)
        .execute(&mut **tx)
        .await
        .map(drop)
}

pub(crate) async fn answer(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    axum::Json(answer): axum::Json<Answer>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, (Json<Plan>, Uuid, Option<Uuid>, String)>(
        "SELECT r.delivery,c.id,r.feature_id,r.kind FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='blocked' AND NOT r.cancel_requested
           AND r.delivery->>'stage'='escalated'
           AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id
               AND (newer.created_at,newer.id)>(r.created_at,r.id))
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((Json(mut plan), conversation, feature, kind)) = row else {
        return Err(crate::conflict(
            "This question was already answered or the chat moved on. Check the latest turn.",
        ));
    };
    let Some(open) = plan.escalations.last_mut().filter(|e| e.choice.is_none()) else {
        return Err(crate::conflict("This question was already answered."));
    };
    if open.round != answer.round {
        return Err(crate::conflict(
            "The review moved on. Check the latest question.",
        ));
    }
    let round = open.round;
    let objections = open.objections.clone();
    let rewrite = open.rewrite;
    let step = open.step.clone().map(|step| (step, open.accept));
    let mut rewritten = None;
    if matches!(answer.choice.as_str(), "go" | "again" | "accept")
        && kind == "sprint"
        && let Some(feature) = feature
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM runs WHERE feature_id=$1 AND kind='sprint'
               AND status IN ('queued','running') AND id<>$2)",
        )
        .bind(feature)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(crate::conflict(
            "Another sprint is active for this feature. Wait for it or stop this one.",
        ));
    }
    let reply = match answer.choice.as_str() {
        choice if step.is_some() => {
            let (step, accept) = step.unwrap_or_default();
            let line = plan.answer_step(&step, choice, accept)?;
            if choice == "stop" {
                plan.liberties = ended(&mut tx, id, &plan).await?;
                stopped(&mut tx, id, &plan, &line).await?;
            } else {
                sync::requeue(&mut tx, id, &plan, &line).await?;
            }
            json!({"ok":true})
        }
        "go" => {
            if let Some(open) = plan.escalations.last_mut() {
                open.choice = Some("go".into());
            }
            plan.continued_after = plan.counted(round - 1);
            plan.stage = "resuming".into();
            let line = format!("Queued to repair round {round} findings");
            sync::requeue(&mut tx, id, &plan, &line).await?;
            json!({"ok":true})
        }
        // REV approved it; only checks on GitHub fail. The result stands.
        "stop" if plan.accept_checks() => {
            if let Some(open) = plan.escalations.last_mut() {
                open.choice = Some("stop".into());
            }
            plan.stage = "resuming".into();
            sync::requeue(&mut tx, id, &plan, "Keeping the approved result").await?;
            json!({"ok":true})
        }
        "stop" => {
            if let Some(open) = plan.escalations.last_mut() {
                open.choice = Some("stop".into());
            }
            plan.stage = "changes_requested".into();
            plan.liberties = ended(&mut tx, id, &plan).await?;
            let line = if plan.fell_through(round.saturating_sub(1)) {
                format!("You stopped after round {round}. It still fails when it is used.")
            } else {
                format!("You stopped after round {round} of review. REV still requests changes.")
            };
            stopped(&mut tx, id, &plan, &line).await?;
            json!({"ok":true})
        }
        "rewrite" if rewrite => {
            // A spec is never rewritten under a running sprint: cancel this
            // one, keep its record, plan again, then start a new sprint.
            if let Some(open) = plan.escalations.last_mut() {
                open.choice = Some("rewrite".into());
            }
            rewritten = plan.part().map(|p| p.sprint);
            let number: Option<i32> = if kind == "sprint" || rewritten.is_some() {
                sqlx::query_scalar("SELECT number FROM work_labels WHERE run_id=$1")
                    .bind(rewritten.unwrap_or(id))
                    .fetch_optional(&mut *tx)
                    .await?
            } else {
                None
            };
            sqlx::query(
                "UPDATE runs SET delivery=$2,question=NULL,status='cancelled',cancel_requested=true,
                    progress='Cancelled to rewrite the spec' WHERE id=$1",
            )
            .bind(id)
            .bind(Json(&plan))
            .execute(&mut *tx)
            .await?;
            json!({"ok":true,"feature_id":feature,"conversation_id":conversation,
                "round":round,"objections":objections,"sprint":number})
        }
        _ => return Err(crate::bad("Choose keep going or stop.")),
    };
    tx.commit().await?;
    // The spec is the whole sprint's: rewriting it from one unit ends them all.
    if let Some(sprint) = rewritten {
        match crate::api::cancel_run(&app, &login, sprint).await {
            // It ended by itself meanwhile.
            Err(crate::ApiError(axum::http::StatusCode::CONFLICT, _)) => {}
            ended => ended?,
        }
    }
    app.changed_in(What::around(id));
    Ok(axum::Json(reply))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wording_follows_how_far_it_has_gone() {
        let five = question(5, "Cover negative inputs.", false);
        assert!(five.contains("Round 5") && five.contains("usual 3 or 4 rounds"));
        assert!(five.ends_with("Keep going or stop?") && !five.contains("spec"));
        let eight = question(8, "Cover negative inputs", true);
        assert!(eight.contains("spec is the problem") && eight.contains("inputs."));
        assert!(eight.ends_with("Keep going, stop, or cancel and rewrite the spec?"));
        let long = question(12, &"Objection ".repeat(100), true);
        assert!(long.chars().count() <= QUESTION_LIMIT && long.contains('…'));
        assert!(question(3, "", false).ends_with("check-in. Keep going or stop?"));
    }

    #[test]
    fn a_stretch_counts_from_the_last_go() {
        let mut plan: Plan = serde_json::from_value(json!({
            "stage":"review","reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","fallback":null,"rounds":[],
            "active_unit":null,"live_drive":null,"planner":null,"planner_workload":null,
            "planner_fallback":null,"plan":null,"conclusion":null,"repairer":null,
            "repair_route_reason":null
        }))
        .unwrap();
        assert_eq!(plan.review_rounds, 5);
        assert!(!plan.escalation_due(3) && plan.escalation_due(4));
        plan.continued_after = 5;
        assert!(!plan.escalation_due(6) && plan.escalation_due(7));
        plan.continued_after = 8;
        assert!(!plan.escalation_due(9) && plan.escalation_due(10));
    }

    #[test]
    fn an_answer_about_an_unmarked_step_runs_only_that_step() {
        let waiting = |step: &str| -> Plan {
            serde_json::from_value(json!({
                "stage":"escalated","reviewer":{"provider":"codex","model":null,"effort":null},
                "decisions":"","workload":"big","fallback":null,"rounds":[],
                "active_unit":null,"live_drive":null,"planner":null,"planner_workload":null,
                "planner_fallback":null,"plan":null,"conclusion":null,"repairer":null,
                "repair_route_reason":null,"legacy":false,
                "escalations":[{"round":0,"objections":"x","rewrite":false,"step":step,"accept":true}]
            }))
            .unwrap()
        };
        let mut plan = waiting("conclude");
        assert!(plan.answer_step("conclude", "accept", false).is_err());
        assert!(plan.answer_step("conclude", "rewrite", true).is_err());
        plan.answer_step("conclude", "accept", true).ok().unwrap();
        let lead = plan.reviewer.clone();
        let at = |step: &str| limits::Step {
            seat: "PLN".into(),
            unit: None,
            step: step.into(),
            round: 0,
            lead: lead.clone(),
        };
        assert_eq!(plan.stage, "concluding");
        assert!(plan.takes(Some(&at("conclude"))) && !plan.takes(Some(&at("plan"))));
        let mut plan = waiting("plan");
        plan.answer_step("plan", "go", true).ok().unwrap();
        assert_eq!(plan.escalations[0].choice.as_deref(), Some("again"));
        assert!(!plan.takes(Some(&at("plan"))) && plan.resume_after().is_none());
        let mut plan = waiting("review");
        plan.answer_step("review", "stop", true).ok().unwrap();
        assert_eq!(plan.stage, "blocked");
        assert_eq!(
            step_question("review", true),
            "REV looked at the work twice and marked no result. Nothing finished is lost. Review again, accept the work as it is, or stop?"
        );
    }

    fn yolo_plan(yolo: bool, made: usize) -> Plan {
        let rounds: Vec<Value> = (0..17)
            .map(|i| {
                json!({
                    "developer":{"provider":"codex","model":null,"effort":null},
                    "base":"b","tree":format!("t{i}"),"has_patch":true,"binary_omitted":false,
                    "check":"passed","verification":"ok",
                    "verdict":"changes_requested","evidence":"e","gaps":"Credit note rule is missing.",
                    "findings":[{"severity":"medium","title":"Credit note rule uncovered","body":"Add it."}]
                })
            })
            .collect();
        let respecs: Vec<Value> = (0..made)
            .map(|i| json!({"round":8 + 3 * i,"spec":format!("# Spec {i}"),"changes":"change"}))
            .collect();
        serde_json::from_value(json!({
            "stage":"review","yolo":yolo,"legacy":false,"continued_after":14,
            "reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","rounds":rounds,"respecs":respecs
        }))
        .unwrap()
    }

    fn sprint<'a>(app: &'a App, project: Uuid, id: Uuid, plan: Plan) -> Sprint<'a> {
        Sprint {
            chat: None,
            app,
            id,
            login: "example-owner",
            request: "",
            decisions: String::new(),
            work_label: None,
            scope: None,
            docs: None,
            dev_policy: None,
            target: "",
            plan,
            readings_saved: true,
            sessions: Vec::new(),
            records: false,
            project,
            at: None,
            carry: None,
            step: None,
            restarted: false,
            broke_off: false,
            restarts: 0,
            waited: None,
            told: false,
            opening: false,
            probe: None,
            failing: None,
        }
    }

    #[tokio::test]
    async fn escalation_stops_yolo_in_check_in_after_three_saved_respecs() -> Result<()> {
        use crate::test_db::{Cluster, app};
        use sqlx::types::Json;
        let Some(cluster) = Cluster::start() else {
            eprintln!("escalation test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql(
            "INSERT INTO operators(login) VALUES('example-owner');
             INSERT INTO projects(path,name,mode,dev,verify) VALUES('/home/example/p','Example','small','Local','true');
             INSERT INTO project_environments(project_id,machine_id,verify)
                 SELECT id,machine_id,verify FROM projects;
             INSERT INTO members(project_id,login,role) SELECT id,'example-owner','admin' FROM projects;
             INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'example-owner','Example','DEV' FROM projects;",
        )
        .execute(&db)
        .await?;
        let project: Uuid = sqlx::query_scalar("SELECT id FROM projects")
            .fetch_one(&db)
            .await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
                named_checks,packs,pack_versions,revit_year,status,delivery)
             SELECT c.id,'build','Example',p.dev,p.verify,p.machine_id,p.environment_revision,
                e.named_checks,e.packs,e.pack_versions,e.revit_year,'running',$1
             FROM projects p JOIN conversations c ON c.project_id=p.id
             JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
             RETURNING id",
        )
        .bind(Json(yolo_plan(true, 2)))
        .fetch_one(&db)
        .await?;
        let app = app(db.clone());

        // Two corrections made: the third correction is still allowed.
        sprint(&app, project, id, yolo_plan(true, 2))
            .escalate(16)
            .await?;
        let (status, stage, progress): (String, String, String) =
            sqlx::query_as("SELECT status,delivery->>'stage',progress FROM runs WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await?;
        assert_eq!(status, "running");
        assert_eq!(stage, "correcting");
        assert_eq!(
            progress,
            "YOLO · PLN corrects the spec after round 17 of review"
        );

        // Three corrections made and saved: reload from the database as after a
        // restart, then reach the next escalation point.
        sqlx::query("UPDATE runs SET delivery=$2 WHERE id=$1")
            .bind(id)
            .bind(Json(yolo_plan(true, 3)))
            .execute(&db)
            .await?;
        let saved: Json<Plan> = sqlx::query_scalar("SELECT delivery FROM runs WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
        assert_eq!(saved.0.respecs.len(), 3);
        assert!(!saved.0.may_respec(16));
        sprint(&app, project, id, saved.0).escalate(16).await?;

        let row: (String, String, String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT status,delivery->>'stage',progress,question,delivery#>>'{respecs,-1,spec}' FROM runs WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&db)
        .await?;
        assert_eq!(row.0, "blocked");
        assert_eq!(row.1, "escalated");
        assert_eq!(row.2, "Waiting for you after round 17 of review.");
        let question = row.3.unwrap_or_default();
        assert!(question.contains("Round 17 of review"), "{question}");
        assert!(
            question.contains("REV still objects: Credit note rule uncovered"),
            "{question}"
        );
        assert_eq!(row.4.as_deref(), Some("# Spec 2"));
        let plan: Json<Plan> = sqlx::query_scalar("SELECT delivery FROM runs WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
        assert_eq!(plan.0.respecs.len(), 3);
        assert_eq!(plan.0.open_escalation(), Some(17));
        let last = plan.0.escalations.last().unwrap();
        assert!(last.choice.is_none() && !last.auto && !last.corrected);

        // Work without YOLO still asks the person at its check-in, as before.
        sqlx::query("UPDATE runs SET status='running',question=NULL,delivery=$2 WHERE id=$1")
            .bind(id)
            .bind(Json(yolo_plan(false, 0)))
            .execute(&db)
            .await?;
        sprint(&app, project, id, yolo_plan(false, 0))
            .escalate(16)
            .await?;
        let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
        assert_eq!(status, "blocked");
        Ok(())
    }
}
