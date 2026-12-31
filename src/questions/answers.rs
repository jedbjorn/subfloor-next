//! Bringing what the person sent back to an agent. It is saved already
//! (`person`), so nothing here can lose it: a turn that asked and still runs
//! gets it live, reviewed work at the end of the step that waits for it, and
//! otherwise the chat is woken with it. A failed try is repeated.
use crate::{
    App,
    api::{Turn, enqueue},
    models::Selection,
    ops::{Cause, Place},
};
use anyhow::{Result, anyhow, bail};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

static DUE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Bring saved answers to their agents now.
pub(crate) fn wake_soon() {
    DUE.notify_one();
}

pub async fn worker(app: App, mut shutdown: watch::Receiver<bool>) {
    let mut events = app.events.subscribe();
    while !*shutdown.borrow() {
        if let Err(e) = deliver(&app).await {
            eprintln!("Answers wait for the next try: {e:#}");
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = DUE.notified() => {}
            _ = events.recv() => {}
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
    }
}

/// Live updates that did not arrive wait for a turn again. The update's
/// entry goes: the answers stay as they were sent.
async fn reclaim(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "WITH arrived AS (
            UPDATE question_answers a SET delivered_at=now() FROM run_inputs i
            WHERE a.delivered_at IS NULL AND a.place='live' AND i.run_id=a.run_id AND i.id=a.id AND i.status='accepted' RETURNING a.id
        ), lost AS (
            DELETE FROM run_inputs i USING question_answers a,runs r
            WHERE a.delivered_at IS NULL AND a.place='live' AND i.run_id=a.run_id AND i.id=a.id AND r.id=i.run_id
              AND (i.status IN ('missed','unconfirmed') OR (i.status='pending' AND (NOT r.input_open
                   OR i.unit IS DISTINCT FROM (r.delivery->>'active_unit')::int
                   OR i.stage IS DISTINCT FROM r.delivery->>'stage'
                   OR i.round IS DISTINCT FROM jsonb_array_length(r.delivery->'rounds')+1)))
            RETURNING i.id
        )
        UPDATE question_answers SET run_id=NULL,place=NULL WHERE id IN (SELECT id FROM lost)",
    )
    .execute(&app.db)
    .await
    .map(drop)
}

#[derive(sqlx::FromRow)]
struct Due {
    id: Uuid,
    owner_login: String,
    project_id: Option<Uuid>,
    role: String,
    conversation_id: Option<Uuid>,
    title: String,
    /// The turn at work that should get it, and whether it takes input now.
    turn: Option<Uuid>,
    open: bool,
}

/// The turn that asked while its work is not over, also paused at a limit or
/// after its review rounds; else the one its chat has running meanwhile. An
/// answer waits while its person cannot use that chat.
const DUE_NOW: &str = "SELECT a.id,a.owner_login,a.project_id,a.role,a.conversation_id,a.title,t.id AS turn,
        coalesce(t.status='running' AND t.input_open,false) AS open
     FROM question_answers a LEFT JOIN LATERAL (
        SELECT r.id,r.status,r.input_open FROM runs r WHERE NOT r.cancel_requested
          AND r.conversation_id=a.conversation_id
          AND ((r.id=a.asked_run AND (r.status IN ('queued','running') OR (r.status='blocked'
                  AND (r.resume_at IS NOT NULL OR r.delivery->>'stage' IN ('limited','escalated')))))
              OR (r.status='running' AND r.delivery IS NULL))
        ORDER BY r.id=a.asked_run DESC LIMIT 1) t ON true
     WHERE a.delivered_at IS NULL AND a.run_id IS NULL AND a.retry_at<=now()
       AND role_open(a.project_id,a.role,a.owner_login) ORDER BY a.created_at LIMIT 100";

async fn deliver(app: &App) -> Result<()> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM question_answers WHERE delivered_at IS NULL)",
    )
    .fetch_one(&app.db)
    .await?
    {
        return Ok(());
    }
    reclaim(app).await?;
    let mut woken: Vec<Uuid> = Vec::new();
    for due in sqlx::query_as::<_, Due>(DUE_NOW).fetch_all(&app.db).await? {
        let result = match due.turn {
            Some(turn) if due.open => live(app, &due, turn).await,
            // It starts or ends, or a reviewer has the work now: soon.
            Some(_) => continue,
            // Two answers for one chat go in one turn.
            None if due.conversation_id.is_some_and(|c| woken.contains(&c)) => continue,
            None => {
                woken.extend(due.conversation_id);
                wake(app, &due).await
            }
        };
        if let Err(e) = result {
            eprintln!("Could not bring an answer to its agent: {e:#}");
            sqlx::query(
                "UPDATE question_answers SET retry_at=now()+interval '30 seconds' WHERE id=$1",
            )
            .bind(due.id)
            .execute(&app.db)
            .await?;
        }
    }
    Ok(())
}

/// Into the turn that works, like the person's own update to it.
async fn live(app: &App, due: &Due, turn: Uuid) -> Result<()> {
    let sent = sqlx::query(
        "WITH target AS (
            SELECT r.id,r.delivery,r.conversation_id FROM runs r WHERE r.id=$2 AND r.status='running' AND r.input_open AND NOT r.cancel_requested
        ), given AS (
            UPDATE question_answers a SET run_id=t.id,place='live' FROM target t
            WHERE a.id=$1 AND a.conversation_id=t.conversation_id AND a.delivered_at IS NULL AND a.run_id IS NULL
              AND role_open(a.project_id,a.role,a.owner_login) RETURNING a.id,a.body
        )
        INSERT INTO run_inputs(id,run_id,body,stage,round,unit)
        SELECT g.id,t.id,g.body,t.delivery->>'stage',jsonb_array_length(t.delivery->'rounds')+1,(t.delivery->>'active_unit')::int
        FROM given g,target t",
    )
    .bind(due.id)
    .bind(turn)
    .execute(&app.db)
    .await?;
    if sent.rows_affected() > 0 {
        app.input.wake(turn);
        app.private_changed(&due.owner_login);
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Last {
    id: Uuid,
    mini_return: Option<Uuid>,
    kind: String,
    workload: Option<String>,
    delivered: bool,
    busy: bool,
}

/// A new turn in the chat, with every answer that waits for it.
async fn wake(app: &App, due: &Due) -> Result<()> {
    let mut tx = app.db.begin().await?;
    // A message of the person's own can take the answers at the same time.
    let last = sqlx::query_as::<_, Last>(
        "SELECT r.id,r.kind,r.workload,r.delivery IS NOT NULL AS delivered,
            CASE WHEN r.temporary_mini THEN r.id ELSE r.mini_return END AS mini_return,
            EXISTS(SELECT FROM runs b WHERE b.conversation_id=c.id AND b.status IN ('queued','running')) AS busy
         FROM conversations c JOIN LATERAL (SELECT * FROM runs WHERE conversation_id=c.id AND live_drive IS NULL
             ORDER BY created_at DESC,id DESC LIMIT 1) r ON true WHERE c.id=$1 FOR UPDATE OF c",
    )
    .bind(due.conversation_id)
    .fetch_optional(&mut *tx)
    .await?;
    if last.as_ref().is_some_and(|l| l.busy) {
        return Ok(());
    }
    let rows = sqlx::query_as::<_, (Uuid, String, Option<Uuid>, bool, bool, Option<Uuid>, Option<String>, bool)>(
        "SELECT a.id,a.body,a.asked_run,coalesce(r.delivery IS NOT NULL,false),coalesce(r.setup_grant IS NOT NULL,false),r.role_message,
            CASE WHEN r.answer='' OR r.status NOT IN ('complete','verified','blocked','failed') THEN left(r.prompt,4000) END,
            a.passed_on
         FROM question_answers a LEFT JOIN runs r ON r.id=a.asked_run AND r.conversation_id=a.conversation_id
         WHERE (a.id=$1 OR a.conversation_id=$2) AND a.conversation_id IS NOT DISTINCT FROM $2
           AND a.owner_login=$3 AND a.project_id IS NOT DISTINCT FROM $4
           AND a.delivered_at IS NULL AND a.run_id IS NULL
           AND (r.id IS NULL OR NOT (r.status IN ('queued','running') OR (r.status='blocked'
               AND (r.resume_at IS NOT NULL OR coalesce(r.delivery->>'stage','') IN ('limited','escalated'))))) ORDER BY a.created_at FOR UPDATE OF a",
    )
    .bind(due.id)
    .bind(due.conversation_id)
    .bind(&due.owner_login)
    .bind(due.project_id)
    .fetch_all(&mut *tx)
    .await?;
    // As much as one message holds; the rest follows with the next turn.
    let mut prompt = String::new();
    let mut ids = Vec::new();
    // A turn that was stopped is not in the chat's history: say what it was.
    let mut stopped: Vec<String> = Vec::new();
    let (mut own, mut reviewed) = (false, false);
    // The answer gives the new turn no more than the turn that asked had.
    let (mut setup, mut message) = (true, None);
    let mut second_hand = false;
    for (id, body, asked, delivered, granted, from, request, passed_on) in rows {
        if !prompt.is_empty() && prompt.len() + body.len() > 30_000 {
            break;
        }
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt += &body;
        ids.push(id);
        own |= last.as_ref().is_some_and(|l| Some(l.id) == asked);
        reviewed |= delivered;
        setup &= granted;
        message = message.or(from);
        second_hand |= passed_on;
        if let Some(request) = request.filter(|r| !stopped.contains(r)) {
            stopped.push(request);
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    for request in &stopped {
        prompt +=
            &format!("\n\nYou asked while working on this request, which was stopped:\n{request}");
    }
    if reviewed {
        prompt += "\nThe work that asked this has ended. Check whether its result still fits the answer. If it does not, say what to change and offer to start it.";
    }
    let run = match due.project_id {
        project if due.role == "OPS" => {
            // The owner's answer is their own word. One a role passed on
            // gives the turn no more than the turn that asked had.
            let cause = if second_hand {
                Cause::asked(&mut tx, &ids).await?
            } else {
                Cause::Owner
            };
            let place = Place {
                login: due.owner_login.clone(),
                project,
            };
            crate::ops::wake(
                &mut tx,
                app,
                &place,
                due.conversation_id,
                &due.title,
                &prompt,
                message,
                cause,
            )
            .await?
        }
        None => bail!("Only DevOps asks without a project"),
        Some(project) => {
            // A Build that asked goes on as a Build; anything else as an Ask.
            let build = own
                && last
                    .as_ref()
                    .is_some_and(|l| l.kind == "build" && !l.delivered);
            let turn = |kind: &str| {
                let turn = match (&last, due.conversation_id) {
                    (Some(l), Some(chat)) => {
                        let workload = l.workload.clone().unwrap_or_else(|| "medium".into());
                        let selection = Selection::continuing(workload, l.id);
                        let mut turn =
                            Turn::follow_up(chat, kind.into(), prompt.clone(), selection);
                        // Only an automatic answer inherits the temporary
                        // worker. A deliberate named turn starts normally.
                        turn.mini_return = l.mini_return;
                        turn
                    }
                    _ => Turn::answered(&due.role, prompt.clone()),
                };
                // ADM that asked during its setup goes on with it.
                if setup { turn.by_person() } else { turn }
            };
            let rid = Uuid::new_v4();
            let login = &due.owner_login;
            let mut point = sqlx::Acquire::begin(&mut *tx).await?;
            let mut receipt = enqueue(
                app,
                &mut point,
                project,
                login,
                turn(if build { "build" } else { "ask" }),
                rid,
            )
            .await;
            if receipt.is_ok() {
                point.commit().await?;
            } else {
                point.rollback().await?;
                if build {
                    // New Builds can be paused on the dev machine.
                    receipt = enqueue(app, &mut tx, project, login, turn("ask"), rid).await;
                }
            }
            let _ = receipt.map_err(|e| anyhow!(e.1))?;
            if last.is_none() {
                sqlx::query(
                    "UPDATE conversations SET title=$2 WHERE id=(SELECT conversation_id FROM runs WHERE id=$1)",
                )
                .bind(rid)
                .bind(&due.title)
                .execute(&mut *tx)
                .await?;
            }
            rid
        }
    };
    sqlx::query(
        "UPDATE question_answers SET run_id=$2,place='woke',delivered_at=now(),
            conversation_id=(SELECT conversation_id FROM runs WHERE id=$2) WHERE id=ANY($1)",
    )
    .bind(&ids)
    .bind(run)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed();
    app.private_changed(&due.owner_login);
    crate::scheduler::wake();
    Ok(())
}

/// The answers a starting turn reads with the person's own message: those
/// waiting for its chat, and again what it read before it was cut off.
pub(crate) async fn read(app: &App, run: Uuid) -> sqlx::Result<String> {
    let bodies = sqlx::query_scalar::<_, String>(
        "WITH chat AS (SELECT conversation_id AS id FROM runs WHERE id=$1), taken AS (
            UPDATE question_answers a SET run_id=$1,place='read',delivered_at=now() FROM chat
            WHERE a.conversation_id=chat.id AND a.delivered_at IS NULL AND a.run_id IS NULL
              AND NOT EXISTS(SELECT FROM runs r WHERE r.id=a.asked_run AND r.conversation_id=chat.id AND r.id<>$1 AND r.status IN ('queued','running'))
            RETURNING a.body,a.created_at)
         SELECT body FROM (SELECT * FROM taken UNION ALL
            SELECT body,created_at FROM question_answers WHERE run_id=$1 AND place='read') t ORDER BY created_at",
    )
    .bind(run)
    .fetch_all(&app.db)
    .await?;
    Ok(bodies
        .into_iter()
        .map(|body| format!("\n{body}\n"))
        .collect())
}

/// REV judges this work with every answer given until now (its scope lists
/// them), so none of them waits for a turn any more.
pub(crate) async fn reviewed(app: &App, run: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE question_answers SET run_id=$1,place='read',delivered_at=now(),
            stage=(SELECT delivery->>'stage' FROM runs WHERE id=$1)
         WHERE asked_run=$1 AND conversation_id=(SELECT conversation_id FROM runs WHERE id=$1)
           AND delivered_at IS NULL AND run_id IS NULL",
    )
    .bind(run)
    .execute(&app.db)
    .await
    .map(drop)
}

/// What a missed question tells reviewed work.
fn receipt(questions: &str) -> String {
    format!(
        "Host receipt, not the person's words: no answer came in time to:\n{questions}Decide this yourself the way the person usually decides: read active decisions with project_records and use only current guidance for this project and the feature in scope. End your final reply with a fenced block tagged liberties holding a JSON array of these choices, for example [{{\"what\":\"Rounded totals to cents\",\"why\":\"No answer came\",\"decision\":\"Decision #4\",\"variance\":\"small: the spec leaves rounding open\"}}]. variance says how far it moves from the spec: none, small or large, and how. The question stays open: a later answer is a correction."
    )
}

/// After an editing step of reviewed work: wait until each question it asked
/// is settled or its ten minutes are over, and say how to go on. None when
/// nothing is left to tell, or the work was stopped.
pub(crate) async fn after_step(
    app: &App,
    run: Uuid,
    login: &str,
    stop: &mut watch::Receiver<bool>,
) -> Result<Option<String>> {
    const OPEN: &str = "SELECT coalesce((SELECT status<>'running' OR cancel_requested FROM runs WHERE id=$1),true),
        (SELECT (extract(epoch FROM max(due_at)-clock_timestamp())*1000)::float8 FROM questions
         WHERE run_id=$1 AND status='open' AND missed_at IS NULL AND due_at>clock_timestamp())";
    let mut said = false;
    loop {
        let (over, left): (bool, Option<f64>) =
            sqlx::query_as(OPEN).bind(run).fetch_one(&app.db).await?;
        if over || *stop.borrow() {
            return Ok(None);
        }
        let Some(left) = left else { break };
        if !said {
            said = true;
            sqlx::query("UPDATE runs SET progress='DEV waits for your answer' WHERE id=$1 AND status='running'")
                .bind(run)
                .execute(&app.db)
                .await?;
            // The clock of the work stops here.
            sqlx::query(
                "UPDATE questions SET waited_at=clock_timestamp() WHERE run_id=$1 AND status='open' AND missed_at IS NULL AND due_at>clock_timestamp()",
            )
            .bind(run)
            .execute(&app.db)
            .await?;
            app.private_changed(login);
        }
        let left = Duration::from_millis(left.max(0.0) as u64 + 20);
        tokio::select! {
            _ = stop.changed() => {}
            _ = tokio::time::sleep(left.min(Duration::from_secs(1))) => {}
        }
    }
    reclaim(app).await?;
    let mut tx = app.db.begin().await?;
    let answers: Vec<String> = sqlx::query_scalar(
        "WITH taken AS (UPDATE question_answers SET run_id=$1,place='read',delivered_at=now(),
                stage=(SELECT delivery->>'stage' FROM runs WHERE id=$1)
            WHERE asked_run=$1 AND conversation_id=(SELECT conversation_id FROM runs WHERE id=$1)
           AND delivered_at IS NULL AND run_id IS NULL RETURNING body,created_at)
         SELECT body FROM taken ORDER BY created_at",
    )
    .bind(run)
    .fetch_all(&mut *tx)
    .await?;
    let missed: Option<String> = sqlx::query_scalar(
        "WITH missed AS (UPDATE questions SET missed_at=now(),changed_at=now()
            WHERE run_id=$1 AND status='open' AND missed_at IS NULL AND due_at IS NOT NULL RETURNING number,body)
         SELECT string_agg('- Q'||number||': '||body||E'\\n','' ORDER BY number) FROM missed",
    )
    .bind(run)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    app.private_changed(login);
    let mut text = answers.join("\n\n");
    if let Some(missed) = missed {
        if !text.is_empty() {
            text += "\n\n";
        }
        text += &receipt(&missed);
    }
    Ok((!text.is_empty()).then_some(text))
}
