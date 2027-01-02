//! A usage limit is not a failure. A reviewed step that hits one moves to a
//! usable fallback in the same worktree, or pauses holding no model turn
//! until the reset or the operator's pick, also through the planner. With no
//! known reset it tries again by itself, less and less often. The model for each step is the
//! operator's pick, then the sprint planner's, then the preset with its
//! automatic fallback, and the reason is recorded with the step.
use super::*;
use crate::resume::{self, Back, Next, Way, next, pause_line};
use crate::runner::limits::{Interruption, Limited, interruption, now, provider_name};
use crate::{
    auth::Operator,
    changes::{About, What},
    loops::until,
    scheduler::LOOK,
};
use axum::extract::{Extension, Path, State};

pub(crate) const BY_YOU: &str = "switched by you";
pub(crate) const BY_PLANNER: &str = "switched by planner";
pub(crate) const AFTER_LIMIT: &str = "fallback after limit";
/// A pause's choice when the step's model was gone rather than at a limit.
const UNAVAILABLE: &str = "unavailable";

/// One model step of reviewed work: who runs it and where it resumes.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(crate) struct Step {
    /// PLN, DEV or REV
    pub(crate) seat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unit: Option<usize>,
    /// plan, develop, unit, review, repair, verify or conclude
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
    /// wait, continue, reset, fallback, switch or unavailable
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) choice: Option<String>,
}

/// A limit seen during this work. An allowance (`Lead::meter`) stays limited
/// until its reset passes or the operator picks it again.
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

    pub(crate) fn limited(&self, lead: &Lead) -> Option<&Mark> {
        self.marked(&lead.meter())
    }

    /// When this model can work again. `free`: whether it can be reached.
    pub(crate) fn back(&self, lead: &Lead, free: bool) -> Back {
        match self.limited(lead) {
            Some(mark) => Back::limited(mark.reset_at),
            None if free => Back::Now,
            None => Back::Gone,
        }
    }

    /// The limit still holding this allowance (`Lead::meter`).
    fn marked(&self, meter: &str) -> Option<&Mark> {
        let now = now();
        self.limits
            .iter()
            .rev()
            .find(|m| m.provider == meter && m.reset_at.is_none_or(|at| at > now))
    }
}

fn seat_name(step: &Step) -> String {
    match step.unit {
        Some(unit) => format!("{} unit {unit}", step.seat),
        None => step.seat.clone(),
    }
}

/// How long a paused step waits.
struct Wait {
    provider: String,
    reset_at: Option<i64>,
    /// When it goes on, or tries again.
    at: i64,
    tries: i32,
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
            // A unit of a sprint also takes what was picked on the sprint: for
            // this unit like its own picks, for every unit after them.
            "SELECT DISTINCT ON (set_by, broad) provider,model,effort,operator FROM (
                SELECT *,set_by='operator' AS operator,
                    unit IS NULL AND ($4::uuid IS NULL OR run_id=$4) AS broad
                FROM route_overrides WHERE role=$2 AND ((run_id=$1 AND (unit IS NULL OR unit=$3))
                    OR (run_id=$4 AND (unit IS NULL OR unit=$5)))) o
             ORDER BY set_by, broad, created_at DESC, id DESC",
        )
        .bind(self.id)
        .bind(seat)
        .bind(unit.map(|u| u as i32))
        .bind(self.plan.part().map(|p| p.sprint))
        .bind(self.plan.part().map(|p| p.unit as i32))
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

    /// Whether a model was picked for this seat by hand.
    pub(super) async fn picked(&self, seat: &str) -> Result<bool> {
        Ok(!self.pinned(seat, None).await?.is_empty())
    }

    pub(super) async fn connected(&self, job: &Job, lead: &Lead) -> bool {
        models::defaults::reachable(self.app, self.login, job.profile.as_deref(), lead).await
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
        let primary = policy.as_ref().map_or(primary, |p| &p.primary);
        let mut by = Vec::new();
        if self.plan.maintenance_base.is_none() {
            by = self.pinned(seat, unit).await?;
        }
        let own = by.len();
        let mut leads: Vec<(Lead, Back)> = by
            .iter()
            .map(|(lead, _)| lead)
            .chain([primary])
            .map(|lead| (lead.clone(), self.plan.back(lead, true)))
            .collect();
        let mut behind = policy.iter().flat_map(|p| p.fallback.leads());
        let mut vault = None;
        loop {
            if let Next::Go(n) = next(Way::MoveOn, &leads, 0) {
                // The preset alone keeps to the usage set aside, and may
                // itself name the one behind it.
                let preset = (n == own).then(|| policy.clone()).flatten();
                let (lead, reason) = match self.choose(job, &leads[n].0, preset).await {
                    Ok(choice) => choice,
                    Err(error) => {
                        let Some(wait) = error.downcast_ref::<crate::scheduler::VaultWait>() else {
                            return Err(error);
                        };
                        if self.plan.limited(&wait.0).is_none() {
                            vault.get_or_insert_with(|| wait.0.clone());
                        }
                        leads[n].1 = Back::Gone;
                        continue;
                    }
                };
                if self.plan.limited(&lead).is_none() {
                    let why = match by.get(n) {
                        Some((_, by)) => Some(*by),
                        None => (n > own).then_some(AFTER_LIMIT),
                    };
                    return Ok((lead, why.map(str::to_owned).or(reason)));
                }
                leads[n].1 = Back::Gone;
            } else if let Some(lead) = behind.next() {
                if self.plan.limited(lead).is_none()
                    && models::defaults::vault_waits(self.app, self.login, lead).await
                    && !models::reserve::reserved(self.app, self.login, lead).await?
                {
                    vault.get_or_insert_with(|| lead.clone());
                }
                let free = self.plan.limited(lead).is_none() && self.connected(job, lead).await;
                leads.push((lead.clone(), self.plan.back(lead, free)));
            } else {
                if let Some(lead) = vault {
                    return Err(crate::scheduler::VaultWait(lead).into());
                }
                let reset = self.plan.limited(primary).and_then(|m| m.reset_at);
                return Err(Limited::error(&primary.provider, reset));
            }
        }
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
        if error.is::<crate::held::Expired>() || error.is::<crate::runner::dev::MachineBusy>() {
            return Err(error);
        }
        // It waits for its background jobs, back in the queue.
        if error.is::<waiting::Parked>() {
            return Ok(());
        }
        if let Some(wait) = error.downcast_ref::<crate::scheduler::VaultWait>() {
            return self.park_for_vault(wait, None).await;
        }
        let Some(at) = self.at.clone() else {
            return Err(error);
        };
        let maintenance = self.plan.maintenance_base.is_some();
        let Some(kind) = interruption(&error) else {
            return self.next_default(job, at, error).await;
        };
        let mut pause = Pause {
            at: at.clone(),
            provider: None,
            reset_at: None,
            choice: None,
        };
        if let Interruption::Limit(limit) = kind {
            let reset = resume::reset(self.app, self.login, &limit).await;
            self.plan.limits.push(Mark {
                provider: if limit.provider == at.lead.provider {
                    at.lead.meter()
                } else {
                    limit.provider.clone()
                },
                reset_at: reset,
            });
            pause.provider = Some(limit.provider);
            pause.reset_at = reset;
        } else {
            pause.choice = Some("switch".into());
        }
        let (primary, policy) = self.seat_policy(&at);
        let next = match self
            .route(job, &at.seat, at.unit, &primary, policy.clone())
            .await
        {
            Ok(choice) => Some(choice),
            Err(error) => {
                if let Some(wait) = error.downcast_ref::<crate::scheduler::VaultWait>() {
                    return self.park_for_vault(wait, Some(pause)).await;
                }
                None
            }
        };
        // Maintenance checks its source as it runs, so it moves on at once or
        // ends: it does not wait for hours.
        if maintenance && next.is_none() {
            return Err(error);
        }
        let mut wait = None;
        if next.is_none() {
            let first = self.first_back(&at, &primary, policy.as_ref()).await?;
            pause.provider = Some(first.provider.clone());
            pause.reset_at = first.reset_at;
            wait = Some(first);
        }
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        match (next, wait, &pause.provider) {
            (Some((lead, _)), _, provider) => {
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
                sync::requeue(&mut tx, self.id, &self.plan, &progress).await?;
            }
            (None, None, _) => return Err(error),
            (None, Some(wait), _) => {
                let line = pause_line(&seat_name(&at), &wait.provider, wait.reset_at, wait.at);
                self.plan.paused = Some(pause);
                self.plan.stage = "limited".into();
                sqlx::query(
                    "UPDATE runs SET delivery=$2,status='blocked',finished_at=clock_timestamp(),
                        question=$3,question_set_aside=false,switch_requested=NULL,progress=$3,
                        resume_at=to_timestamp($4),limit_tries=$5
                     WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
                )
                .bind(self.id)
                .bind(Json(&self.plan))
                .bind(line)
                .bind(wait.at as f64)
                .bind(wait.tries)
                .fetch_one(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        self.app.private_changed_in(self.login, What::of(self.id));
        Ok(())
    }

    /// A step failed, and its model is gone: it is signed out or no longer
    /// listed. The step goes on with the next one behind it. Any other
    /// failure is returned as is.
    async fn next_default(&mut self, job: &Job, at: Step, error: anyhow::Error) -> Result<()> {
        let (primary, policy) = self.seat_policy(&at);
        let Some(policy) = policy else {
            return Err(error);
        };
        let home = job.profile.as_deref();
        if resume::stopping()
            || !(at.lead == primary || policy.fallback.leads().any(|l| *l == at.lead))
            || models::defaults::usable(self.app, self.login, home, &at.lead).await
        {
            return Err(error);
        }
        let lead = match self
            .route(job, &at.seat, at.unit, &primary, Some(policy))
            .await
        {
            Ok((lead, _)) => lead,
            Err(route) => {
                if let Some(wait) = route.downcast_ref::<crate::scheduler::VaultWait>() {
                    let pause = Pause {
                        at,
                        provider: None,
                        reset_at: None,
                        choice: Some(UNAVAILABLE.into()),
                    };
                    return self.park_for_vault(wait, Some(pause)).await;
                }
                return Err(error);
            }
        };
        if lead == at.lead {
            return Err(error);
        }
        let progress = format!(
            "{} moves to {}: {} is not available",
            seat_name(&at),
            models::defaults::name(&lead),
            models::defaults::name(&at.lead)
        );
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        self.plan.paused = Some(Pause {
            at,
            provider: None,
            reset_at: None,
            choice: Some(UNAVAILABLE.into()),
        });
        self.plan.stage = "continuing".into();
        sync::requeue(&mut tx, self.id, &self.plan, &progress).await?;
        tx.commit().await?;
        self.app.private_changed_in(self.login, What::of(self.id));
        Ok(())
    }

    async fn park_for_vault(
        &mut self,
        wait: &crate::scheduler::VaultWait,
        pause: Option<Pause>,
    ) -> Result<()> {
        let step = self.step.context("No step to queue for the vault")?;
        let mut tx = self.app.db.begin().await?;
        lock_current(self.app, &mut *tx, self.id).await?;
        if let Some(pause) = pause {
            self.plan.paused = Some(pause);
            self.plan.stage = "continuing".into();
            sqlx::query("UPDATE runs SET delivery=$2,switch_requested=NULL WHERE id=$1")
                .bind(self.id)
                .bind(Json(&self.plan))
                .execute(&mut *tx)
                .await?;
        }
        anyhow::ensure!(
            crate::scheduler::park_for_vault(&mut *tx, step, &wait.0).await?,
            "Turn stopped before it could wait for the vault"
        );
        tx.commit().await?;
        Ok(())
    }

    /// The first of a paused seat's providers to come back, and when.
    async fn first_back(&self, at: &Step, primary: &Lead, policy: Option<&Policy>) -> Result<Wait> {
        // A step that worked for a while before its limit starts the gaps over.
        let tries: i32 = sqlx::query_scalar(
            "SELECT CASE WHEN EXISTS(SELECT FROM runs s WHERE s.id=$2 AND now()-s.started_at>interval '10 minutes')
                THEN 0 ELSE limit_tries END FROM runs WHERE id=$1",
        )
        .bind(self.id)
        .bind(self.step)
        .fetch_one(&self.app.db)
        .await?;
        let mut leads = vec![at.lead.clone(), primary.clone()];
        leads.extend(policy.iter().flat_map(|p| p.fallback.leads()).cloned());
        leads.extend(
            self.pinned(&at.seat, at.unit)
                .await?
                .into_iter()
                .map(|(lead, _)| lead),
        );
        let again = now() + resume::gap(tries);
        let leads: Vec<_> = leads
            .into_iter()
            .map(|lead| (lead.clone(), self.plan.back(&lead, false)))
            .collect();
        let (on, at, reset_at) = match next(Way::MoveOn, &leads, again) {
            Next::Wait { on, at, reset, .. } => (on, at, reset),
            _ => (0, again, None),
        };
        Ok(Wait {
            provider: leads[on].0.provider.clone(),
            reset_at,
            at,
            tries: if reset_at.is_some() { 0 } else { tries + 1 },
        })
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
                "Model switch from {} ({}) to {} ({}). Continue the same conversation from the person’s messages and final answers. ",
                before.provider,
                before.model.as_deref().unwrap_or("default"),
                lead.provider,
                lead.model.as_deref().unwrap_or("default")
            );
        }
        note += if pause.choice.as_deref() == Some(UNAVAILABLE) {
            "The previous turn on this step stopped when its model was no longer available. Its edits are in this working copy. Inspect them and continue the same task.\n"
        } else if pause.provider.is_some() {
            "The previous turn on this step stopped at a usage limit. Its edits are in this working copy. Inspect them and continue the same task.\n"
        } else {
            "The person stopped the previous turn on this step to switch models. Its edits are in this working copy. Inspect them and continue the same task.\n"
        };
        note
    }
}

/// Whether a new model for this seat is what the paused step waits for.
pub(crate) fn waiting_seat(plan: &Plan, seat: &str, unit: Option<usize>) -> bool {
    plan.stage == "limited"
        && plan
            .paused
            .as_ref()
            .is_some_and(|p| p.at.seat == seat && (unit.is_none() || unit == p.at.unit))
}

/// A person, or the planner for them, gave the paused seat another model.
/// It goes on as soon as its chat is free (`wake`), and the limit of the
/// picked model's provider no longer holds it back.
pub(crate) async fn go_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    plan: &mut Plan,
    lead: &Lead,
) -> sqlx::Result<()> {
    if let Some(pause) = plan.paused.as_mut() {
        pause.choice = Some("continue".into());
    }
    let meter = lead.meter();
    plan.limits.retain(|m| m.provider != meter);
    sqlx::query(
        "UPDATE runs SET delivery=$2,question=NULL,resume_at=now(),progress=$3
         WHERE id=$1 AND status='blocked'",
    )
    .bind(id)
    .bind(Json(&*plan))
    .bind(format!(
        "Queued to continue on {}",
        provider_name(&lead.provider)
    ))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Put work paused at a limit back in the queue when its time has come: one
/// at a time, a little apart, the longest waiting first. A new message
/// already ended a single turn's wait. Reviewed work goes on beside questions
/// asked in its chat, only not past newer editing work. Without a known
/// reset, a fresh reading below the limit is as good.
pub(crate) async fn wake(app: &App) -> sqlx::Result<std::time::Duration> {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let apart = LAST
        .lock()
        .expect("last limit reset")
        .is_none_or(|at| at.elapsed() >= resume::APART);
    let woke = sqlx::query_as::<_, (Uuid, bool)>(
        "WITH due AS (
            SELECT r.id,coalesce(r.delivery#>>'{paused,choice}'='continue',false) AS picked
            FROM runs r JOIN conversations c ON c.id=r.conversation_id
            WHERE r.resume_at IS NOT NULL AND r.status='blocked' AND NOT r.cancel_requested
              AND (r.resume_at<=now() OR (r.finished_at<now()-interval '5 minutes'
                AND coalesce(r.limited->>'reset_at',r.delivery#>>'{paused,reset_at}') IS NULL
                AND EXISTS (SELECT FROM rate_windows w WHERE w.login=c.owner_login
                    AND w.provider=coalesce(r.limited->>'provider',r.delivery#>>'{paused,provider}')
                    AND w.checked_at>r.finished_at+interval '5 minutes' HAVING bool_and(w.used<100))))
              AND ($1 OR r.delivery#>>'{paused,choice}'='continue')
              AND NOT EXISTS (SELECT FROM runs o WHERE o.conversation_id=r.conversation_id
                  AND o.parent_run IS NULL AND (o.status IN ('queued','running')
                    OR (r.delivery IS NOT NULL AND o.kind<>'ask' AND (o.created_at,o.id)>(r.created_at,r.id))))
              AND (r.feature_id IS NULL OR r.kind<>'sprint' OR NOT EXISTS (SELECT FROM runs o
                  WHERE o.feature_id=r.feature_id AND o.kind='sprint' AND o.status IN ('queued','running')))
            ORDER BY picked DESC,r.resume_at,r.created_at,r.id LIMIT 1 FOR UPDATE OF r SKIP LOCKED
         )
         UPDATE runs r SET status='queued',finished_at=NULL,question=NULL,
            resume=CASE WHEN r.delivery IS NULL THEN 'limit' END,
            progress=CASE WHEN due.picked THEN r.progress ELSE 'Queued to continue after the usage limit reset' END,
            delivery=CASE WHEN r.delivery IS NOT NULL THEN r.delivery||jsonb_build_object('stage','continuing',
                'paused',(r.delivery->'paused')||jsonb_build_object('choice',CASE WHEN due.picked THEN 'continue' ELSE 'reset' END),
                'limits',coalesce((SELECT jsonb_agg(m) FROM jsonb_array_elements(r.delivery->'limits') m
                    WHERE m->>'reset_at' IS NOT NULL),'[]')) END
         FROM due WHERE r.id=due.id RETURNING r.id,due.picked",
    )
    .bind(apart)
    .fetch_optional(&app.db)
    .await?;
    let Some((id, picked)) = woke else {
        // One that is due waits for other work in its chat, or its turn.
        let next: Option<f64> = sqlx::query_scalar(
            "SELECT extract(epoch FROM min(resume_at)-now())::float8 FROM runs
             WHERE resume_at IS NOT NULL AND status='blocked' AND NOT cancel_requested",
        )
        .fetch_one(&app.db)
        .await?;
        return Ok(until(next, if apart { LOOK } else { resume::APART }));
    };
    if !picked {
        *LAST.lock().expect("last limit reset") = Some(std::time::Instant::now());
    }
    app.changed_in(What::of(id).on(About::Queue));
    Ok(resume::APART)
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
pub(crate) async fn listed(app: &App, login: &str, run: Uuid, lead: &Lead) -> Api<()> {
    let provider: &'static str = match lead.provider.as_str() {
        "claude" => "claude",
        "codex" => "codex",
        "opencode" => return opencode_listed(app, login, run, lead).await,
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

async fn opencode_listed(app: &App, login: &str, run: Uuid, lead: &Lead) -> Api<()> {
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
    if let Some(effort) = &lead.effort {
        let levels = crate::runner::opencode::levels(&app.cfg, login).await;
        if !levels.get(model).is_some_and(|l| l.contains(effort)) {
            return Err(bad("Pick an effort level this model lists."));
        }
    }
    Ok(())
}

/// The seat a running delivery stage belongs to, if a model runs it.
pub(super) fn stage_seat(stage: &str) -> Option<&'static str> {
    match stage {
        "planning" | "correcting" | "concluding" => Some("PLN"),
        "development" | "repair" => Some("DEV"),
        "review" | "verifying" => Some("REV"),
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
    listed(&app, &login, id, &lead).await?;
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
    let Some((Json(mut plan), status, _)) = row else {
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
    if waiting_seat(&plan, &request.role, request.unit) {
        go_on(&mut tx, id, &mut plan, &lead).await?;
    }
    let mut stopped = Vec::new();
    if plan.side_by_side() && request.role != "PLN" {
        stopped = parallel::forward(&mut tx, id, &request.role, request.unit, &lead, request.now)
            .await?
            .0;
    }
    tx.commit().await?;
    if stopping {
        stopped.push(id);
    }
    for id in &stopped {
        crate::scheduler::interrupt(*id);
    }
    app.changed_in(What::of(id).on(About::Queue));
    Ok(axum::Json(
        json!({"ok":true,"stopping":!stopped.is_empty()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LimitAnswer {
    /// continue, wait or close a chat at an offer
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
    if answer.choice == "close" && answer.pick.is_none() {
        return crate::files::retention::close_offer(&app, &login, id).await;
    }
    if !matches!(
        (answer.choice.as_str(), &answer.pick),
        ("continue", Some(_)) | ("wait", None)
    ) {
        return Err(bad(
            "Continue with a model from the list, or wait for the reset.",
        ));
    }
    let lead = answer.pick.map(Pick::lead);
    if let Some(done) = resume::answer(&app, &login, id, lead.as_ref()).await? {
        return Ok(axum::Json(done));
    }
    let lead = match lead {
        Some(lead) => {
            listed(&app, &login, id, &lead).await?;
            Some(lead)
        }
        None => None,
    };
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, (Json<Plan>, Option<Uuid>, String)>(
        "SELECT r.delivery,r.feature_id,r.kind FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='blocked' AND NOT r.cancel_requested
           AND r.delivery->>'stage'='limited'
           AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id AND newer.kind<>'ask'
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
    let Some(pause) = plan.paused.as_mut() else {
        return Err(crate::conflict("This step is no longer paused."));
    };
    let Some(lead) = lead else {
        pause.choice = Some("wait".into());
        sqlx::query("UPDATE runs SET delivery=$2 WHERE id=$1")
            .bind(id)
            .bind(Json(&plan))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        app.changed_in(What::of(id).on(About::Queue));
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
    go_on(&mut tx, id, &mut plan, &lead).await?;
    tx.commit().await?;
    app.changed_in(What::of(id).on(About::Queue));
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
        assert_eq!(seat_name(&step(None)), "DEV");
        let seat = seat_name(&step(Some(2)));
        let line = pause_line(&seat, "claude", Some(now() + 600), 0);
        assert!(line.starts_with("DEV unit 2 paused: Claude Code usage limit until "));
        assert!(line.contains(" UTC. ") && !line.contains('\n'));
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
        assert!(plan.marked("claude").is_none() && plan.continuing().is_none());
        plan.limits.push(Mark {
            provider: "claude".into(),
            reset_at: Some(now() - 1),
        });
        assert!(plan.marked("claude").is_none());
        plan.limits.push(Mark {
            provider: "claude".into(),
            reset_at: None,
        });
        assert!(plan.marked("claude").is_some() && plan.marked("codex").is_none());
        // Two OpenCode keys are two allowances.
        let key = |model: &str| Lead {
            provider: "opencode".into(),
            model: Some(model.into()),
            effort: None,
        };
        plan.limits.push(Mark {
            provider: key("one/flash").meter(),
            reset_at: None,
        });
        assert!(plan.limited(&key("one/pro")).is_some());
        assert!(plan.limited(&key("two/flash")).is_none());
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
