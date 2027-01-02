//! Check in: what waits for the person and what their agents do. Which things
//! wait is said in one place, the view `waiting`, for every list, count and
//! badge; here each gets its details.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    changes::What,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde_json::{Value, json};
use uuid::Uuid;

pub const WAITING: &str = "Stopped for your decision.";

/// The longest question to the person, in characters.
pub const LINE: usize = 360;

/// What the person is asked, as one line of `runs.question`.
pub fn line(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    let mut line: String = text.chars().take(LINE).collect();
    if line.len() < text.len() {
        line.pop();
        line.push('…');
    }
    Some(line)
}

pub async fn list(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    let groups = sqlx::query_as::<_, (String, i64, Value)>(
        "WITH waits AS MATERIALIZED (
            SELECT * FROM machine_waits WHERE login=$1 AND due<=now()
        ), items AS (
            SELECT i.*,q.id AS live_question_id,q.question AS live_prompt,run_ms(q.expires_at) AS expires_ms,
                coalesce((SELECT CASE w.level WHEN 'you' THEN 'questions' ELSE 'recent' END FROM waiting w
                    WHERE w.login=$1 AND w.run_id=i.id AND w.kind IN ('command','stopped','reserve','stop') LIMIT 1),
                    CASE WHEN w.run_id IS NOT NULL THEN 'questions'
                         WHEN i.status IN ('queued','running') THEN 'active' END) AS bucket,
                w.detail AS machine_wait,w.check_id
            FROM check_in i LEFT JOIN pending_questions q ON q.run_id=i.id
            LEFT JOIN waits w ON w.run_id=i.id AND w.check_id IS NULL WHERE i.owner_login=$1
            UNION ALL
            SELECT w.login,w.project_id,w.conversation_id,c.title,w.role,w.run_id,t.kind,'queued',
                w.detail,NULL,false,w.since,false,false,t.sprint_item,t.sprint_run,
                NULL,NULL,NULL,'questions',w.detail,w.check_id
            FROM waits w JOIN runs t ON t.id=w.run_id JOIN conversations c ON c.id=w.conversation_id
            WHERE w.check_id IS NOT NULL
        ), ranked AS (
            SELECT *,row_number() OVER (PARTITION BY bucket ORDER BY live_question_id IS NOT NULL DESC,updated_at DESC,id DESC,check_id) AS position
            FROM items
        )
        SELECT bucket,count(*),jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
            'id',r.id,'project_id',r.project_id,'project_name',p.name,
            'conversation_id',r.conversation_id,'title',left(r.title,640),'role',coalesce(st.seat,r.role),
            'work_ref',w.work_ref,'feature_ref',w.feature_ref,
            'kind',r.kind,'status',r.status,'progress',left(coalesce(r.machine_wait,work_progress(r.kind,r.status,r.progress,r.project_id)),240),
            'paused',CASE WHEN t.limited->>'choice'='close' THEN true END,
            -- The page words the time a pause line names.
            'resume_ms',CASE WHEN r.status='blocked' THEN run_ms(t.resume_at) END,
            'lane',CASE WHEN r.status='running' AND team_size(p.mode,coalesce(st.seat,r.role))>1
                THEN CASE WHEN st.seat IS NOT NULL THEN st.lane ELSE t.lane END END,
            'setup',CASE WHEN r.role='ADM' THEN (SELECT true FROM runs t
                WHERE t.id=r.id AND t.setup_grant IS NOT NULL
                    AND (t.setup_taken OR coalesce((t.context_stats->>'receipt')::int,0)>0)) END,
            'live_question_id',r.live_question_id,'expires_ms',r.expires_ms,
            'reserve',CASE WHEN r.bucket='questions' AND r.reserve AND r.question IS NULL AND r.live_question_id IS NULL THEN true END,
            'question',coalesce(r.live_prompt,r.question,CASE WHEN r.reserve THEN r.progress END),'updated_at',r.updated_at,'cancel_requested',r.cancel_requested,
            'machine_wait',CASE WHEN r.machine_wait IS NOT NULL THEN true END,'waiting_check',r.check_id,
            'escalation',CASE WHEN r.question IS NOT NULL AND t.delivery->>'stage'='escalated'
                THEN t.delivery->'escalations'->-1 END,
            'limit',CASE WHEN r.question IS NOT NULL AND t.delivery->>'stage'='limited'
                THEN t.delivery->'paused' END,
            -- A command the person was away for: Allow or Deny it here.
            'command',CASE WHEN r.question IS NOT NULL AND EXISTS(
                SELECT FROM run_questions q WHERE q.run_id=t.id AND q.status='expired' AND q.submitted_at IS NULL
                    AND q.fields#>>'{0,header}'='Command'
                    AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…'))) THEN true END,
            'command_always',CASE WHEN r.question IS NOT NULL AND EXISTS(
                SELECT FROM run_questions q WHERE q.run_id=t.id AND q.status='expired' AND q.submitted_at IS NULL
                    AND q.fields#>>'{0,command}'<>''
                    AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…'))) THEN true END,
            -- A role's escalation that now needs this person.
            'role_message',CASE WHEN t.role_message IS NOT NULL THEN (
                SELECT jsonb_build_object('from_role',m.from_role,'kind',m.kind,'subject',m.subject)
                FROM role_messages m WHERE m.id=t.role_message) END
        )) ORDER BY position) FILTER (WHERE position<=100)
        FROM (SELECT * FROM ranked WHERE bucket IS NOT NULL) r LEFT JOIN projects p ON p.id=r.project_id
        LEFT JOIN runs t ON position<=100 AND t.id=r.id
        -- Reviewed work shows the seat of the step it is running (src/conductor).
        LEFT JOIN LATERAL (SELECT s.seat,s.lane FROM runs s WHERE s.parent_run=t.id
            AND s.status='running' AND s.seat IS NOT NULL LIMIT 1) st ON true
        LEFT JOIN work_references w ON w.run_id=coalesce(work_of(t.job_parent),t.id)
            AND w.conversation_id=r.conversation_id AND w.project_id=r.project_id AND w.owner_login=r.owner_login
        GROUP BY bucket",
    )
    .bind(&login)
    .fetch_all(&app.db)
    .await?;
    let mut result = json!({"questions":[],"active":[],"recent":[],
                            "totals":{"questions":0,"active":0,"recent":0}});
    for (name, count, items) in groups {
        result["totals"][&name] = json!(count);
        result[&name] = items;
    }
    let mut waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM waiting_you WHERE login=$1")
        .bind(&login)
        .fetch_one(&app.db)
        .await?;
    if let Some(at) = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT run_ms(min(at))-run_ms(now()) FROM (
            SELECT updated_at+interval '24 hours' AS at FROM check_in
            WHERE owner_login=$1 AND NOT reserve AND question IS NULL AND status IN ('failed','blocked')
            UNION ALL
            SELECT expires_at FROM pending_questions WHERE owner_login=$1
            UNION ALL
            SELECT due FROM machine_waits WHERE login=$1 AND due>now()
        ) deadlines",
    )
    .bind(&login)
    .fetch_one(&app.db)
    .await?
    {
        result["refresh_in"] = json!(at);
    }
    let stops = crate::standstill::list(&app.db, &login).await?;
    if !stops.is_empty() {
        result["standstills"] = json!(stops);
    }
    let releases = crate::releases::waiting_on(&app.db, &login).await?;
    if !releases.is_empty() {
        waiting += releases.len() as i64;
        result["releases"] = json!(releases);
    }
    if login == LOCAL {
        let updates: Vec<Value> = sqlx::query_scalar(
            "SELECT jsonb_build_object('provider',provider,'revision',revision) FROM harness_updates
             WHERE state='requested' ORDER BY provider",
        ).fetch_all(&app.db).await?;
        if !updates.is_empty() {
            waiting += updates.len() as i64;
            result["cli_updates"] = json!(updates);
        }
        if crate::server_update::waiting_for_work(&app) {
            waiting += 1;
            result["server_update"] = json!(true);
        }
    }
    if waiting > 0 {
        result["waiting"] = json!(waiting);
    }
    // Pull requests whose merge waits on this person's approval on GitHub.
    // Listed only when there are some, so an empty Check in keeps its shape.
    let merges = crate::github::merge::waiting_on(&app.db, &login).await?;
    if merges.as_array().is_some_and(|rows| !rows.is_empty()) {
        result["merges"] = merges;
    }
    // Work the secret check kept from GitHub.
    let refusals = crate::github::boundary::waiting_on(&app.db, &login).await?;
    if !refusals.is_empty() {
        result["refusals"] = json!(refusals);
    }
    // A whole spec built without a live check, in a project without releases:
    // ship its card, or keep it open.
    let cards = crate::delivery::card::waiting_on(&app.db, &login).await?;
    if !cards.is_empty() {
        result["cards"] = json!(cards);
    }
    // Open questions, one card for each chat that asked.
    let asked: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(item ORDER BY at DESC),'[]') FROM (
            SELECT max(q.created_at) AS at,jsonb_strip_nulls(jsonb_build_object(
                'project_id',q.project_id,'project_name',(SELECT name FROM projects WHERE id=q.project_id),
                'role',q.role,'conversation_id',q.conversation_id,
                'title',(SELECT left(title,640) FROM conversations WHERE id=q.conversation_id),
                'count',count(*),'ids',jsonb_agg(q.id),
                'questions',(array_agg(left(q.body,400) ORDER BY q.created_at,q.position))[1:3],
                -- A role's escalation that now needs this person.
                'role_message',(SELECT jsonb_build_object('from_role',m.from_role,'kind',m.kind,'subject',m.subject)
                    FROM runs r JOIN role_messages m ON m.id=r.role_message
                    WHERE r.id=ANY(array_agg(q.run_id)) ORDER BY r.created_at DESC LIMIT 1),
                'created_ms',run_ms(max(q.created_at)))) AS item
            FROM waiting_questions q WHERE q.owner_login=$1
            GROUP BY q.project_id,q.role,q.conversation_id ORDER BY 1 DESC LIMIT 200) t",
    )
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    if asked.as_array().is_some_and(|rows| !rows.is_empty()) {
        result["asked"] = asked;
    }
    // Launch forms an agent filled in while nobody was watching.
    let launches = crate::launch::waiting_on(&app.db, &login).await?;
    if !launches.is_empty() {
        result["launches"] = json!(launches);
    }
    // Threads where roles went back and forth until waking stopped.
    let messages = crate::messages::waiting_on(&app.db, &login).await?;
    if messages.as_array().is_some_and(|m| !m.is_empty()) {
        result["messages"] = messages;
    }
    // Open secrets seen in an agent's context.
    let exposures = crate::exposure::recent(&app.db, &login).await?;
    if !exposures.is_empty() {
        result["exposures"] = json!(exposures);
    }
    // What the audit after a release found in the public repository.
    let leaks = crate::audit::open(&app.db, &login).await?;
    if !leaks.is_empty() {
        result["leaks"] = json!(leaks);
    }
    Ok(Json(result))
}

/// Hide a stopped question, or dismiss a failed or blocked turn from Check in.
pub async fn set_aside(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    // A delayed second tab may name a superseded question or failure. Only
    // ever update that exact run, never the chat's current or future turn.
    let changed = sqlx::query_scalar::<_, bool>(
        "WITH owned AS (
            SELECT r.id,r.question IS NOT NULL AS asked,
                CASE WHEN r.question IS NOT NULL THEN r.question_set_aside
                     ELSE r.issue_dismissed IS NOT DISTINCT FROM r.finished_at END AS done
            FROM runs r JOIN conversations c ON r.conversation_id=c.id
            WHERE r.id=$1 AND c.owner_login=$2
              AND (r.question IS NOT NULL OR r.status IN ('failed','blocked'))
              AND ((c.project_id IS NULL AND c.role='OPS' AND c.owner_login=$3)
                OR EXISTS (SELECT FROM members m WHERE m.project_id=c.project_id
                           AND m.login=c.owner_login FOR SHARE))
            FOR UPDATE OF r
         ), dismissed AS (
            UPDATE runs SET question_set_aside=question_set_aside OR owned.asked,
                issue_dismissed=CASE WHEN owned.asked THEN issue_dismissed ELSE finished_at END
            FROM owned WHERE runs.id=owned.id AND NOT owned.done
         )
         SELECT NOT done FROM owned",
    )
    .bind(id)
    .bind(&login)
    .bind(LOCAL)
    .fetch_one(&app.db)
    .await?;
    if changed {
        app.private_changed_in(&login, What::of(id));
    }
    Ok(Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_one_line_of_what_fits() {
        assert_eq!(
            line(" Which tax rate? \n").as_deref(),
            Some("Which tax rate?")
        );
        for text in [" ", "First\rSecond", "First\u{2028}Second", "First\0Second"] {
            assert_eq!(line(text), None, "{text}");
        }
        let long = line(&"水".repeat(400)).unwrap();
        assert!(long.chars().count() == 360 && long.ends_with('…'));
    }
}
