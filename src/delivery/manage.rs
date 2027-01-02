//! Managing work that runs: pause and resume it or one of its units, change
//! what starts first, go on without a unit, cancel it, tell DEV something. The person does it on its
//! card; the planner on the person's word in its chat (`routes`). A pause
//! never cuts a turn off, and nothing here changes the spec or allows a merge.
use super::{Escalation, Next, Plan, Verdict, limits, sync};
use crate::{
    Api, App,
    api::Turn,
    auth::Operator,
    bad,
    changes::{About, What},
    conflict,
    marks::Args,
    models::Selection,
    questions,
};
use axum::{
    Extension, Json,
    extract::{Path, State as Shared},
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// One thing the planner does to a sprint on the person's word.
pub(super) enum Act {
    Pause {
        sprint: i32,
        unit: Option<i32>,
    },
    Resume {
        sprint: i32,
        unit: Option<i32>,
    },
    Order {
        sprint: i32,
        units: Vec<i32>,
    },
    Skip {
        sprint: i32,
        unit: i32,
    },
    Cancel {
        sprint: i32,
    },
    Tell {
        sprint: i32,
        unit: Option<i32>,
        text: String,
        /// The open question this answers, such as "Q57". Left out, it is a
        /// message like any other.
        question: Option<String>,
    },
}

impl Act {
    /// `sc sprint` with one of these words.
    pub(super) fn read(word: &str, args: &mut Args) -> Result<Self, String> {
        let unit = args.count("unit")?;
        let question = args.option("question")?;
        let sprint = args.id("the number of the work")?;
        let act = match word {
            "pause" => Self::Pause { sprint, unit },
            "resume" => Self::Resume { sprint, unit },
            "order" => {
                let mut units = vec![args.id("the units in their order")?];
                while let Some(unit) = args.next() {
                    units.push(unit.parse().map_err(|_| format!("“{unit}” is no unit."))?);
                }
                Self::Order { sprint, units }
            }
            "skip" => Self::Skip {
                sprint,
                unit: args.id("the unit to leave out")?,
            },
            "cancel" => Self::Cancel { sprint },
            "tell" => Self::Tell {
                sprint,
                unit,
                text: args.text("what DEV should hear")?,
                question: question.clone(),
            },
            _ => return Err(format!("sc sprint has no “{word}”.")),
        };
        if unit.is_some()
            && matches!(
                act,
                Self::Order { .. } | Self::Skip { .. } | Self::Cancel { .. }
            )
            || question.is_some() && !matches!(act, Self::Tell { .. })
        {
            return Err(format!("sc sprint {word} does not take that option."));
        }
        args.end()?;
        Ok(act)
    }

    pub(super) fn sprint(&self) -> i32 {
        match self {
            Self::Pause { sprint, .. }
            | Self::Resume { sprint, .. }
            | Self::Order { sprint, .. }
            | Self::Skip { sprint, .. }
            | Self::Cancel { sprint }
            | Self::Tell { sprint, .. } => *sprint,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hold {
    paused: bool,
    #[serde(default)]
    unit: Option<i32>,
}

/// The person's own pause on the card, for a mini-sprint too.
pub(crate) async fn set_hold(
    Shared(app): Shared<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(wish): Json<Hold>,
) -> Api {
    hold(&app, &login, id, wish.unit, wish.paused).await?;
    Ok(Json(json!({"ok":true,"paused":wish.paused})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Skip {
    unit: i32,
}

/// "Go on without it" on a unit that is stuck.
pub(crate) async fn set_skip(
    Shared(app): Shared<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(wish): Json<Skip>,
) -> Api {
    let out = skip(&app, &login, id, wish.unit).await?;
    Ok(Json(json!({"ok":true,"units":out})))
}

/// The person's unfinished work, its row held. Blocked work goes on only at a
/// usage limit or after its review rounds. A whole-work resume can also lift
/// the pause on a verified run's open pull request.
async fn mine(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    id: Uuid,
    resuming: bool,
) -> sqlx::Result<Option<bool>> {
    sqlx::query_scalar(
        "SELECT coalesce(r.delivery->>'parallel'='true',false) FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.conducted AND NOT r.cancel_requested
           AND (r.status IN ('queued','running') OR (r.status='blocked'
                AND (r.delivery->>'stage' IN ('limited','escalated') OR r.question IS NULL))
                OR ($3 AND r.status='verified' AND r.on_hold AND (
                    EXISTS(SELECT FROM pull_requests p WHERE p.run_id=r.id AND p.state='open')
                    OR EXISTS(SELECT FROM draft_pulls d WHERE d.run_id=r.id AND d.note LIKE 'Draft PR waiting · %'))))
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(login)
    .bind(resuming)
    .fetch_optional(&mut **tx)
    .await
}

const ENDED: &str = "This work has ended or is no longer yours.";
const IN_TURN: &str = "Its units share one checkout and run one after another. Pause the whole sprint, or change the order.";

pub(crate) async fn hold(app: &App, login: &str, id: Uuid, unit: Option<i32>, on: bool) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let Some(side_by_side) = mine(&mut tx, login, id, !on && unit.is_none()).await? else {
        return Err(conflict(ENDED));
    };
    let changed = match unit {
        None => sqlx::query("UPDATE runs SET on_hold=$2 WHERE id=$1")
            .bind(id)
            .bind(on),
        Some(_) if !side_by_side => return Err(conflict(IN_TURN)),
        Some(unit) => sqlx::query(
            "UPDATE work_items SET on_hold=$2 WHERE run_id=$1 AND unit=$3 AND state<>'done' AND landed IS NULL",
        )
        .bind(id)
        .bind(on)
        .bind(unit),
    }
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(conflict("That unit is done or not in this sprint."));
    }
    if !on
        && unit.is_none()
        && sqlx::query_scalar::<_, bool>(
            "SELECT status='blocked' AND question IS NULL AND resume_at IS NULL
                AND delivery->>'stage' NOT IN ('limited','escalated') FROM runs WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    {
        go_on(&mut tx, id).await?;
        crate::standstill::close(&mut tx, id, &crate::standstill::HOST_FAILURE).await?;
    }
    // Pausing holds allowed merges too, without revoking them. Mark open
    // pull requests due so a pause or resume is seen by the merge pass now.
    sqlx::query(
        "UPDATE pull_requests SET merge_next_at=now() WHERE state='open' AND
            (run_id=$1 OR run_id IN (SELECT id FROM runs WHERE sprint_run=$1))",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if !on && unit.is_none() {
        crate::github::draft::again(&mut *tx, id).await?;
    }
    tx.commit().await?;
    app.private_changed_in(login, What::of(id));
    crate::conductor::parallel::wake();
    crate::scheduler::wake();
    crate::github::draft::wake();
    crate::github::merge::wake();
    Ok(())
}

/// Go on without a unit and what needs it: the sprint no longer waits for
/// them, and its report says they were left out. Returns those units.
pub(super) async fn skip(app: &App, login: &str, id: Uuid, unit: i32) -> Api<Vec<i32>> {
    let mut tx = app.db.begin().await?;
    if mine(&mut tx, login, id, false).await? != Some(true) {
        return Err(conflict(
            "Only a sprint whose units run side by side can go on without one.",
        ));
    }
    let (out, stopping) = leave_out(&mut tx, id, unit).await?;
    crate::standstill::close(&mut tx, id, &crate::standstill::STOPPED_UNIT).await?;
    tx.commit().await?;
    for run in stopping {
        crate::scheduler::interrupt(run);
    }
    app.changed_in(What::of(id).on(About::Queue));
    crate::conductor::parallel::wake();
    crate::scheduler::wake();
    Ok(out)
}

/// The same operation from a standstill, committed with its answer.
pub(crate) async fn leave_out(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    unit: i32,
) -> Api<(Vec<i32>, Vec<Uuid>)> {
    let rows = sqlx::query_as::<_, (i32, Vec<i32>, bool, bool, Option<Uuid>)>(
        "SELECT w.unit,w.requires,w.state='done' OR w.landed IS NOT NULL,w.kind='build' AND NOT w.skipped,w.unit_run
         FROM work_items w WHERE w.run_id=$1 ORDER BY w.unit FOR UPDATE OF w",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    if !rows.iter().any(|r| r.0 == unit && !r.2) {
        return Err(conflict("That unit is done or not in this sprint."));
    }
    let needs: Vec<_> = rows.iter().map(|r| (r.0, r.1.as_slice())).collect();
    let out = with_what_needs(&needs, unit);
    if !rows.iter().any(|r| r.3 && !out.contains(&r.0)) {
        return Err(conflict(
            "That leaves nothing to build. Cancel the sprint instead.",
        ));
    }
    sqlx::query(
        "UPDATE work_items SET skipped=true,waits='Left out',state='done',ended_ms=coalesce(ended_ms,run_ms(clock_timestamp()))
         WHERE run_id=$1 AND unit=ANY($2) AND state<>'done' AND landed IS NULL",
    )
    .bind(id)
    .bind(&out)
    .execute(&mut **tx)
    .await?;
    let runs: Vec<Uuid> = rows
        .iter()
        .filter(|r| out.contains(&r.0) && !r.2)
        .filter_map(|r| r.4)
        .collect();
    let stopping: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE runs SET cancel_requested=true,question=NULL,
            status=CASE status WHEN 'running' THEN 'running' ELSE 'cancelled' END,
            progress=CASE status WHEN 'running' THEN 'Stopping…' ELSE 'Left out of the sprint' END,
            finished_at=CASE status WHEN 'running' THEN finished_at ELSE now() END
         WHERE id=ANY($1) AND status IN ('queued','running','blocked') AND NOT cancel_requested
         RETURNING id",
    )
    .bind(&runs)
    .fetch_all(&mut **tx)
    .await?;
    Ok((out, stopping))
}

/// Older editing steps saved a partial round when a command timed out.
pub(crate) async fn resume_command(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE runs SET delivery=jsonb_set(delivery,'{rounds}',(delivery->'rounds')-(-1))
         WHERE id=$1 AND delivery->>'stage'='blocked'
           AND delivery#>>'{rounds,-1,check}'='blocked'
           AND delivery#>>'{rounds,-1,verdict}' IS NULL",
    )
    .bind(run)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Resume this run, not a new build in the same chat. A terminal verdict
/// would otherwise just queue Settle again. A person's go authorizes one
/// repair, not a change to the automatic repair setting.
pub(crate) async fn go_on(tx: &mut Transaction<'_, Postgres>, run: Uuid) -> sqlx::Result<()> {
    let sqlx::types::Json(mut plan) = sqlx::query_scalar::<_, sqlx::types::Json<Plan>>(
        "SELECT delivery FROM runs WHERE id=$1 AND status IN ('blocked','failed','cancelled')
           AND question IS NULL FOR UPDATE",
    )
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    if plan.merging() {
        let refusal: Option<sqlx::types::Json<Vec<crate::github::boundary::Finding>>> =
            sqlx::query_scalar("SELECT findings FROM github_refusals WHERE run_id=$1")
                .bind(run)
                .fetch_optional(&mut **tx)
                .await?;
        if let Some(sqlx::types::Json(findings)) = refusal.filter(|_| !plan.rounds.is_empty()) {
            let round = plan.rounds.len();
            plan.escalations.push(Escalation::gone(
                round,
                crate::github::boundary::note(&findings).into(),
                false,
            ));
            plan.continued_after = plan.counted(round - 1);
            plan.stage = "resuming".into();
        } else {
            sqlx::query(
                "UPDATE runs SET status='running',finished_at=NULL,cancel_requested=false,
                    on_hold=false,interrupted=false,progress='Opening the pull request' WHERE id=$1",
            ).bind(run).execute(&mut **tx).await?;
            crate::github::draft::again(&mut **tx, run).await?;
            return Ok(());
        }
    }
    // A check the runner could not perform is not evidence for REV.
    if let Some(last) = plan.rounds.last_mut()
        && ((last.check == "blocked" && last.assessment.is_none())
            || (last.check == "unavailable"
                && (plan.maintenance_base.is_some()
                    || (plan.live_drive.is_some() && last.drive.is_none()))))
    {
        last.check = "pending".into();
        last.assessment = None;
        plan.paused = None;
        plan.ending = None;
    } else if plan.next() == Some(Next::Settle)
        && plan.ending.is_none()
        && let Some(last) = plan.rounds.last()
        && let Some(review) = &last.assessment
    {
        let round = plan.rounds.len();
        if plan.stage == "changes_requested" || review.verdict == Verdict::ChangesRequested {
            plan.escalations
                .push(Escalation::gone(round, review.objections(), false));
            plan.continued_after = plan.counted(round - 1);
            plan.stage = "resuming".into();
        } else if review.verdict != Verdict::Approved || !plan.checks_allow_approval(last) {
            // Have REV look again at the saved tree, with its check intact.
            plan.paused = Some(limits::Pause {
                at: limits::Step {
                    seat: "REV".into(),
                    unit: None,
                    step: "review".into(),
                    round: round - 1,
                    lead: plan.reviewer.clone(),
                },
                provider: None,
                reset_at: None,
                choice: Some("continue".into()),
            });
            plan.stage = "continuing".into();
        }
    }
    sqlx::query(
        "UPDATE runs SET cancel_requested=false,on_hold=false,interrupted=false WHERE id=$1",
    )
    .bind(run)
    .execute(&mut **tx)
    .await?;
    sync::requeue(tx, run, &plan, "Queued to continue").await?;
    Ok(())
}

/// A unit with every unit that builds on it, directly or not.
pub(crate) fn with_what_needs(units: &[(i32, &[i32])], unit: i32) -> Vec<i32> {
    let mut out = vec![unit];
    while let Some((next, _)) = units
        .iter()
        .find(|(u, needs)| !out.contains(u) && needs.iter().any(|n| out.contains(n)))
    {
        out.push(*next);
    }
    out.sort_unstable();
    out
}

/// Put `first` before the other units that have not started, as far as what
/// each needs allows. Returns the order they start in now.
pub(super) async fn order(app: &App, login: &str, id: Uuid, first: &[i32]) -> Api<Vec<i32>> {
    let mut tx = app.db.begin().await?;
    if mine(&mut tx, login, id, false).await?.is_none() {
        return Err(conflict(ENDED));
    }
    let rows = sqlx::query_as::<_, (i32, i32, Vec<i32>)>(
        // Launched units that still wait for a seat have not started either.
        "SELECT w.unit,w.position,w.requires FROM work_items w LEFT JOIN runs u ON u.id=w.unit_run
         WHERE w.run_id=$1 AND ((u.status='queued' AND u.started_at IS NULL)
             OR (w.state='pending' AND w.unit_run IS NULL AND NOT EXISTS(
                 SELECT FROM runs s WHERE s.item_id=w.id AND s.status IN ('queued','running'))))
         ORDER BY w.position FOR UPDATE OF w",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    if first.is_empty()
        || !first
            .iter()
            .all(|u| rows.iter().any(|(unit, ..)| unit == u))
    {
        return Err(conflict(
            "Only units that have not started can change places.",
        ));
    }
    let waiting: Vec<_> = rows
        .iter()
        .map(|(unit, _, needs)| (*unit, needs.as_slice()))
        .collect();
    let now = arrange(&waiting, first);
    for (unit, (_, position, _)) in now.iter().zip(&rows) {
        sqlx::query("UPDATE work_items SET position=$3 WHERE run_id=$1 AND unit=$2")
            .bind(id)
            .bind(unit)
            .bind(position)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.private_changed_in(login, What::of(id));
    crate::conductor::parallel::wake();
    crate::scheduler::wake();
    Ok(now)
}

/// The waiting units, `first` ahead where nothing they need stands behind.
fn arrange(waiting: &[(i32, &[i32])], first: &[i32]) -> Vec<i32> {
    let mut wish: Vec<(i32, &[i32])> = first
        .iter()
        .filter_map(|u| waiting.iter().find(|(unit, _)| unit == u))
        .copied()
        .collect();
    wish.extend(waiting.iter().filter(|(unit, _)| !first.contains(unit)));
    let mut now: Vec<i32> = Vec::new();
    while now.len() < waiting.len() {
        let next = wish.iter().find(|(unit, needs)| {
            !now.contains(unit)
                && needs
                    .iter()
                    .all(|n| now.contains(n) || !waiting.iter().any(|(unit, _)| unit == n))
        });
        // PLN's plan has no circles.
        let Some((unit, _)) = next else { break };
        now.push(*unit);
    }
    now
}

/// The run a message for a unit goes to, and what it is doing.
#[derive(sqlx::FromRow)]
struct Listener {
    run: Uuid,
    status: String,
    stage: Option<String>,
    open: bool,
    active: Option<i32>,
    /// None for a quick fix, which has no review rounds.
    round: Option<i32>,
    part: bool,
    project: Uuid,
    chat: Uuid,
    workload: Option<String>,
    delivery: Option<sqlx::types::Json<Plan>>,
    held: bool,
}

const LISTENER: &str = "SELECT u.id AS run,u.status,u.delivery->>'stage' AS stage,u.input_open AS open,
        (u.delivery->>'active_unit')::int AS active,jsonb_array_length(u.delivery->'rounds')+1 AS round,
        u.sprint_run IS NOT NULL AS part,c.project_id AS project,c.id AS chat,u.workload,u.delivery,
        EXISTS(SELECT FROM run_questions WHERE run_id=u.id AND status='pending') AS held
     FROM runs r JOIN conversations o ON o.id=r.conversation_id
     JOIN members m ON m.project_id=o.project_id AND m.login=o.owner_login
     LEFT JOIN work_items w ON w.run_id=r.id AND w.unit=$3
     JOIN runs u ON u.id=CASE WHEN $3 IS NULL OR r.delivery->>'parallel' IS NULL THEN r.id ELSE w.unit_run END
     JOIN conversations c ON c.id=u.conversation_id
     WHERE r.id=$1 AND o.owner_login=$2 AND NOT r.cancel_requested";

async fn listener(app: &App, login: &str, id: Uuid, unit: Option<i32>) -> Api<Option<Listener>> {
    Ok(sqlx::query_as(LISTENER)
        .bind(id)
        .bind(login)
        .bind(unit)
        .fetch_optional(&app.db)
        .await?)
}

/// Pass a message on to DEV, marked as not the person's own writing: as the
/// answer to the open question PLN names, into the turn that runs, or as a
/// new turn of a unit that stopped.
pub(super) async fn tell(
    app: &App,
    login: &str,
    id: Uuid,
    unit: Option<i32>,
    text: &str,
    question: Option<&str>,
) -> Api<&'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err(bad("Say what DEV should hear."));
    }
    let Some(to) = listener(app, login, id, unit).await? else {
        return Err(conflict("That unit has not started."));
    };
    if unit.is_some() && !to.part && to.active != unit {
        return Err(conflict("DEV is not on that unit now."));
    }
    if to.held {
        return Err(conflict(
            "Only you can allow a command. Answer it in its chat.",
        ));
    }
    if let Some(question) = question {
        questions::pass_on(app, login, to.run, &json!(question), text).await?;
        return Ok("DEV has your answer.");
    }
    if to.status == "running" && to.open {
        let update = crate::steering::Update::now(text, to.stage, to.round, to.active);
        let none = axum::http::HeaderMap::new();
        let me = Extension(Operator(login.to_owned()));
        let _ = crate::steering::send(Shared(app.clone()), me, Path(to.run), none, Json(update))
            .await?;
        return Ok("DEV gets it in the turn that runs now.");
    }
    match (to.status.as_str(), to.stage.as_deref()) {
        ("queued" | "running", _) => Err(conflict(
            "DEV is not in a turn there right now. Say it again when it is.",
        )),
        (_, Some("escalated")) => Err(conflict(
            "It waits for the person's decision: keep going (resume) or cancel it.",
        )),
        (_, Some("limited")) => Err(conflict(
            "It is paused at a usage limit. Another model lets it go on.",
        )),
        ("blocked" | "failed" | "cancelled", _) if to.part => {
            let plan = to.delivery.ok_or_else(|| conflict("Reply in its chat."))?.0;
            let turn = Turn::follow_up(
                to.chat,
                "build".into(),
                format!("{text}\n\n(Passed on by PLN.)"),
                Selection::continuing(to.workload.unwrap_or_else(|| "medium".into()), to.run),
            )
            .reviewed(Selection::medium(Some(plan.reviewer)))
            .on_terms(plan.repairs, plan.yolo, plan.live_drive.is_some());
            let mut tx = app.db.begin().await?;
            let _ =
                crate::api::enqueue(app, &mut tx, to.project, login, turn, Uuid::new_v4()).await?;
            tx.commit().await?;
            app.changed_in(What::project(to.project).on(About::Queue));
            crate::scheduler::wake();
            Ok("DEV goes on with it in its chat.")
        }
        _ => Err(conflict("Reply in its chat.")),
    }
}

/// Resume: lift the pause, and let work that waits after its review rounds
/// keep going.
pub(super) async fn resume(app: &App, login: &str, id: Uuid, unit: Option<i32>) -> Api<()> {
    hold(app, login, id, unit, false).await?;
    if unit.is_none() && !sqlx::query_scalar::<_, bool>(
        "SELECT coalesce(status='blocked' AND delivery->>'stage'='escalated',false) FROM runs WHERE id=$1",
    ).bind(id).fetch_one(&app.db).await? {
        return Ok(());
    }
    let Some(to) = listener(app, login, id, unit).await? else {
        return Ok(());
    };
    if to.status == "blocked"
        && let Some(round) = to.delivery.and_then(|plan| plan.0.open_escalation())
    {
        super::escalation::go(app, login, to.run, round).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_order_keeps_what_each_unit_needs() {
        // 2 needs 1, 4 needs 3; unit 9 is done or running already.
        let waiting: [(i32, &[i32]); 4] = [(1, &[]), (2, &[1]), (3, &[9]), (4, &[3])];
        assert_eq!(arrange(&waiting, &[3]), [3, 1, 2, 4]);
        assert_eq!(arrange(&waiting, &[4, 2]), [1, 2, 3, 4]);
        assert_eq!(arrange(&waiting, &[4, 3, 2, 1]), [3, 4, 1, 2]);
        assert_eq!(arrange(&waiting, &[]), [1, 2, 3, 4]);
    }

    #[test]
    fn leaving_a_unit_out_takes_what_builds_on_it() {
        let units: [(i32, &[i32]); 5] = [(1, &[]), (2, &[1]), (3, &[]), (4, &[3, 2]), (5, &[3])];
        assert_eq!(with_what_needs(&units, 1), [1, 2, 4]);
        assert_eq!(with_what_needs(&units, 5), [5]);
    }

    #[test]
    fn an_act_names_its_sprint_and_nothing_else() {
        let act = |words: &[&str]| {
            let mut args = Args::new(words[1..].iter().map(|w| w.to_string()));
            Act::read(words[0], &mut args)
        };
        assert_eq!(act(&["pause", "3"]).unwrap().sprint(), 3);
        assert_eq!(act(&["cancel", "#3"]).unwrap().sprint(), 3);
        assert!(act(&["tell", "3", "EUR please", "--unit", "2"]).is_ok());
        assert!(act(&["tell", "3", "EUR", "--question", "Q57"]).is_ok());
        assert!(
            matches!(act(&["order", "3", "2", "1"]), Ok(Act::Order { units, .. }) if units == [2, 1])
        );
        for bad in [
            &["merge", "3"][..],
            &["pause"],
            &["order", "3"],
            &["skip", "3"],
            &["cancel", "3", "--unit", "2"],
            &["pause", "3", "4"],
        ] {
            assert!(act(bad).is_err(), "{bad:?}");
        }
    }
}
