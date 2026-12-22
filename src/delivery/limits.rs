//! A usage limit is not a failure. A reviewed step that hits one moves to a
//! usable fallback in the same worktree, or pauses holding no model turn
//! until the reset or the operator's pick. The model for each step is the
//! operator's pick, then the sprint planner's, then the preset with its
//! automatic fallback, and the reason is recorded with the step.
use super::*;
use crate::auth::Operator;
use crate::runner::limits::{Interruption, Limited, clock, interruption, now, provider_name};
use axum::extract::{Extension, Path, State};

pub(crate) const BY_YOU: &str = "switched by you";
pub(crate) const BY_PLANNER: &str = "switched by planner";
pub(crate) const AFTER_LIMIT: &str = "fallback after limit";
/// Why OpenCode takes only editing DEV steps. Its read-only mode serves Ask;
/// planning, review and a read-only report unit inspect a candidate copy
/// with tools only Claude Code and Codex have.
pub(crate) const OPENCODE_READ_ONLY: &str = "OpenCode can take DEV steps only: planning, review and read-only reports need inspection tools only Claude Code and Codex have.";

/// One model step of reviewed work: who runs it and where it resumes.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct Step {
    /// PLN, DEV or REV
    pub(crate) seat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unit: Option<usize>,
    /// plan, develop, unit, review, repair or conclude
    pub(crate) step: String,
    /// The zero-based review round the step belongs to.
    pub(crate) round: usize,
    /// The lead that was running it.
    pub(crate) lead: Lead,
}

/// A step waiting on a limit, or handed to another model mid-turn.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Pause {
    #[serde(flatten)]
    pub(crate) at: Step,
    /// The provider whose limit stopped the step. None for a switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) provider: Option<String>,
    /// Unix seconds, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reset_at: Option<i64>,
    /// wait, continue, reset, fallback or switch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) choice: Option<String>,
}

/// A limit seen during this work. A provider stays limited until its reset
/// passes or the operator picks it again.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Mark {
    pub(crate) provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reset_at: Option<i64>,
}

impl Plan {
    /// The step to resume after a limit or a switch.
    pub(crate) fn continuing(&self) -> Option<&Pause> {
        (self.stage == "continuing")
            .then_some(self.paused.as_ref())
            .flatten()
    }

    pub(crate) fn limited(&self, provider: &str) -> Option<&Mark> {
        let now = now();
        self.limits
            .iter()
            .rev()
            .find(|m| m.provider == provider && m.reset_at.is_none_or(|at| at > now))
    }
}

fn seat_name(step: &Step) -> String {
    match step.unit {
        Some(unit) => format!("{} unit {unit}", step.seat),
        None => step.seat.clone(),
    }
}

/// The one line the operator sees while a step waits on a limit.
pub(crate) fn pause_line(step: &Step, provider: &str, reset_at: Option<i64>) -> String {
    let seat = seat_name(step);
    let name = provider_name(provider);
    match reset_at {
        Some(at) => format!(
            "{seat} paused: {name} usage limit until {}. Continue with another model, or wait and it resumes by itself.",
            clock(at)
        ),
        None => format!(
            "{seat} paused: {name} hit its usage limit and did not say when it resets. Continue with another model, or with the same one later."
        ),
    }
}

/// The latest reset of a window recorded at its limit for this login.
async fn stored_reset(app: &App, login: &str, provider: &str) -> Option<i64> {
    sqlx::query_scalar::<_, Option<i64>>(
        "SELECT max(reset_at) FROM rate_windows WHERE login=$1 AND provider=$2 AND used>=100
           AND reset_at > extract(epoch FROM now())::bigint",
    )
    .bind(login)
    .bind(provider)
    .fetch_one(&app.db)
    .await
    .ok()
    .flatten()
}

impl Sprint<'_> {
    /// Mark the model step about to run, on its own row with the model that
    /// runs it and why. A stale "switch now" for an earlier step is dropped here.
    pub(super) async fn begin(
        &mut self,
        job: &Job,
        seat: &str,
        unit: Option<usize>,
        step: &str,
        round: usize,
        reason: Option<&str>,
    ) -> Result<()> {
        if let Some(id) = self.step {
            sqlx::query(
                "UPDATE runs SET provider=$2,model=$3,effort=$4,route_reason=$5 WHERE id=$1",
            )
            .bind(id)
            .bind(&job.provider)
            .bind(&job.model)
            .bind(&job.effort)
            .bind(reason)
            .execute(&self.app.db)
            .await?;
        }
        self.at = Some(Step {
            seat: seat.into(),
            unit,
            step: step.into(),
            round,
            lead: Lead {
                provider: job.provider.clone(),
                model: job.model.clone(),
                effort: job.effort.clone(),
            },
        });
        sqlx::query(
            "UPDATE runs SET switch_requested=NULL WHERE id=$1 AND switch_requested IS NOT NULL",
        )
        .bind(self.id)
        .execute(&self.app.db)
        .await?;
        Ok(())
    }

    async fn pinned(&self, seat: &str, unit: Option<usize>) -> Result<Vec<(Lead, &'static str)>> {
        let rows = sqlx::query_as::<_, (String, Option<String>, Option<String>, bool)>(
            "SELECT DISTINCT ON (set_by, unit IS NULL) provider,model,effort,set_by='operator'
             FROM route_overrides WHERE run_id=$1 AND role=$2 AND (unit IS NULL OR unit=$3)
             ORDER BY set_by, unit IS NULL, created_at DESC, id DESC",
        )
        .bind(self.id)
        .bind(seat)
        .bind(unit.map(|u| u as i32))
        .fetch_all(&self.app.db)
        .await?;
        let mut picks: Vec<_> = rows
            .into_iter()
            .map(|(provider, model, effort, operator)| {
                (
                    Lead {
                        provider,
                        model,
                        effort,
                    },
                    operator,
                )
            })
            .collect();
        // Operator before planner; within each, a unit's pick before its role's.
        // DISTINCT ON already ordered unit picks first within each source.
        picks.sort_by_key(|(_, operator)| !*operator);
        Ok(picks
            .into_iter()
            .map(|(lead, operator)| (lead, if operator { BY_YOU } else { BY_PLANNER }))
            .collect())
    }

    async fn connected(&self, job: &Job, lead: &Lead) -> bool {
        lead.provider != "opencode"
            && connections::provider_status(self.app, &lead.provider, job.profile.as_deref()).await
                == "connected"
    }

    /// The model for this seat's next step: the operator's pick, the
    /// planner's, then the preset with automatic fallback. A provider at its
    /// limit is skipped; with nothing left the step pauses.
    pub(super) async fn route(
        &self,
        job: &Job,
        seat: &str,
        unit: Option<usize>,
        primary: &Lead,
        policy: Option<Policy>,
    ) -> Result<(Lead, Option<String>)> {
        if self.plan.maintenance_base.is_none() {
            for (lead, by) in self.pinned(seat, unit).await? {
                if self.plan.limited(&lead.provider).is_none() {
                    self.choose(job, &lead, None).await?;
                    return Ok((lead, Some(by.into())));
                }
            }
        }
        if self.plan.limited(&primary.provider).is_none() {
            let (lead, reason) = self.choose(job, primary, policy.clone()).await?;
            if self.plan.limited(&lead.provider).is_none() {
                return Ok((lead, reason));
            }
        }
        if let Some(fallback) = policy.map(|p| p.fallback.lead)
            && self.plan.limited(&fallback.provider).is_none()
            && self.connected(job, &fallback).await
        {
            self.choose(job, &fallback, None).await?;
            return Ok((fallback, Some(AFTER_LIMIT.into())));
        }
        let reset = self
            .plan
            .limited(&primary.provider)
            .and_then(|m| m.reset_at);
        Err(Limited::error(&primary.provider, reset))
    }

    /// The preset lead and policy for a seat.
    fn seat_policy(&self, step: &Step) -> (Lead, Option<Policy>) {
        let policy = |primary: &Lead, fallback: &Option<Fallback>| {
            fallback.clone().map(|fallback| Policy {
                primary: primary.clone(),
                fallback,
            })
        };
        match step.seat.as_str() {
            "PLN" => {
                let primary = self.plan.planner.clone().unwrap_or(step.lead.clone());
                let p = policy(&primary, &self.plan.planner_fallback);
                (primary, p)
            }
            "REV" => (
                self.plan.reviewer.clone(),
                policy(&self.plan.reviewer, &self.plan.fallback),
            ),
            _ => match &self.dev_policy {
                Some(p) => (p.primary.clone(), Some(p.clone())),
                None => (
                    self.plan
                        .rounds
                        .first()
                        .map_or(step.lead.clone(), |r| r.developer.clone()),
                    None,
                ),
            },
        }
    }

    /// A step ended at a limit or by the operator's switch. Move it to a
    /// usable model at once, or pause it. Anything else is returned as is.
    pub(crate) async fn settle(&mut self, job: &Job, result: Result<()>) -> Result<()> {
        let Err(error) = result else {
            return Ok(());
        };
        let (Some(kind), Some(at)) = (interruption(&error), self.at.clone()) else {
            return Err(error);
        };
        if self.plan.maintenance_base.is_some() || self.plan.bot_pr.is_some() {
            return Err(error);
        }
        let mut pause = Pause {
            at: at.clone(),
            provider: None,
            reset_at: None,
            choice: None,
        };
        if let Interruption::Limit(limit) = kind {
            let reset = match limit.reset_at {
                Some(at) => Some(at),
                None => stored_reset(self.app, self.login, &limit.provider).await,
            };
            self.plan.limits.push(Mark {
                provider: limit.provider.clone(),
                reset_at: reset,
            });
            pause.provider = Some(limit.provider);
            pause.reset_at = reset;
        } else {
            pause.choice = Some("switch".into());
        }
        let (primary, policy) = self.seat_policy(&at);
        let next = self
            .route(job, &at.seat, at.unit, &primary, policy)
            .await
            .ok();
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        match (next, &pause.provider) {
            (Some((lead, _)), provider) => {
                if pause.choice.is_none() {
                    pause.choice = Some("fallback".into());
                }
                let progress = match provider {
                    Some(p) => format!(
                        "{} moves to {} after {}'s usage limit",
                        seat_name(&at),
                        provider_name(&lead.provider),
                        provider_name(p)
                    ),
                    None => format!(
                        "{} continues on {}",
                        seat_name(&at),
                        provider_name(&lead.provider)
                    ),
                };
                self.plan.paused = Some(pause);
                self.plan.stage = "continuing".into();
                sqlx::query(
                    "UPDATE runs SET delivery=$2,status='queued',finished_at=NULL,question=NULL,
                        switch_requested=NULL,progress=$3
                     WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
                )
                .bind(self.id)
                .bind(Json(&self.plan))
                .bind(progress)
                .fetch_one(&mut *tx)
                .await?;
            }
            (None, provider) => {
                let provider = provider.clone().unwrap_or(at.lead.provider.clone());
                let line = pause_line(&at, &provider, pause.reset_at);
                pause.provider = Some(provider);
                self.plan.paused = Some(pause);
                self.plan.stage = "limited".into();
                sqlx::query(
                    "UPDATE runs SET delivery=$2,status='blocked',finished_at=clock_timestamp(),
                        question=$3,question_set_aside=false,switch_requested=NULL,progress=$3
                     WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
                )
                .bind(self.id)
                .bind(Json(&self.plan))
                .bind(line)
                .fetch_one(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        self.app.private_changed(self.login);
        Ok(())
    }

    /// The note a resumed editing step starts with.
    pub(super) fn carry_note(&self, lead: &Lead, switch: bool) -> String {
        let Some(pause) = &self.carry else {
            return String::new();
        };
        let mut note = String::from("\n");
        let before = &pause.at.lead;
        if switch && before != lead {
            note += &format!(
                "Model switch from {} ({}) to {} ({}). Continue the same conversation from operator messages and final answers. ",
                before.provider,
                before.model.as_deref().unwrap_or("default"),
                lead.provider,
                lead.model.as_deref().unwrap_or("default")
            );
        }
        note += if pause.provider.is_some() {
            "The previous turn on this step stopped at a usage limit. Its edits are in this checkout: inspect them and continue the same task.\n"
        } else {
            "The operator stopped the previous turn on this step to switch models. Its edits are in this checkout: inspect them and continue the same task.\n"
        };
        note
    }
}

/// Resume paused steps whose limit has reset, unless the chat moved on.
pub(crate) async fn wake(app: &App) -> sqlx::Result<bool> {
    let woke = sqlx::query_scalar::<_, Uuid>(
        "UPDATE runs r SET status='queued',finished_at=NULL,question=NULL,
            progress='Queued to continue after the usage limit reset',
            delivery=jsonb_set(jsonb_set(r.delivery,'{stage}','\"continuing\"'),'{paused,choice}','\"reset\"')
         WHERE r.status='blocked' AND NOT r.cancel_requested AND r.delivery->>'stage'='limited'
           AND (r.delivery#>>'{paused,reset_at}')::bigint <= extract(epoch FROM now())::bigint
           AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
               AND (newer.created_at,newer.id)>(r.created_at,r.id))
           AND (r.feature_id IS NULL OR r.kind<>'sprint' OR NOT EXISTS (SELECT FROM runs o
               WHERE o.feature_id=r.feature_id AND o.kind='sprint' AND o.status IN ('queued','running')))
         RETURNING r.id",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(!woke.is_empty())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pick {
    pub(crate) provider: String,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) effort: Option<String>,
}

impl Pick {
    fn lead(self) -> Lead {
        Lead {
            provider: self.provider,
            model: self.model.filter(|m| !m.is_empty()),
            // The harness's own default level is no explicit effort.
            effort: self.effort.filter(|e| !e.is_empty() && e != "default"),
        }
    }
}

/// Only a model from the list the harness reports for this login. OpenCode
/// models come from the vault accounts of the run's project, the list the
/// preset editor shows.
pub(crate) async fn listed(app: &App, login: &str, run: Uuid, seat: &str, lead: &Lead) -> Api<()> {
    let provider: &'static str = match lead.provider.as_str() {
        "claude" => "claude",
        "codex" => "codex",
        "opencode" => return opencode_listed(app, login, run, seat, lead).await,
        _ => {
            return Err(bad(
                "Pick Claude Code, Codex or OpenCode for a sprint seat.",
            ));
        }
    };
    let listing = models::available(app, login, provider).await;
    if !listing.usable() {
        return Err(bad(&format!(
            "The {} model list is unavailable. Refresh it, then pick again.",
            provider_name(provider)
        )));
    }
    let Some(model) = lead.model.as_deref() else {
        return Err(bad("Pick a model from the list."));
    };
    let Some(entry) = listing.models().iter().find(|m| m.id() == model) else {
        return Err(bad(
            "That model is not in the current list. Refresh the list and pick again.",
        ));
    };
    if let Some(effort) = &lead.effort {
        let standard: &[&str] = if provider == "claude" {
            &["low", "medium", "high", "xhigh", "max"]
        } else {
            &["none", "minimal", "low", "medium", "high", "xhigh"]
        };
        let ok = match entry.efforts() {
            Some(levels) if !levels.is_empty() => levels.iter().any(|l| l == effort),
            _ => standard.contains(&effort.as_str()),
        };
        if !ok {
            return Err(bad("Pick an effort level this model lists."));
        }
    }
    Ok(())
}

async fn opencode_listed(app: &App, login: &str, run: Uuid, seat: &str, lead: &Lead) -> Api<()> {
    if seat != "DEV" {
        return Err(bad(OPENCODE_READ_ONLY));
    }
    if login != crate::auth::LOCAL {
        return Err(bad(crate::runner::opencode::MEMBER));
    }
    if lead.effort.is_some() {
        return Err(bad("OpenCode has no effort setting. Pick it without one."));
    }
    let Some(model) = lead.model.as_deref() else {
        return Err(bad("Pick a model from the list."));
    };
    let project = sqlx::query_scalar::<_, Uuid>(
        "SELECT c.project_id FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND c.owner_login=$2",
    )
    .bind(run)
    .bind(login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| crate::conflict("This work is no longer running."))?;
    let Ok((_, models)) = crate::runner::opencode::models(&app.cfg, login, Some(project)).await
    else {
        return Err(bad(
            "The OpenCode model list is unavailable. Check Settings → Connections, then pick again.",
        ));
    };
    if !models.iter().any(|m| m == model) {
        return Err(bad(
            "That model is not in the current list. Refresh the list and pick again.",
        ));
    }
    Ok(())
}

/// The seat a running delivery stage belongs to, if a model runs it.
fn stage_seat(stage: &str) -> Option<&'static str> {
    match stage {
        "planning" | "concluding" => Some("PLN"),
        "development" | "repair" => Some("DEV"),
        "review" => Some("REV"),
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RouteRequest {
    role: String,
    #[serde(default)]
    unit: Option<usize>,
    #[serde(flatten)]
    pick: Pick,
    /// Stop the running step and continue it on this model.
    #[serde(default)]
    now: bool,
}

/// The operator picks the model for a seat of reviewed work, from its next
/// step for the rest of the work.
pub(crate) async fn set_route(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    axum::Json(request): axum::Json<RouteRequest>,
) -> Api {
    if !matches!(request.role.as_str(), "PLN" | "DEV" | "REV")
        || request
            .unit
            .is_some_and(|u| request.role != "DEV" || !(1..=usize::from(MAX_UNITS)).contains(&u))
    {
        return Err(bad("Pick PLN, DEV or REV, and a unit only for DEV."));
    }
    let lead = request.pick.lead();
    listed(&app, &login, id, &request.role, &lead).await?;
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, (Json<Plan>, String, Option<String>)>(
        "SELECT r.delivery,r.status,r.switch_requested FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.delivery IS NOT NULL AND NOT r.cancel_requested
           AND (r.status IN ('queued','running')
                OR (r.status='blocked' AND r.delivery->>'stage' IN ('limited','escalated')))
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((Json(plan), status, _)) = row else {
        return Err(crate::conflict(
            "This work is no longer running. Switch models on active or paused work.",
        ));
    };
    if plan.maintenance_base.is_some() || plan.bot_pr.is_some() {
        return Err(bad("Maintenance work keeps its pinned lead."));
    }
    if request.role == "PLN" && plan.planner.is_none() {
        return Err(bad("This work has no planner."));
    }
    sqlx::query(
        "INSERT INTO route_overrides(run_id,role,unit,provider,model,effort,set_by)
         VALUES($1,$2,$3,$4,$5,$6,'operator')",
    )
    .bind(id)
    .bind(&request.role)
    .bind(request.unit.map(|u| u as i32))
    .bind(&lead.provider)
    .bind(&lead.model)
    .bind(&lead.effort)
    .execute(&mut *tx)
    .await?;
    let running_seat = stage_seat(&plan.stage).filter(|_| status == "running");
    let stopping = request.now && running_seat == Some(request.role.as_str());
    if stopping {
        sqlx::query("UPDATE runs SET switch_requested=$2 WHERE id=$1")
            .bind(id)
            .bind(&request.role)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if stopping {
        crate::scheduler::interrupt(id);
    }
    app.changed();
    Ok(axum::Json(json!({"ok":true,"stopping":stopping})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LimitAnswer {
    /// continue or wait
    choice: String,
    #[serde(default)]
    pick: Option<Pick>,
}

/// The operator answers a step paused at a limit: continue with a model
/// now, or wait for the reset.
pub(crate) async fn answer(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    axum::Json(answer): axum::Json<LimitAnswer>,
) -> Api {
    let lead = match (answer.choice.as_str(), answer.pick) {
        ("continue", Some(pick)) => {
            let lead = pick.lead();
            let seat = sqlx::query_scalar::<_, Option<String>>(
                "SELECT r.delivery->'paused'->>'seat' FROM runs r
                 JOIN conversations c ON c.id=r.conversation_id
                 WHERE r.id=$1 AND c.owner_login=$2",
            )
            .bind(id)
            .bind(&login)
            .fetch_optional(&app.db)
            .await?
            .flatten()
            .ok_or_else(|| crate::conflict("This step is no longer paused."))?;
            listed(&app, &login, id, &seat, &lead).await?;
            Some(lead)
        }
        ("wait", None) => None,
        _ => {
            return Err(bad(
                "Continue with a model from the list, or wait for the reset.",
            ));
        }
    };
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, (Json<Plan>, Option<Uuid>, String)>(
        "SELECT r.delivery,r.feature_id,r.kind FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='blocked' AND NOT r.cancel_requested
           AND r.delivery->>'stage'='limited'
           AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id
               AND (newer.created_at,newer.id)>(r.created_at,r.id))
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((Json(mut plan), feature, kind)) = row else {
        return Err(crate::conflict(
            "This step is no longer paused. Check the latest turn.",
        ));
    };
    let report = plan
        .paused
        .as_ref()
        .and_then(|p| p.at.unit)
        .is_some_and(|u| plan.report_unit(u));
    if report && lead.as_ref().is_some_and(|l| l.provider == "opencode") {
        return Err(bad(OPENCODE_READ_ONLY));
    }
    let Some(pause) = plan.paused.as_mut() else {
        return Err(crate::conflict("This step is no longer paused."));
    };
    let Some(lead) = lead else {
        if pause.reset_at.is_none() {
            return Err(bad(
                "The reset time is unknown. Continue with a model when you are ready.",
            ));
        }
        pause.choice = Some("wait".into());
        sqlx::query("UPDATE runs SET delivery=$2 WHERE id=$1")
            .bind(id)
            .bind(Json(&plan))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        app.changed();
        return Ok(axum::Json(json!({"ok":true})));
    };
    if kind == "sprint"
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
    let seat = pause.at.seat.clone();
    let unit = pause.at.unit;
    pause.choice = Some("continue".into());
    // The operator asked for this model: it is not held back by its limit.
    plan.limits.retain(|m| m.provider != lead.provider);
    plan.stage = "continuing".into();
    sqlx::query(
        "INSERT INTO route_overrides(run_id,role,unit,provider,model,effort,set_by)
         VALUES($1,$2,$3,$4,$5,$6,'operator')",
    )
    .bind(id)
    .bind(&seat)
    .bind(unit.map(|u| u as i32))
    .bind(&lead.provider)
    .bind(&lead.model)
    .bind(&lead.effort)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET delivery=$2,question=NULL,status='queued',finished_at=NULL,progress=$3
         WHERE id=$1",
    )
    .bind(id)
    .bind(Json(&plan))
    .bind(format!(
        "Queued to continue on {}",
        provider_name(&lead.provider)
    ))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed();
    Ok(axum::Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(unit: Option<usize>) -> Step {
        Step {
            seat: "DEV".into(),
            unit,
            step: "unit".into(),
            round: 0,
            lead: Lead {
                provider: "claude".into(),
                model: None,
                effort: None,
            },
        }
    }

    #[test]
    fn a_pause_names_the_seat_the_provider_and_the_reset() {
        let line = pause_line(&step(Some(2)), "claude", Some(now() + 600));
        assert!(line.starts_with("DEV unit 2 paused: Claude Code usage limit until "));
        assert!(line.contains(" UTC. ") && !line.contains('\n'));
        let unknown = pause_line(&step(None), "codex", None);
        assert!(unknown.starts_with("DEV paused: Codex hit its usage limit"));
    }

    #[test]
    fn a_limit_lasts_until_its_reset() {
        let mut plan: Plan = serde_json::from_value(json!({
            "stage":"limited","reviewer":{"provider":"codex","model":null,"effort":null},
            "decisions":"","workload":"big","fallback":null,"rounds":[],
            "active_unit":null,"live_drive":null,"planner":null,"planner_workload":null,
            "planner_fallback":null,"plan":null,"conclusion":null,"repairer":null,
            "repair_route_reason":null
        }))
        .unwrap();
        assert!(plan.limited("claude").is_none() && plan.continuing().is_none());
        plan.limits.push(Mark {
            provider: "claude".into(),
            reset_at: Some(now() - 1),
        });
        assert!(plan.limited("claude").is_none());
        plan.limits.push(Mark {
            provider: "claude".into(),
            reset_at: None,
        });
        assert!(plan.limited("claude").is_some() && plan.limited("codex").is_none());
        plan.paused = Some(Pause {
            at: step(None),
            provider: Some("claude".into()),
            reset_at: None,
            choice: None,
        });
        plan.stage = "continuing".into();
        assert_eq!(plan.continuing().unwrap().at.step, "unit");
        let saved = serde_json::to_value(&plan).unwrap();
        assert_eq!(saved["paused"]["seat"], "DEV");
        assert_eq!(saved["limits"][1]["provider"], "claude");
    }
}
