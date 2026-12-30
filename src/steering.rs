//! An update belongs to one active run, and its UUID identifies retries.
//! An acknowledged correction joins the conversational history. An ambiguous
//! delivery stays visible but is never replayed to a provider.
use crate::{Api, App, api::text, auth::Operator, bad, conflict};
use anyhow::Result;
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::Notify;
use uuid::Uuid;

/// One permit per turn. A shared Notify may wake an unrelated CLI, and
/// notify_waiters alone drops updates while the intended CLI is busy.
/// The database holds the messages in order. A permit only says to look.
#[derive(Default)]
pub(crate) struct Signals(Mutex<HashMap<Uuid, Weak<Notify>>>);

impl Signals {
    pub(crate) fn listen(&self, run: Uuid) -> Arc<Notify> {
        let mut live = self.0.lock().expect("steering inboxes");
        live.retain(|_, entry| entry.strong_count() > 0);
        if let Some(signal) = live.get(&run).and_then(Weak::upgrade) {
            return signal;
        }
        let signal = Arc::new(Notify::new());
        live.insert(run, Arc::downgrade(&signal));
        signal
    }

    pub(crate) fn wake(&self, run: Uuid) {
        let live = self.0.lock().expect("steering inboxes");
        if let Some(signal) = live.get(&run).and_then(Weak::upgrade) {
            signal.notify_one();
        }
    }
}

#[derive(Deserialize)]
pub struct Update {
    id: Uuid,
    body: String,
    stage: Option<String>,
    round: Option<i32>,
    unit: Option<i32>,
    /// Another role wrote it. A request never carries it.
    #[serde(skip)]
    passed_on: bool,
    /// Added to this update (src/files.rs).
    #[serde(default)]
    files: Vec<Uuid>,
}

impl Update {
    /// What a role passes on to the stage that runs now.
    pub(crate) fn now(
        body: &str,
        stage: Option<String>,
        round: Option<i32>,
        unit: Option<i32>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            body: body.into(),
            stage,
            round,
            unit,
            passed_on: true,
            files: Vec::new(),
        }
    }
}

pub async fn send(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
    headers: axum::http::HeaderMap,
    Json(update): Json<Update>,
) -> Api {
    let unspoken = update.body.trim().is_empty() && !update.files.is_empty();
    let body = if unspoken {
        crate::files::SILENT
    } else {
        text(&update.body, 16384)?
    };
    if update.id.is_nil() {
        return Err(bad("A message ID is required."));
    }
    let mut tx = app.db.begin().await?;
    let (open, stage, round, multi, unit, titles, project, conversation) = sqlx::query_as::<_, (bool, Option<String>, Option<i32>, bool, Option<i32>, Option<Value>, Uuid, Uuid)>(
        "SELECT r.input_open AND r.status='running' AND NOT r.cancel_requested,r.delivery->>'stage',
             jsonb_array_length(r.delivery->'rounds')+1, coalesce((r.delivery->>'repairs')::int>0 AND jsonb_array_length(r.delivery->'rounds')>=2,false), (r.delivery->>'active_unit')::int,
             CASE WHEN $3 THEN (SELECT jsonb_object_agg(item->>'id',item->'title')
                FROM jsonb_array_elements(r.delivery->'units') AS units(item) WHERE item->>'id' IS NOT NULL) END,
             c.project_id,c.id
        FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
        WHERE r.id=$1 AND c.owner_login=$2 FOR UPDATE OF r",
    )
    .bind(run)
    .bind(&login)
    .bind(crate::api::wants_references(&headers))
    .fetch_one(&mut *tx)
    .await?;
    if let Some((same, state, original_unit)) = sqlx::query_as::<_, (bool, String, Option<i32>)>(
        "SELECT body=$3 AND unspoken=$4 AND ARRAY(
            SELECT id FROM chat_files WHERE run_id=$1 AND input_id=$2 ORDER BY position
         )=$5, status,unit FROM run_inputs WHERE run_id=$1 AND id=$2",
    )
    .bind(run)
    .bind(update.id)
    .bind(body)
    .bind(unspoken)
    .bind(&update.files)
    .fetch_optional(&mut *tx)
    .await?
    {
        if !same {
            return Err(conflict("Message ID already used."));
        }
        // A disconnected request can commit before it wakes the runner.
        // A retry can wake it again without enqueuing a second message.
        if open && state == "pending" {
            app.input.wake(run);
        }
        return Ok(Json(receipt(update.id, &state, original_unit, titles)));
    }
    if !open || !matches!(stage.as_deref(), None | Some("development" | "repair")) {
        return Err(conflict(
            "This step cannot take live updates; your draft is still here.",
        ));
    }
    if update.unit != unit {
        return Err(conflict(
            "The active work unit changed. Review your draft before sending it again.",
        ));
    }
    if (update.stage.is_some() && update.stage != stage)
        || (update.round.is_some() && update.round != round)
        || (multi && stage.as_deref() == Some("repair") && update.round.is_none())
    {
        return Err(conflict(
            "The active delivery stage changed. Review your draft before sending it again.",
        ));
    }
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM run_questions WHERE run_id=$1 AND closed_at IS NULL)",
    )
    .bind(run)
    .fetch_one(&mut *tx)
    .await?
    {
        return Err(conflict("Allow or deny the waiting command first."));
    }
    sqlx::query(
        "INSERT INTO run_inputs(id,run_id,body,stage,round,unit,passed_on,unspoken) VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(update.id)
    .bind(run)
    .bind(body)
    .bind(stage)
    .bind(round)
    .bind(unit)
    .bind(update.passed_on)
    .bind(unspoken)
    .execute(&mut *tx)
    .await?;
    let to = crate::files::Message {
        project,
        conversation,
        run,
        input: Some(update.id),
    };
    crate::files::attach(&mut tx, &login, to, &update.files).await?;
    // Dropping the HTTP request during COMMIT must not strand a committed
    // message. Complete the wake even when the response cannot be delivered.
    tokio::spawn(async move {
        tx.commit().await?;
        app.input.wake(run);
        app.private_changed(&login);
        Ok::<(), sqlx::Error>(())
    })
    .await
    .map_err(|_| conflict("Could not confirm submission. Retry the same update."))??;
    Ok(Json(receipt(update.id, "pending", unit, titles)))
}

fn receipt(id: Uuid, status: &str, unit: Option<i32>, titles: Option<Value>) -> Value {
    let mut item = json!({"id":id,"status":status});
    if let Some(unit) = unit {
        item["unit"] = json!(unit);
        // A retry may target an earlier unit than the active one.
        if let Some(titles) = titles
            && let Some(title) = titles[unit.to_string()].as_str()
        {
            item["unit_ref"] = json!({"number":unit,"title":title});
        }
    }
    item
}

pub struct Inbox {
    pub app: App,
    pub run: Uuid,
    pub(crate) signal: Arc<Notify>,
    pub login: String,
    pub questions: Option<crate::held::Grant>,
    /// The project rules this turn has.
    pub rules: Option<crate::rules::Rules>,
    /// The model answered something in this attempt.
    pub spoke: std::sync::atomic::AtomicBool,
    /// The folder this turn finds the chat's files in, and whether it lies
    /// beside the project instead of in a checkout.
    pub(crate) place: std::sync::Mutex<Option<(crate::full::Stage, bool)>>,
}

#[derive(sqlx::FromRow)]
pub struct Input {
    pub id: Uuid,
    invocation: Uuid,
    // The public retry key is unique only within this run. A resumed
    // provider can deduplicate message UUIDs across the entire session.
    pub native_id: Uuid,
    pub body: String,
    /// In base64, as in `runner::Job`.
    #[sqlx(skip)]
    pub pictures: Vec<String>,
}

impl Inbox {
    pub async fn open(&self) -> Result<()> {
        sqlx::query("UPDATE runs SET input_open=true,input_invocation=gen_random_uuid(),progress='Working on your request' WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id")
            .bind(self.run).fetch_one(&self.app.db).await?;
        self.app.private_changed(&self.login);
        // Check for updates that were queued before a pause or restart.
        // Every settlement wakes the same inbox to drain the next item.
        self.signal.notify_one();
        Ok(())
    }
    /// The model's first words of this attempt, in this native session. From
    /// here on a cut turn continues instead of starting over (src/resume.rs).
    /// Reviewed work records its steps itself.
    pub async fn began(&self, session: Option<Uuid>) -> Result<()> {
        if self.spoke.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        sqlx::query(
            "UPDATE runs SET began=true,live_session=$2
             WHERE id=$1 AND status='running' AND delivery IS NULL",
        )
        .bind(self.run)
        .bind(session)
        .execute(&self.app.db)
        .await?;
        Ok(())
    }
    pub fn said(&self) -> bool {
        self.spoke.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub async fn close(&self) -> Result<()> {
        sqlx::query("UPDATE runs SET input_open=false WHERE id=$1 AND input_open")
            .bind(self.run)
            .execute(&self.app.db)
            .await?;
        self.app.private_changed(&self.login);
        Ok(())
    }
    /// One adapter reads this run. An interrupt only stops the current
    /// answer. Keep the correction queued until the adapter can send it.
    pub async fn next(&self) -> Result<Option<Input>> {
        Ok(sqlx::query_as::<_, Input>(
            "SELECT i.id,i.body,gen_random_uuid() AS native_id,r.input_invocation AS invocation
             FROM run_inputs i JOIN runs r ON r.id=i.run_id
             JOIN conversations c ON c.id=r.conversation_id JOIN members m ON m.login=c.owner_login AND m.project_id=c.project_id
             WHERE r.id=$1 AND r.status='running' AND r.input_open AND NOT r.cancel_requested AND i.status='pending'
             AND i.unit IS NOT DISTINCT FROM (r.delivery->>'active_unit')::int
             AND i.stage IS NOT DISTINCT FROM (r.delivery->>'stage')
             AND i.round IS NOT DISTINCT FROM (jsonb_array_length(r.delivery->'rounds')+1)
             ORDER BY i.position LIMIT 1",
        )
        .bind(self.run)
        .fetch_optional(&self.app.db)
        .await?)
    }

    /// Prepare only after any interrupt handshake. Commit the claim just
    /// before writing the prompt so a lost acknowledgement cannot replay it.
    pub async fn dispatch(&self, mut update: Input) -> Result<Input> {
        if let Some(guide) = crate::doc_context::requested(&update.body) {
            update.body = format!("{}\nOperator correction\n{}", guide.text, update.body);
        }
        if let Some(rules) = &self.rules
            && let Some(changed) = rules.update().await?
        {
            update.body = format!("{changed}\n{}", update.body);
        }
        self.bring(&mut update).await;
        if let Some(open) = crate::questions::still_open(&self.app, self.run).await? {
            update.body += &format!("\n\n(Host note: still open with the person: {open}.)");
        }
        sqlx::query(
            "UPDATE run_inputs i SET status='sending' FROM runs r
             JOIN conversations c ON c.id=r.conversation_id JOIN members m ON m.login=c.owner_login AND m.project_id=c.project_id
             WHERE i.run_id=$1 AND i.id=$2 AND i.status='pending' AND r.id=i.run_id
             AND r.input_invocation=$3 AND r.status='running' AND r.input_open AND NOT r.cancel_requested
             RETURNING i.id",
        )
        .bind(self.run)
        .bind(update.id)
        .bind(update.invocation)
        .fetch_one(&self.app.db)
        .await?;
        self.app.private_changed(&self.login);
        Ok(update)
    }
    /// The files that came with an update. They reach the turn before it does.
    async fn bring(&self, update: &mut Input) {
        let place = self.place.lock().expect("a turn's folder").clone();
        let Some((stage, aside)) = place else { return };
        let Ok(files) = crate::files::given(&self.app, self.run, Some(update.id), aside).await
        else {
            return;
        };
        if files.note.is_empty() {
            return;
        }
        if let Err(e) = crate::files::put_in(&self.app, self.run, &stage, Some(update.id)).await {
            eprintln!("Could not give a turn the chat's files: {e}");
        }
        update.body += &files.note;
        let lead = sqlx::query_as::<_, (Uuid, String, Option<String>)>(
            "SELECT c.project_id,r.provider,r.model FROM runs r JOIN conversations c ON c.id=r.conversation_id
             WHERE r.id=$1",
        )
        .bind(self.run)
        .fetch_one(&self.app.db)
        .await;
        if let Ok((project, provider, model)) = lead {
            let lead = crate::models::Lead {
                provider,
                model,
                effort: None,
            };
            let (pictures, told) = files.seen_by(&self.app, &self.login, project, &lead).await;
            update.pictures = pictures;
            update.body += &told;
        }
    }
    pub async fn settle(&self, id: Uuid, accepted: bool) -> Result<()> {
        let update = sqlx::query_scalar::<_, String>(
            "UPDATE run_inputs SET status=CASE WHEN $3 THEN 'accepted' ELSE 'missed' END,
            accepted_at=CASE WHEN $3 THEN now() END WHERE run_id=$1 AND id=$2
            AND (status='sending' OR (NOT $3 AND status='pending')) RETURNING body",
        )
        .bind(self.run)
        .bind(id)
        .bind(accepted)
        .fetch_optional(&self.app.db)
        .await?;
        if accepted && let Some(guide) = update.as_deref().and_then(crate::doc_context::requested) {
            // Keep the most recent accepted selection for “continue”.
            sqlx::query(
                "UPDATE runs SET skills=array_append(array_remove(skills,'subfloor-docs'),'subfloor-docs'),
                 context_stats=context_stats || jsonb_build_object('docs',$2::jsonb) WHERE id=$1",
            )
            .bind(self.run)
            .bind(guide.receipt)
            .execute(&self.app.db)
            .await?;
        }
        self.signal.notify_one();
        self.app.private_changed(&self.login);
        Ok(())
    }
}

pub async fn notified(inbox: Option<&Inbox>) {
    match inbox {
        Some(box_) => box_.signal.notified().await,
        None => std::future::pending::<()>().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn a_permit_survives_a_busy_turn_and_never_moves_to_another_run() {
        let signals = Signals::default();
        let [first, busy, last] = std::array::from_fn(|_| Uuid::new_v4());
        let a = signals.listen(first);
        let b = signals.listen(busy);
        let c = signals.listen(last);
        let mut waiting = std::pin::pin!(a.notified());
        waiting.as_mut().enable();
        signals.wake(busy);
        signals.wake(busy);
        timeout(Duration::from_secs(1), b.notified()).await.unwrap();
        signals.wake(last);
        timeout(Duration::from_secs(1), c.notified()).await.unwrap();
        assert!(
            timeout(Duration::from_millis(10), &mut waiting)
                .await
                .is_err()
        );
        signals.wake(first);
        timeout(Duration::from_secs(1), waiting).await.unwrap();
        drop(b);
        signals.wake(busy);
        let next = signals.listen(busy);
        assert!(
            timeout(Duration::from_millis(10), next.notified())
                .await
                .is_err()
        );
    }
}
