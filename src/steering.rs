//! An update belongs to one active run, and its UUID identifies retries.
//! An acknowledged correction joins the conversational history. One that the
//! turn's answer cannot have seen, or whose receipt never came, opens the next
//! turn of the same session (`Inbox::rest`). The answer stays.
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

/// What a turn may answer with instead of words.
#[derive(Clone)]
pub(crate) enum Offered {
    Nothing,
    /// A setup operation with this handle.
    Setup(String),
    /// ADM without a setup turn: an operation is refused, never shown.
    NoSetup,
    /// An instruction for active work.
    Routes,
}

impl Offered {
    /// Whether the host takes the whole answer as such an instruction.
    pub(crate) fn takes(&self, answer: &str) -> bool {
        use crate::{delivery::routes, environments::operations};
        match self {
            Self::Nothing => false,
            Self::Setup(handle) => operations::proposes(answer, handle),
            Self::NoSetup => operations::proposal(answer),
            Self::Routes => routes::instruction(answer).is_some(),
        }
    }
}

#[derive(Clone)]
pub struct Inbox {
    pub app: App,
    pub run: Uuid,
    pub(crate) signal: Arc<Notify>,
    pub login: String,
    pub questions: Option<crate::held::Grant>,
    /// The project rules this turn has.
    pub rules: Option<crate::rules::Rules>,
    /// The model answered something in this attempt.
    pub spoke: Arc<std::sync::atomic::AtomicBool>,
    /// The update this turn opens with, until the model answers something.
    pub(crate) opening: Arc<Mutex<Option<Uuid>>>,
    /// What the host would carry out instead of showing it.
    pub(crate) offered: Offered,
    /// The folder this turn finds the chat's files in, and whether it lies
    /// beside the project instead of in a checkout.
    pub(crate) place: Arc<Mutex<Option<(crate::full::Stage, bool)>>>,
}

const CLOSE: &str = "UPDATE runs SET input_open=false WHERE id=$1 AND input_open";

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
        self.opened().await?;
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
    /// The turn that opened with an update reached the model with it.
    pub(crate) async fn opened(&self) -> Result<()> {
        let update = self.opening.lock().expect("a turn's opening").take();
        match update {
            Some(id) => self.settle(id).await,
            None => Ok(()),
        }
    }
    pub fn said(&self) -> bool {
        self.spoke.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub async fn close(&self) -> Result<()> {
        sqlx::query(CLOSE)
            .bind(self.run)
            .execute(&self.app.db)
            .await?;
        self.app.private_changed(&self.login);
        Ok(())
    }
    /// One adapter reads this run. An interrupt only stops the current
    /// answer. Keep the correction queued until the adapter can send it.
    pub async fn next(&self) -> Result<Option<Input>> {
        self.oldest(&self.app.db).await
    }

    /// The oldest update the turn that just answered did not see. With none
    /// left the inbox closes, in the same step, so none can slip in between.
    pub async fn rest(&self) -> Result<Option<Input>> {
        let mut tx = self.app.db.begin().await?;
        // Sending an update takes this row first.
        sqlx::query("SELECT FROM runs WHERE id=$1 FOR UPDATE")
            .bind(self.run)
            .execute(&mut *tx)
            .await?;
        let left = self.oldest(&mut *tx).await?;
        if left.is_none() {
            sqlx::query(CLOSE).bind(self.run).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.app.private_changed(&self.login);
        Ok(left)
    }

    /// Keep an update for the next turn: the answer cannot have seen it, or
    /// nothing says that it did. It does not go into this turn by itself.
    pub async fn again(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "UPDATE run_inputs SET status='pending',accepted_at=NULL
             WHERE run_id=$1 AND id=$2 AND status IN ('sending','accepted')",
        )
        .bind(self.run)
        .bind(id)
        .execute(&self.app.db)
        .await?;
        self.app.private_changed(&self.login);
        Ok(())
    }

    /// A person's own turn keeps what it answered so far, whatever becomes of
    /// the turn that follows. Reviewed work and setup keep their own records.
    pub async fn stands(&self, answer: &str) -> Result<()> {
        sqlx::query(
            "UPDATE runs SET answer=concat_ws(E'\\n\\n',nullif(answer,''),$2)
             WHERE id=$1 AND status='running' AND delivery IS NULL AND NOT setup_taken",
        )
        .bind(self.run)
        .bind(answer.replace('\0', ""))
        .execute(&self.app.db)
        .await?;
        Ok(())
    }

    async fn oldest(&self, db: impl sqlx::PgExecutor<'_>) -> Result<Option<Input>> {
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
        .fetch_optional(db)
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
    /// The provider confirmed this update.
    pub async fn settle(&self, id: Uuid) -> Result<()> {
        let update = sqlx::query_scalar::<_, String>(
            "UPDATE run_inputs SET status='accepted',accepted_at=now()
             WHERE run_id=$1 AND id=$2 AND status='sending' RETURNING body",
        )
        .bind(self.run)
        .bind(id)
        .fetch_optional(&self.app.db)
        .await?;
        if let Some(guide) = update.as_deref().and_then(crate::doc_context::requested) {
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

    #[test]
    fn json_is_an_instruction_only_where_the_turn_was_offered_one() {
        let router = r#"{"route":"/api","operation":"proxy"}"#;
        let fenced = format!("```json\n{router}\n```");
        for answer in [router, &fenced] {
            assert!(!Offered::Nothing.takes(answer));
            assert!(Offered::Routes.takes(answer));
        }
        let setup = Offered::Setup("1a-2b".into());
        assert!(setup.takes(router) && Offered::NoSetup.takes(router));
        assert!(setup.takes(r#"Now: {"turn":"1a-2b"}"#));
        for offered in [setup, Offered::NoSetup, Offered::Routes] {
            assert!(!offered.takes("All is well."));
        }
    }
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

    // Late, lost and refused receipts all end here: the update waits for the
    // next turn, and the inbox closes only when none is left.
    #[tokio::test]
    async fn an_unseen_update_waits_for_the_next_turn_and_answers_add_up() {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            return;
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await.unwrap();
        let app = crate::test_db::app(db.clone());
        let (run, first, second) = (Uuid::from_u128(7), Uuid::from_u128(8), Uuid::from_u128(9));
        sqlx::raw_sql(&format!(
            "ALTER TABLE projects DROP CONSTRAINT active_assignment;
             INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING;
             INSERT INTO projects(id,path,name,mode,dev,verify) VALUES('{run}','/nowhere/p','p','small','true','true');
             INSERT INTO members(project_id,login,role) VALUES('{run}','local','admin');
             INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{run}','{run}','local','DEV','chat');
             INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status) VALUES('{run}','{run}','ask','x','true','true','running');
             UPDATE runs SET input_open=true,input_invocation=gen_random_uuid() WHERE id='{run}';
             INSERT INTO run_inputs(id,run_id,body) VALUES('{first}','{run}','one'),('{second}','{run}','two')"
        ))
        .execute(&db)
        .await
        .unwrap();
        let inbox = Inbox {
            app,
            run,
            signal: Arc::new(Notify::new()),
            login: "local".into(),
            questions: None,
            rules: None,
            spoke: Default::default(),
            opening: Default::default(),
            offered: Offered::Nothing,
            place: Default::default(),
        };
        let status = async || {
            sqlx::query_scalar::<_, String>(
                "SELECT string_agg(status,',' ORDER BY position) FROM run_inputs WHERE run_id=$1",
            )
            .bind(run)
            .fetch_one(&db)
            .await
            .unwrap()
        };
        // Accepted after the answer, then without any receipt.
        for confirmed in [true, false] {
            let update = inbox.rest().await.unwrap().unwrap();
            assert_eq!(update.id, first);
            inbox.dispatch(update).await.unwrap();
            if confirmed {
                inbox.settle(first).await.unwrap();
            }
            inbox.again(first).await.unwrap();
            assert_eq!(status().await, "pending,pending");
        }
        for id in [first, second] {
            let update = inbox.rest().await.unwrap().unwrap();
            assert_eq!(update.id, id);
            inbox.dispatch(update).await.unwrap();
            inbox.stands("Answer.").await.unwrap();
            *inbox.opening.lock().unwrap() = Some(id);
            inbox.began(None).await.unwrap();
        }
        assert_eq!(status().await, "accepted,accepted");
        assert!(inbox.rest().await.unwrap().is_none());
        let (open, answer): (bool, String) =
            sqlx::query_as("SELECT input_open,answer FROM runs WHERE id=$1")
                .bind(run)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!((open, answer.as_str()), (false, "Answer.\n\nAnswer."));
    }
}
