//! Per-assignment evidence and AI execution wall time. One dispatch freezes the
//! history available to every subsequent estimate, including any repairs.
use crate::{Api, App, auth::Operator};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

type Sample = (i64, i64, Value, bool);
pub(crate) const MIN_SAMPLES: usize = 5;

// Keep every recorded timestamp on the wall clock. Only subtract the
// intersection with each measured interval, including for later forecasts.
#[derive(Default)]
struct Waits {
    spans: Vec<(i64, i64)>,
    pending: Option<(i64, i64)>,
}

impl Waits {
    fn read(data: &Value, dispatch: Option<i64>, finish: Option<i64>) -> Self {
        let mut waits = Self::default();
        let Some(dispatch) = dispatch else {
            return waits;
        };
        for span in data.as_array().into_iter().flatten() {
            let (Some(a), Some(b)) = (span[0].as_i64(), span[1].as_i64()) else {
                continue;
            };
            let start = a.max(dispatch);
            let end = b.min(finish.unwrap_or(i64::MAX));
            if start < 0 || end < start {
                continue;
            }
            if finish.is_none()
                && let Some(expiry) = span[2].as_i64().filter(|&t| t > end)
            {
                waits.pending = Some((end, expiry));
            }
            // Receipts are ordered by opening time. A repeated or overlapping
            // timestamp must never make the execution clock run backwards.
            if let Some(last) = waits.spans.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else {
                waits.spans.push((start, end));
            }
        }
        waits
    }

    fn clock(clock: &Value) -> Self {
        Self::read(
            &clock["waits"],
            clock["started_ms"].as_i64(),
            clock["ended_ms"].as_i64(),
        )
    }

    fn between(&self, from: i64, to: i64) -> i64 {
        self.spans
            .iter()
            .map(|&(a, b)| b.min(to).saturating_sub(a.max(from)).max(0))
            .sum()
    }

    fn active(&self, from: i64, to: i64) -> Option<i64> {
        let elapsed = to.checked_sub(from)?;
        (elapsed > 0).then(|| elapsed - self.between(from, to))
    }

    fn annotate(&self, row: &mut Value, origin: &str, until: Option<i64>) {
        if let Some(from) = row[origin].as_i64() {
            let ms = self.between(from, until.unwrap_or(i64::MAX));
            if ms > 0 {
                row["wait_ms"] = json!(ms);
            }
        }
    }
}

// A dependency can point forward in PLN's list. The host records the
// execution order independently of those stable unit numbers.
pub(crate) fn ordered_units(delivery: &Value) -> Vec<&Value> {
    let mut units: Vec<_> = delivery["units"].as_array().into_iter().flatten().collect();
    units.sort_by_key(|unit| unit["order"].as_u64());
    units
}

// Only compare a unit start to the same position in the same sequence of
// work, e.g. the second turn in report → build → build. No free text enters
// a forecast, and this is separate from PLN's development1 handoff clock.
fn unit_key(units: &[&Value], index: usize) -> String {
    let kinds: String = units
        .iter()
        .map(|unit| if unit["kind"] == "report" { 'r' } else { 'b' })
        .collect();
    format!("unit_{kinds}_{}", index + 1)
}

// An empirical central range. Trim a fifth of observations at each end. A
// smaller sample is context only, never a promised finish time. Units are ms.
fn band(mut times: Vec<i64>, mixed: bool) -> Value {
    let n = times.len();
    if n < MIN_SAMPLES {
        return Value::Null;
    }
    times.sort_unstable();
    json!({"low_ms":times[n/5], "high_ms":times[n-n/5-1], "samples":n, "mixed_routes":mixed})
}

fn learn(samples: Vec<Sample>) -> Value {
    // The query prefers matching routes, then recency. Keep a sparse exact
    // sample unless relaxing the model route produces a usable range.
    let mut samples = samples
        .into_iter()
        .filter_map(|(start, end, marks, exact)| {
            let waits = Waits::read(&marks["waits"], Some(start), Some(end));
            let elapsed = waits.active(start, end).filter(|ms| *ms > 0)?;
            Some((start, end, marks, exact, waits, elapsed))
        })
        .collect::<Vec<_>>();
    let exact = samples.partition_point(|sample| sample.3);
    if exact >= MIN_SAMPLES || (exact > 0 && samples.len() < MIN_SAMPLES) {
        samples.truncate(exact);
    }
    let mixed = samples.len() > exact;
    samples.sort_unstable_by_key(|sample| std::cmp::Reverse(sample.1));
    let mut total = Vec::new();
    let mut remaining = BTreeMap::<String, Vec<i64>>::new();
    for (start, end, marks, _, waits, ms) in &samples {
        total.push(*ms);
        let mut record = |stage: String, at: &Value| {
            if let Some(at) = at.as_i64()
                && at >= *start
                && let Some(ms) = waits.active(at, *end).filter(|ms| *ms > 0)
            {
                remaining.entry(stage).or_default().push(ms);
            }
        };
        if let Some(events) = marks.as_object() {
            for (stage, at) in events {
                record(stage.clone(), at);
            }
        }
        let units = ordered_units(marks);
        for (i, unit) in units.iter().enumerate() {
            record(unit_key(&units, i), &unit["started_ms"]);
        }
    }
    let stages: BTreeMap<_, _> = remaining
        .into_iter()
        .filter(|(_, times)| times.len() >= MIN_SAMPLES)
        .map(|(key, times)| (key, band(times, mixed)))
        .collect();
    json!({"samples":total.len(), "last_seconds":total.first().map(|ms| seconds(*ms)),
        "mixed_routes":mixed,"initial":band(total, mixed), "remaining":stages})
}

// Keep the learning sample and Timing panel on the same definition of a
// measured success, even if a unit receipt is incomplete.
fn timed(query: &str) -> String {
    format!(
        "WITH measured AS (
            SELECT t.* FROM timed_deliveries t
            -- A sprint with units side by side waits for them, and for people with them.
            WHERE t.delivery->>'parallel' IS NULL AND t.delivery->>'branch' IS NULL AND NOT EXISTS (
              SELECT FROM jsonb_array_elements(t.delivery->'units') AS units(item)
              WHERE item->>'state' IS DISTINCT FROM 'done'
                 OR ((t.milestones->>'development1')::bigint >= run_ms(t.started_at)
                  AND (item->>'started_ms')::bigint >= (t.milestones->>'development1')::bigint
                  AND (item->>'ended_ms')::bigint > (item->>'started_ms')::bigint
                  AND (item->>'ended_ms')::bigint <= run_ms(t.finished_at)) IS NOT TRUE
            )
         ) {query}"
    )
}

/// A run the scheduler started.
pub(crate) struct Claimed {
    /// Reviewed work in one turn (no step of a conductor).
    pub reviewed: bool,
    pub notify: bool,
    /// The envelope, when this run is a step of conducted work.
    pub parent: Option<Uuid>,
}

/// Start the run the scheduler admitted, on the seat it chose. A seat that
/// began draining since, or a run cancelled since, stays put. A step takes any
/// seat of its own role, a chat's own turn the chat's. Only the first
/// assignment can label the chat.
pub(crate) async fn claim(app: &App, id: Uuid, lane: Option<i32>) -> sqlx::Result<Option<Claimed>> {
    let mut tx = app.db.begin().await?;
    // A step's envelope first, then the step and the chat: the order a cancel
    // and a model switch take, so none of them waits for another in a circle.
    sqlx::query(
        "SELECT 1 FROM runs WHERE id=(SELECT parent_run FROM runs WHERE id=$1) FOR NO KEY UPDATE",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if let Some(lane) = lane {
        // A team change waits for this share lock, so it never drains a
        // seat a turn is taking.
        let open = sqlx::query_scalar::<_, i32>(
            "SELECT s.lane FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
             JOIN conversations c ON c.id=e.conversation_id
             JOIN project_seats s ON s.project_id=c.project_id AND s.role=coalesce(r.seat,c.role)
             WHERE r.id=$1 AND s.lane=$2 AND s.state='open'
               AND (r.parent_run IS NOT NULL OR ((r.lane IS NULL OR r.lane=s.lane)
                   AND (c.lane IS NULL OR c.lane=s.lane)))
             FOR NO KEY UPDATE OF s",
        )
        .bind(id)
        .bind(lane)
        .fetch_optional(&mut *tx)
        .await?;
        // Recheck after the seat lock: a concurrent claimant can have
        // started between the scheduler's snapshot and this transaction.
        if open.is_none()
            || sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
             JOIN conversations c ON c.id=e.conversation_id
             JOIN seat_work w ON w.project_id=c.project_id AND w.role=coalesce(r.seat,c.role)
             JOIN runs other ON other.id=w.run_id
             JOIN runs envelope ON envelope.id=coalesce(other.parent_run,other.id)
             WHERE r.id=$1 AND w.lane=$2
               AND (r.parent_run IS NULL OR other.parent_run IS NULL
                    OR (e.kind<>'sprint' AND e.sprint_run IS NULL)
                    OR (envelope.kind<>'sprint' AND envelope.sprint_run IS NULL)
                    OR coalesce(e.sprint_run,e.id)=coalesce(envelope.sprint_run,envelope.id)))",
            )
            .bind(id)
            .bind(lane)
            .fetch_one(&mut *tx)
            .await?
        {
            return Ok(None);
        }
    }
    let next = sqlx::query_as::<_, (Uuid, bool, bool, bool, Option<Uuid>)>(
        "UPDATE runs SET status='running',progress='Preparing',lane=$2,held=NULL,
            job_wake=CASE WHEN parent_run IS NOT NULL AND job_wake='pending' THEN 'queued' ELSE job_wake END,
            started_at=CASE WHEN delivery->>'stage' IN ('resuming','continuing') AND started_at IS NOT NULL
                THEN started_at ELSE statement_timestamp() END
        WHERE id=$1 AND status='queued' AND NOT cancel_requested AND NOT conducted RETURNING id, delivery IS NOT NULL,
            kind NOT IN ('ask','step') AND job_parent IS NULL,
            EXISTS(SELECT FROM maintenance_attempts a WHERE a.run_id=runs.id AND a.notify_revision IS NOT NULL),
            parent_run",
    )
    .bind(id)
    .bind(lane)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, reviewed, estimate, notify, parent)) = next else {
        return Ok(None);
    };
    // Resolve an unassigned entry once. Other roles never relabel the chat.
    if lane.is_some() {
        sqlx::query(
            "UPDATE conversations c SET lane=$2 FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
             WHERE r.id=$1 AND c.id=e.conversation_id AND c.lane IS NULL AND coalesce(r.seat,c.role)=c.role",
        )
        .bind(id)
        .bind(lane)
        .execute(&mut *tx)
        .await?;
    }
    if estimate {
        forecast_in(&mut tx, id).await?;
    }
    // The first step of work that was launched or resumed starts its
    // envelope, which then runs between steps until it ends or waits.
    if let Some(parent) = parent
        && sqlx::query(
            "UPDATE runs SET status='running',progress='Preparing',held=NULL,
                started_at=CASE WHEN delivery->>'stage' IN ('resuming','continuing') AND started_at IS NOT NULL
                    THEN started_at ELSE statement_timestamp() END
             WHERE id=$1 AND status='queued' AND NOT cancel_requested",
        )
        .bind(parent)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1
    {
        forecast_in(&mut tx, parent).await?;
    }
    tx.commit().await?;
    Ok(Some(Claimed {
        reviewed,
        notify,
        parent,
    }))
}

/// Issue a run's forecast as it starts, from comparable earlier successes.
pub(crate) async fn forecast_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> sqlx::Result<()> {
    // Match the route known before dispatch. Later reserve changes cannot
    // change an already issued forecast. No cross-project fallbacks.
    let history = sqlx::query_as::<_, Sample>(&timed(
            "SELECT run_ms(h.started_at),run_ms(h.finished_at),
                    h.milestones || jsonb_build_object('waits',operator_waits(h.id,h.conversation_id),'units',(
                        SELECT jsonb_agg(jsonb_build_object('order',item->'order',
                            'kind',item->'kind','started_ms',item->'started_ms'))
                        FROM jsonb_array_elements(h.delivery->'units') AS units(item))),
                    (h.provider=r.provider AND h.model IS NOT DISTINCT FROM r.model
                      AND h.effort IS NOT DISTINCT FROM r.effort
                      AND coalesce(h.delivery#>'{conclusion,planner}',h.delivery->'planner') IS NOT DISTINCT FROM nullif(r.delivery->'planner','null'::jsonb)
                      AND (h.delivery ? 'agreed' OR h.delivery#>'{plan,planner}' IS NOT DISTINCT FROM h.delivery#>'{conclusion,planner}')
                      AND h.delivery#>'{rounds,0,reviewer}' IS NOT DISTINCT FROM r.delivery->'reviewer'
                      AND NOT EXISTS (SELECT FROM jsonb_array_elements(h.delivery->'units') AS units(item)
                          WHERE item->'developer' IS DISTINCT FROM h.delivery#>'{rounds,0,developer}')
                      AND NOT EXISTS (SELECT FROM jsonb_array_elements(h.delivery->'rounds') AS rounds(item)
                          WHERE item->'reviewer' IS DISTINCT FROM h.delivery#>'{rounds,0,reviewer}'
                             OR item->'developer' IS DISTINCT FROM h.delivery#>'{rounds,0,developer}')) AS exact
             FROM runs r JOIN conversations c ON r.conversation_id=c.id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             JOIN conversations old ON old.project_id=c.project_id AND old.owner_login=c.owner_login
             JOIN measured h ON h.conversation_id=old.id
             WHERE r.id=$1 AND h.finished_at < r.started_at
               AND h.kind=r.kind AND h.workload IS NOT DISTINCT FROM r.workload
               AND h.machine_id=r.machine_id AND h.packs=r.packs
               AND h.pack_versions=r.pack_versions AND h.revit_year=r.revit_year
               AND h.verify=r.verify AND h.named_checks=r.named_checks
               AND (h.mixed_helpers IS NULL)=(r.mixed_helpers IS NULL)
               AND (h.delivery IS NULL)=(r.delivery IS NULL)
               AND (h.delivery->>'planner' IS NULL)=(r.delivery->>'planner' IS NULL)
               AND coalesce((h.delivery->>'max_units')::int,1)=coalesce((r.delivery->>'max_units')::int,1)
               AND h.delivery->'live_drive' IS NOT DISTINCT FROM r.delivery->'live_drive'
             ORDER BY exact DESC,h.finished_at DESC,h.id DESC LIMIT 30",
        ))
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
    sqlx::query("UPDATE runs SET forecast=$2 WHERE id=$1")
        .bind(id)
        .bind(learn(history))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

fn seconds(ms: i64) -> f64 {
    ms as f64 / 1000.
}

// Only the frozen post-plan distribution can inform PLN. Explicitly select
// numeric fields so a new field in the private record never reaches a prompt.
pub(crate) fn planning_history(band: &Value) -> Option<Value> {
    let low = band["low_ms"].as_i64()?;
    let high = band["high_ms"].as_i64()?;
    let samples = band["samples"].as_u64()?;
    let mixed = band["mixed_routes"].as_bool()?;
    if samples < MIN_SAMPLES as u64 || low <= 0 || high < low {
        return None;
    }
    Some(
        json!({"range_seconds":[seconds(low),seconds(high)], "samples":samples,"mixed_routes":mixed}),
    )
}

fn forecast(at: &Value, band: &Value, finish: Option<i64>, waits: &Waits) -> Value {
    let (Some(at), Some(low), Some(high)) = (
        at.as_i64(),
        band["low_ms"].as_i64(),
        band["high_ms"].as_i64(),
    ) else {
        return Value::Null;
    };
    let actual = finish.and_then(|end| waits.active(at, end));
    let result = actual.map(|ms| {
        if ms < low {
            "early"
        } else if ms > high {
            "late"
        } else {
            "within"
        }
    });
    let mut prediction = json!({"at_ms":at, "low_seconds":seconds(low), "high_seconds":seconds(high),
        "samples":band["samples"],"mixed_routes":band["mixed_routes"]==true,"actual_seconds":actual.map(seconds),"result":result});
    waits.annotate(&mut prediction, "at_ms", finish);
    prediction
}

// Only a feasible full plan opens development. PLN's remaining AI minutes
// exclude everything up to this boundary, including the feasibility turn.
fn planner(clock: &Value, minutes: &Value, finish: Option<i64>, waits: &Waits) -> Value {
    let (Some(low), Some(high)) = (minutes[0].as_i64(), minutes[1].as_i64()) else {
        return Value::Null;
    };
    if !(1..=1440).contains(&low) || !(low..=1440).contains(&high) {
        return Value::Null;
    }
    forecast(
        &clock["milestones"]["development1"],
        &json!({"low_ms":low*60000,"high_ms":high*60000,"samples":0}),
        finish,
        waits,
    )
}

pub(crate) async fn report(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    // Only the most recent eligible samples need labels. Look up each by
    // primary key before checking its scope to avoid scanning project labels.
    let mut rows = sqlx::query_scalar::<_, Value>(&timed(
        "SELECT (to_jsonb(sample)-'finished_at') || jsonb_build_object('work_ref',w.work_ref,'feature_ref',w.feature_ref)
         FROM (VALUES ('sprint'),('build')) AS kinds(kind)
         CROSS JOIN LATERAL (
            SELECT r.id,r.conversation_id,r.kind,r.workload,left(r.prompt,160) AS title,
                r.finished_at, jsonb_build_object('started_ms',run_ms(r.started_at),
                   'ended_ms',run_ms(r.finished_at), 'milestones',r.milestones,
                   'forecast',r.forecast,'waits',operator_waits(r.id,r.conversation_id)) AS clock,
                r.delivery#>'{plan,estimate_minutes}' AS minutes
            FROM measured r JOIN conversations c ON c.id=r.conversation_id
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            WHERE c.project_id=$1 AND c.owner_login=$2 AND r.kind=kinds.kind
            ORDER BY r.finished_at DESC,r.id DESC LIMIT 50
         ) sample
         LEFT JOIN LATERAL (
            SELECT * FROM work_references WHERE run_id=sample.id LIMIT 1
         ) w ON w.conversation_id=sample.conversation_id AND w.project_id=$1 AND w.owner_login=$2
         ORDER BY sample.finished_at DESC",
    ))
    .bind(project)
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    for row in &mut rows {
        let map = row.as_object_mut().unwrap();
        let clock = map.remove("clock").unwrap();
        let minutes = map.remove("minutes").unwrap();
        let waits = Waits::clock(&clock);
        let end = clock["ended_ms"].as_i64().unwrap();
        let start = &clock["started_ms"];
        row["started_ms"] = start.clone();
        row["ended_ms"] = json!(end);
        waits.annotate(row, "started_ms", Some(end));
        row["seconds"] = json!(seconds(
            waits
                .active(start.as_i64().unwrap(), end)
                .unwrap_or_default()
        ));
        row["initial"] = forecast(start, &clock["forecast"]["initial"], Some(end), &waits);
        row["planner"] = planner(&clock, &minutes, Some(end), &waits);
    }
    Ok(Json(json!({"runs":rows})))
}

fn steps(run: &Value, clock: &Value, success: bool, waits: &Waits) -> (Vec<Value>, Value) {
    let delivery = &run["delivery"];
    // A mini-sprint's spec was agreed before it started, and since 0192 PLN
    // does not conclude it.
    let planned = !delivery["planner"].is_null() && delivery["agreed"] != true;
    let concluded = planned || !delivery["conclusion"]["planner"].is_null();
    let rounds = delivery["rounds"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let marks = &clock["milestones"];
    let mut phases = Vec::new();
    if planned {
        phases.push(("planning", 1));
    }
    let repairing =
        delivery["stage"] == "repair" || !marks[format!("repair{}", rounds.len() + 1)].is_null();
    let n = (rounds.len() + usize::from(repairing)).max(1);
    // Units side by side are checked and reviewed in runs of their own.
    let apart = delivery["parallel"] == true;
    for round in 1..=n {
        if apart {
            phases.push(("development", 1));
            break;
        }
        phases.push((if round == 1 { "development" } else { "repair" }, round));
        if clock["check"] == true {
            phases.push(("checking", round));
        }
        if !delivery["live_drive"].is_null() {
            phases.push(("driving", round));
        }
        if !delivery.is_null() {
            phases.push(("review", round));
        }
    }
    // Before 0192 REV tried the finished work in a step of its own.
    if !marks[format!("verifying{n}")].is_null() {
        phases.push(("verifying", n));
    }
    if concluded {
        phases.push(("concluding", n));
    }
    let running = run["status"] == "running";
    let mut steps = Vec::new();
    let mut active = None;
    let mut refined = Value::Null;
    for (index, (stage, round)) in phases.into_iter().enumerate() {
        let key = format!("{stage}{round}");
        let at = if index == 0 {
            &clock["started_ms"]
        } else {
            &marks[&key]
        };
        // For older installations only structured receipts establish progress.
        // Leave durations unknown and never backdate a new stage.
        let receipt = &delivery["rounds"][round - 1];
        let reached = match stage {
            "development" => !receipt.is_null() || delivery["plan"]["feasible"] == true,
            "checking" => !receipt.is_null() || run["status"] == "verified",
            "driving" => !receipt["drive"].is_null(),
            "review" => !receipt["reviewer"].is_null() && !receipt["verdict"].is_null(),
            "verifying" => !receipt["verified"].is_null(),
            "concluding" => !delivery["conclusion"].is_null(),
            _ => false,
        };
        if !at.is_null()
            || (clock["started_ms"].is_null() && reached)
            || (index == 0 && running)
            || (running && delivery["stage"] == stage && round == n)
        {
            active = Some(index);
            // Dispatch already has an initial estimate. A repeated save of
            // the first phase (e.g. after preflight) cannot reset its clock.
            if running && index > 0 {
                refined = forecast(at, &clock["forecast"]["remaining"][&key], None, waits);
            }
        }
        steps.push(json!({"stage":stage,"round":round,"started_ms":at}));
    }
    // A review check-in waits on the operator: REV finished its round, and
    // nothing went wrong.
    let asking = delivery["stage"] == "escalated";
    // A step at a usage limit, or about to continue after one, is paused:
    // it neither failed nor finished.
    let paused = matches!(delivery["stage"].as_str(), Some("limited" | "continuing"));
    for i in 0..steps.len() {
        let state = if success || active.is_some_and(|last| i < last) {
            "done"
        } else if active == Some(i) {
            if running {
                "active"
            } else if asking {
                "done"
            } else if paused {
                "paused"
            } else {
                "stopped"
            }
        } else {
            "pending"
        };
        let end = if clock["interrupted"] == true && active == Some(i) {
            Value::Null
        } else if active == Some(i) || (success && i + 1 == steps.len()) {
            clock["ended_ms"].clone()
        } else {
            steps
                .get(i + 1)
                .map(|s| s["started_ms"].clone())
                .unwrap_or_default()
        };
        steps[i]["state"] = json!(state);
        steps[i]["ended_ms"] = end;
    }
    (steps, refined)
}

// Keep the plan boundary and the single integrated check/review sequence.
// DEV handoffs can have gaps. Only the unit receipts time these turns.
fn unit_steps(
    run: &Value,
    clock: &Value,
    steps: &mut Vec<Value>,
    refined: &mut Value,
    waits: &Waits,
) {
    let units = ordered_units(&run["delivery"]);
    if units.is_empty()
        || run["delivery"]["parallel"] == true
        || !run["delivery"]["branch"].is_null()
    {
        return;
    }
    let Some(dev) = steps.iter().position(|s| s["stage"] == "development") else {
        return;
    };
    let running = run["status"] == "running";
    // A unit's narrower forecast must start at its own dispatch. If the
    // sample is sparse or no unit is active, keep only the original windows.
    if steps[dev]["state"] == "active" {
        *refined = units
            .iter()
            .position(|u| u["state"] == "active")
            .map(|i| {
                forecast(
                    &units[i]["started_ms"],
                    &clock["forecast"]["remaining"][unit_key(&units, i)],
                    None,
                    waits,
                )
            })
            .unwrap_or_default();
    }
    let turns = units.iter().map(|unit| {
        let state = match unit["state"].as_str() {
            Some("done") => "done",
            Some("active") if running => "active",
            Some("active" | "stopped") => "stopped",
            _ => "pending",
        };
        let ended = if state == "stopped" && clock["interrupted"] == true {
            None
        } else {
            unit["ended_ms"].as_i64()
        };
        json!({"stage":"development","round":1,"unit":unit["id"],"kind":unit["kind"],
               "state":state,"started_ms":unit["started_ms"],"ended_ms":ended})
    });
    steps.splice(dev..=dev, turns);
    if !running && run["status"] != "queued" {
        for step in steps {
            if step["state"] == "pending" {
                step["state"] = json!("skipped");
            }
        }
    }
}

// A detached command may overlap the entire assignment. Only append a wait
// after the host finishes, and count an automatic continuation exactly once.
fn continuation(steps: &mut Vec<Value>, run: &Value, clock: &Value) {
    let wake = run["job_wake"].as_str().unwrap_or("off");
    let follow = &run["job_followup"];
    let jobs = &clock["jobs"];
    let waiting = jobs["active"] == true;
    let start = &clock["ended_ms"];
    let end = &jobs["ended_ms"];
    if wake == "off" && !waiting && (start.is_null() || end.as_i64() <= start.as_i64()) {
        return;
    }
    let state = if start.is_null() {
        "pending"
    } else if waiting {
        "active"
    } else {
        "done"
    };
    steps.push(json!({"stage":"jobs","round":1,"state":state,
        "started_ms":start,"ended_ms":if state=="done" {end.as_i64().max(start.as_i64())} else {None}}));
    if wake != "off" {
        let state = match follow["status"].as_str() {
            Some("running") => "active",
            // Its own jobs bring the next one.
            Some("complete" | "verified") if follow["job_wake"] == "pending" => "active",
            Some("complete" | "verified") => "done",
            Some("queued") => "pending",
            None if wake == "pending" => "pending",
            _ => "stopped",
        };
        steps.push(json!({"stage":"followup","round":1,"state":state,
            "started_ms":follow["timing"]["started_ms"],"ended_ms":follow["timing"]["ended_ms"]}));
    }
}

// A unit must fit in both measured windows, from dispatch and after PLN.
fn measured_unit(unit: &Value, clock: &Value, finish: i64) -> bool {
    let (Some(start), Some(planned), Some(a), Some(b)) = (
        clock["started_ms"].as_i64(),
        clock["milestones"]["development1"].as_i64(),
        unit["started_ms"].as_i64(),
        unit["ended_ms"].as_i64(),
    ) else {
        return false;
    };
    start <= planned && planned <= a && a < b && b <= finish
}

pub(crate) fn project(mut run: Value) -> Value {
    if !run["job_followup"].is_null() {
        run["job_followup"] = project(run["job_followup"].take());
    }
    let clock = run["timing"].take();
    if clock.is_null() {
        return run;
    }
    let delivery = &run["delivery"];
    let history = if delivery["parallel"] == true || !delivery["branch"].is_null() {
        &Value::Null
    } else {
        &clock["forecast"]
    };
    let start = &clock["started_ms"];
    let end = &clock["ended_ms"];
    let closed = if delivery["planner"].is_null() {
        delivery.is_null() || delivery["stage"] == "approved"
    } else {
        delivery["stage"] == "concluded" && delivery["conclusion"].is_object()
    };
    let units = delivery["units"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let success = closed
        && matches!(run["status"].as_str(), Some("verified" | "complete"))
        && units.iter().all(|u| u["state"] == "done");
    let finish = end.as_i64().filter(|&finish| {
        success
            && run["job_wake"] == "off"
            && clock["interrupted"] != true
            && run["cancel_requested"] != true
            && units.iter().all(|u| measured_unit(u, &clock, finish))
    });
    let waits = Waits::clock(&clock);
    let (mut steps, mut refined) = steps(&run, &clock, success, &waits);
    unit_steps(&run, &clock, &mut steps, &mut refined, &waits);
    for step in &mut steps {
        let until = step["ended_ms"].as_i64();
        waits.annotate(step, "started_ms", until);
    }
    continuation(&mut steps, &run, &clock);
    run["timing"] = json!({
        "queued_ms":clock["queued_ms"],"started_ms":start,"ended_ms":end,"ahead":clock["ahead"],"held":clock["held"],
        "interrupted":clock["interrupted"],"steps":steps,
        "mixed_routes":history["mixed_routes"]==true,"samples":history["samples"].as_u64().unwrap_or_default(),"last_seconds":history["last_seconds"],
        "initial":forecast(start,&history["initial"],finish,&waits), "refined":refined,
        "planner":planner(&clock,if history.is_null() { history } else { &run["delivery"]["plan"]["estimate_minutes"] },finish,&waits)
    });
    waits.annotate(&mut run["timing"], "started_ms", end.as_i64());
    if let Some((at, expiry)) = waits.pending
        && run["status"] == "running"
    {
        run["timing"]["waiting_at_ms"] = json!(at);
        run["timing"]["waiting_until_ms"] = json!(expiry);
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_intersections_keep_each_real_origin_and_exclude_only_elapsed_time() {
        let marks = json!({
            "development1": 60_000, "repair2": 200_000,
            "units":[{"kind":"build","order":1,"started_ms":80_000}],
            "waits":[[10_000,30_000], [50_000,70_000], [90_000,110_000], [210_000,240_000]]
        });
        let history = learn(vec![(0, 330_000, marks.clone(), true); 5]);
        assert_eq!(history["last_seconds"], 240.);
        assert_eq!(history["initial"]["low_ms"], 240_000);
        assert_eq!(history["remaining"]["development1"]["high_ms"], 210_000);
        assert_eq!(history["remaining"]["unit_b_1"]["low_ms"], 200_000);
        assert_eq!(history["remaining"]["repair2"]["low_ms"], 100_000);
        assert!(!history.to_string().contains("waits"));

        let mut run = json!({
            "status":"running","job_wake":"off",
            "delivery":{"stage":"repair","planner":{},"plan":{"estimate_minutes":[2,4]},
                "rounds":[{"verdict":"changes_requested"}],
                "units":[{"id":1,"kind":"build","order":1,"state":"done",
                    "started_ms":80_000,"ended_ms":120_000}]},
            "timing":{"started_ms":0,"forecast":history,"waits":marks["waits"],
                "milestones":{"development1":60_000,"checking1":125_000,
                    "review1":150_000,"repair2":200_000},"check":true}
        });
        run["timing"]["waits"][3] = json!([210_000, 240_000, 280_000]);
        let live = &project(run.clone())["timing"];
        assert_eq!(live["waiting_at_ms"], 240_000);
        assert_eq!(live["waiting_until_ms"], 280_000);
        assert_eq!(live["refined"]["wait_ms"], 30_000);
        assert_eq!(live["refined"]["at_ms"], 200_000);
        assert_eq!(live["steps"][0]["wait_ms"], 30_000);
        assert_eq!(live["steps"][1]["wait_ms"], 20_000);
        assert_eq!(live["steps"][4]["wait_ms"], 30_000);
        assert!(live["steps"][2]["wait_ms"].is_null());
        assert!(live["waits"].is_null());

        run["status"] = json!("verified");
        run["delivery"]["stage"] = json!("concluded");
        run["delivery"]["conclusion"] = json!({});
        run["timing"]["ended_ms"] = json!(330_000);
        let done = &project(run)["timing"];
        assert!(done["waiting_at_ms"].is_null());
        assert_eq!(done["wait_ms"], 90_000);
        assert_eq!(done["initial"]["at_ms"], 0);
        assert_eq!(done["initial"]["actual_seconds"], 240.);
        assert_eq!(done["planner"]["wait_ms"], 60_000);
        assert_eq!(done["planner"]["at_ms"], 60_000);
        assert_eq!(done["planner"]["actual_seconds"], 210.);
        assert_eq!(done["planner"]["result"], "within");
    }

    #[test]
    fn malformed_or_overlapping_waits_never_create_extra_runtime() {
        let spans = json!([
            [0, 15],
            [9, 20],
            [19, 20],
            [25, 24],
            ["bad", 35],
            [38, 90],
            [100, 150]
        ]);
        let waits = Waits::read(&spans, Some(10), Some(40));
        assert_eq!(waits.between(0, 100), 12);
        assert_eq!(waits.active(10, 40), Some(18));
        assert!(waits.active(20, 19).is_none());
        assert_eq!(waits.active(15, 18), Some(0));
        assert_eq!(
            learn(vec![(10, 15, json!({"waits":spans}), true)])["samples"],
            0
        );
    }

    #[test]
    fn unit_forecasts_use_execution_order_and_keep_the_plan_boundary() {
        let marks = json!({"development1":10_000,"units":[
            {"order":3,"kind":"build","started_ms":75_000},
            {"order":1,"kind":"report","started_ms":12_000},
            {"order":2,"kind":"build","started_ms":35_000}]});
        let mut samples = vec![(0, 100_000, marks, true); 5];
        // Same cap, different sequence. Eligible at dispatch and planning,
        // ineligible when refining from the second turn in this sequence.
        samples.push((
            0,
            100_000,
            json!({"development1":10_000,"units":[
            {"order":1,"kind":"build","started_ms":13_000},
            {"order":2,"kind":"build","started_ms":19_000}]}),
            true,
        ));
        let history = learn(samples);
        assert_eq!(history["remaining"]["development1"]["samples"], 6);
        let mut run = json!({
            "status":"running","job_wake":"off",
            "delivery":{"stage":"development","planner":{},"max_units":4,"active_unit":3,
                "plan":{"estimate_minutes":[2,5],"feasible":true},"units":[
                    {"id":1,"order":3,"kind":"build","state":"pending"},
                    {"id":2,"order":1,"kind":"report","state":"done","started_ms":115_000,"ended_ms":127_000},
                    {"id":3,"order":2,"kind":"build","state":"active","started_ms":131_000}
                ]},
            "timing":{"queued_ms":1, "started_ms":100_000, "check":true, "forecast":history,
                "milestones":{"development1":110_000}}
        });
        let live = &project(run.clone())["timing"];
        assert_eq!(live["initial"]["at_ms"], 100_000);
        assert_eq!(live["initial"]["samples"], 6);
        assert_eq!(live["planner"]["at_ms"], 110_000);
        assert_eq!(live["refined"]["at_ms"], 131_000);
        assert_eq!(live["refined"]["low_seconds"], 65.);
        assert_eq!(live["refined"]["samples"], 5);
        let steps = &live["steps"];
        assert_eq!(steps[0]["ended_ms"], 110_000);
        assert_eq!(steps[1]["unit"], 2);
        assert_eq!(steps[1]["ended_ms"], 127_000);
        assert_eq!(steps[2]["unit"], 3);
        assert_eq!(steps[2]["state"], "active");
        assert_eq!(steps[3]["unit"], 1);
        assert_eq!(steps[3]["state"], "pending");
        assert_eq!(steps[4]["stage"], "checking");

        run["delivery"]["units"][0]["kind"] = json!("report");
        assert!(project(run.clone())["timing"]["refined"].is_null());
        run["status"] = json!("blocked");
        run["timing"]["ended_ms"] = json!(800_000);
        run["timing"]["interrupted"] = json!(true);
        let stopped = &project(run)["timing"];
        assert_eq!(stopped["steps"][1]["state"], "done");
        assert_eq!(stopped["steps"][2]["state"], "stopped");
        assert!(stopped["steps"][2]["ended_ms"].is_null());
        assert_eq!(stopped["steps"][3]["state"], "skipped");
        assert_eq!(stopped["steps"][4]["state"], "skipped");
        assert!(stopped["initial"]["result"].is_null());
        assert!(stopped["planner"]["actual_seconds"].is_null());
    }

    #[test]
    fn planner_receives_only_a_valid_aggregate() {
        let mut band = json!({"samples":4,"low_ms":90000,"high_ms":140500,
            "mixed_routes":true,"title":"private","details":{"source":"private"}});
        assert!(planning_history(&band).is_none());
        band["samples"] = json!(5);
        assert_eq!(
            planning_history(&band),
            Some(json!({"samples":5,"range_seconds":[90.,140.5],"mixed_routes":true}))
        );
        for invalid in [json!("private"), json!(0), json!(170000)] {
            band["low_ms"] = invalid;
            assert!(planning_history(&band).is_none());
        }
    }

    #[test]
    fn repaired_candidate_gets_its_own_check_and_estimate() {
        let samples = (1..=5)
            .map(|i| {
                (
                    1000,
                    100000 + i * 10000,
                    json!({"checking1":30000,"repair2":100000}),
                    true,
                )
            })
            .collect();
        let mut row = json!({
            "status":"running","job_wake":"off",
            "delivery":{"stage":"repair","planner":{},"live_drive":"drive",
                "plan":{"estimate_minutes":[2,5],"feasible":true},
                "rounds":[{"check":"passed","drive":{"passed":true},"verdict":"changes_requested"}]},
            "timing":{"queued_ms":1, "started_ms":60000, "check":true, "forecast":learn(samples),
                "milestones":{"development1":70000,"checking1":90000,"driving1":120000,
                              "review1":130000,"repair2":200000}}});
        let live = &project(row.clone())["timing"];
        assert_eq!(live["initial"]["at_ms"], 60000);
        assert_eq!(live["planner"]["at_ms"], 70000);
        assert_eq!(live["refined"]["at_ms"], 200000);
        assert_eq!(live["refined"]["low_seconds"], 20.);
        assert_eq!(live["refined"]["high_seconds"], 40.);
        assert_eq!(live["steps"][5]["stage"], "repair");
        assert_eq!(live["steps"][6]["state"], "pending");
        assert_eq!(live["steps"][6]["round"], 2);
        assert!(live["steps"][6]["started_ms"].is_null());

        row["status"] = json!("blocked");
        row["timing"]["ended_ms"] = json!(600000);
        row["timing"]["interrupted"] = json!(true);
        let stopped = &project(row)["timing"];
        assert_eq!(stopped["steps"][5]["state"], "stopped");
        assert!(stopped["steps"][5]["ended_ms"].is_null());
        assert_eq!(stopped["steps"][9]["state"], "pending");
        assert!(stopped["initial"]["actual_seconds"].is_null());
        assert!(stopped["planner"]["result"].is_null());
        assert!(stopped["refined"].is_null());
    }

    #[test]
    fn a_mini_sprint_is_built_and_reviewed_without_pln() {
        let mut row = json!({"status":"running","job_wake":"off",
            "delivery":{"planner":{},"agreed":true,"stage":"development","rounds":[]},
            "timing":{"started_ms":1000,"milestones":{"development1":2000},"check":true}});
        let stages = |row: &Value| -> Vec<String> {
            project(row.clone())["timing"]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    format!(
                        "{} {}",
                        s["stage"].as_str().unwrap(),
                        s["state"].as_str().unwrap()
                    )
                })
                .collect()
        };
        assert_eq!(
            stages(&row),
            ["development active", "checking pending", "review pending"]
        );
        row["status"] = json!("verified");
        row["delivery"]["stage"] = json!("concluded");
        row["delivery"]["conclusion"] = json!({"summary":"Done"});
        assert!(stages(&row).iter().all(|s| s.ends_with(" done")));
        // One PLN concluded before 0192 still shows it.
        row["delivery"]["conclusion"]["planner"] = json!({});
        assert_eq!(stages(&row).last().unwrap(), "concluding done");
    }

    #[test]
    fn preflight_does_not_move_the_initial_forecast() {
        let history = learn(
            (1..=5)
                .map(|i| (1000, 10000 + i * 1000, json!({"planning1":5000}), true))
                .collect(),
        );
        let row = json!({"status":"running","job_wake":"off",
            "delivery":{"planner":{},"stage":"planning","rounds":[]},
            "timing":{"started_ms":90000,"milestones":{"planning1":96000},"forecast":history}});
        let timing = &project(row)["timing"];
        assert_eq!(timing["initial"]["at_ms"], 90000);
        assert!(timing["refined"].is_null());
    }

    #[test]
    fn history_excludes_nonpositive_intervals_and_sparse_phases() {
        let mut samples = vec![(0, 0, json!({}), true), (5000, 2, json!({}), true)];
        for i in 1..=5 {
            samples.push((0, i * 1000, json!({"checking1":1500}), true));
        }
        let history = learn(samples);
        assert_eq!(history["samples"], 5);
        assert_eq!(history["last_seconds"], 5.);
        assert!(history["remaining"]["checking1"].is_null());
        assert!(
            forecast(
                &json!(1000),
                &history["initial"],
                Some(999),
                &Waits::default()
            )["result"]
                .is_null()
        );
    }

    #[test]
    fn an_interrupted_not_started_or_unverified_close_cannot_finish_the_bar() {
        let mut row = json!({"status":"cancelled","job_wake":"off",
            "delivery":{"stage":"planning","planner":{},"rounds":[]},
            "timing":{"queued_ms":1,"started_ms":null,"ended_ms":500,"check":true}});
        let steps = &project(row.clone())["timing"]["steps"];
        assert!(
            steps
                .as_array()
                .unwrap()
                .iter()
                .all(|step| step["state"] == "pending")
        );
        row["status"] = json!("blocked");
        row["timing"]["started_ms"] = json!(100);
        row["delivery"]["stage"] = json!("concluding");
        row["delivery"]["rounds"] = json!([{"check":"passed","verdict":"approved"}]);
        row["timing"]["milestones"] =
            json!({"development1":200,"checking1":250,"review1":300,"concluding1":400});
        let steps = &project(row)["timing"]["steps"];
        assert_eq!(steps[3]["state"], "done");
        assert_eq!(steps[4]["state"], "stopped");
    }

    #[test]
    fn a_review_check_in_finishes_the_round_instead_of_stopping_it() {
        let row = json!({"status":"blocked","job_wake":"off","question":"Round 5…",
            "delivery":{"stage":"escalated","planner":null,
                "rounds":[{"check":"passed","verdict":"changes_requested"}]},
            "timing":{"queued_ms":1,"started_ms":100,"ended_ms":500,"check":true,
                "milestones":{"development1":200,"checking1":250,"review1":300}}});
        let steps = &project(row)["timing"]["steps"];
        assert_eq!(steps[2]["stage"], "review");
        assert!(
            steps
                .as_array()
                .unwrap()
                .iter()
                .all(|step| step["state"] == "done")
        );
    }

    #[test]
    fn a_usage_limit_pauses_the_step_instead_of_stopping_it() {
        let row = json!({"status":"blocked","job_wake":"off","question":"DEV paused…",
            "delivery":{"stage":"limited","planner":null,"rounds":[]},
            "timing":{"queued_ms":1,"started_ms":100,"ended_ms":500,"check":true,
                "milestones":{"development1":200}}});
        let steps = &project(row)["timing"]["steps"];
        assert_eq!(steps[0]["stage"], "development");
        assert_eq!(steps[0]["state"], "paused");
        assert!(
            steps
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["state"] != "stopped")
        );
    }
}
