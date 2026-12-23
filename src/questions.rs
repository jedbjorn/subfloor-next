//! One provider request, one private receipt. No new turn or permission.
//! The adapter polls Pending alongside its own input stream. Nothing owns
//! the provider pipe after that invocation exits.
use crate::{Api, App, Change, auth::Operator, bad, conflict, runner::Job, steering::Inbox};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::time::Instant;
use uuid::Uuid;

pub const GUIDANCE: &str = "When a consequential choice is still open after you checked the project, use your native question tool: brief, with real alternatives and room for their own answer. Skip routine decisions. Never request credentials, trust, permissions or approval; an answer clarifies only the authorized task.\n";

/// How long one question waits for the person. Every question gets its own.
const WAIT: Duration = Duration::from_secs(600);

/// `WAIT`, or the seconds a test on a scratch server gives instead.
fn patience() -> Duration {
    crate::scheduler::memory::test_override("SF_QUESTION_WAIT")
        .and_then(|s| s.trim().parse().ok())
        .map_or(WAIT, Duration::from_secs)
}

/// The header of a stopped command (`runner::approval`). Only the person can
/// allow one, so it waits in Check in after its time runs out.
pub const COMMAND: &str = "Command";

pub struct Grant {
    id: Uuid,
    conversation: Uuid,
    role: String,
    // Empty for the common path. Only an invocation that actually asked a
    // question needs to finalize anything before returning its result.
    invocation: Mutex<Option<Uuid>>,
    /// Milliseconds this turn spent waiting for the person. They do not
    /// count toward the turn's own time limit.
    waited: Arc<AtomicU64>,
}

impl Grant {
    pub fn new(id: Uuid, conversation: Uuid, role: String) -> Self {
        Self {
            id,
            conversation,
            role,
            invocation: Mutex::default(),
            waited: Arc::default(),
        }
    }

    pub fn waited(&self) -> Duration {
        Duration::from_millis(self.waited.load(Ordering::Relaxed))
    }
}

pub fn enabled(job: &Job) -> bool {
    matches!(job.kind.as_str(), "ask" | "build" | "sprint")
        && job.inbox.as_ref().is_some_and(|i| i.questions.is_some())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Field {
    pub header: String,
    pub question: String,
    pub options: Vec<Choice>,
    pub multiple: bool,
    pub custom: bool,
    pub min: usize,
    pub max: usize,
    /// The held command itself, when the person may allow it for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub choices: Vec<usize>,
    pub text: String,
}

fn plain(text: &str, limit: usize) -> bool {
    text.len() <= limit
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

// Native adapters reject unsupported schemas and protected fields before
// translation. Also refuse obvious requests disguised as ordinary choices.
pub(crate) fn safe(text: &str, limit: usize) -> bool {
    if !plain(text, limit) {
        return false;
    }
    let lower = text.to_lowercase().replace(['_', '-'], " ");
    ![
        "password",
        "passphrase",
        "passcode",
        "api key",
        "apikey",
        "auth code",
        "mfa code",
        "your pin",
        "security code",
        "ssh key",
        "access key",
        "private key",
        "secret",
        "credential",
        "token",
        "login",
        "sign in",
        "log in",
        "verification code",
        "one time code",
        "authorize",
        "permission",
        "approve",
        "approval",
        "grant access",
        "allow once",
        "always allow",
        "trust this",
        "connect account",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

pub(crate) fn valid(fields: &[Field]) -> bool {
    let mut seen = HashSet::new();
    (1..=8).contains(&fields.len())
        && fields.iter().all(|f| {
            let mut labels = HashSet::new();
            !f.question.trim().is_empty()
                && safe(&f.question, 1024)
                && safe(&f.header, 128)
                && seen.insert(f.question.trim().to_lowercase())
                && f.options.len() <= 20
                && f.min >= 1
                && f.min <= f.max
                && f.max <= f.options.len() + usize::from(f.custom)
                && (f.multiple || f.max == 1)
                && f.options.iter().all(|o| {
                    !o.label.trim().is_empty()
                        // The host words the choices for a held command.
                        && (safe(&o.label, 256) || f.command.is_some() && plain(&o.label, 256))
                        && safe(&o.description, 1024)
                        && labels.insert(o.label.trim().to_lowercase())
                })
        })
        && json!(fields).to_string().len() <= 32768
}

fn exchange(fields: &[Field], answers: &[Answer]) -> Option<String> {
    if fields.len() != answers.len() || answers.iter().map(|a| a.text.len()).sum::<usize>() > 16384
    {
        return None;
    }
    let mut parts = Vec::new();
    for (field, answer) in fields.iter().zip(answers) {
        let mut values = Vec::new();
        let mut selected = HashSet::new();
        for index in &answer.choices {
            if !selected.insert(index) {
                return None;
            }
            values.push(field.options.get(*index)?.label.as_str());
        }
        if !answer.text.is_empty() {
            if !field.custom || answer.text.trim().is_empty() || !plain(&answer.text, 4096) {
                return None;
            }
            values.push(answer.text.as_str());
        }
        if !(field.min..=field.max).contains(&values.len()) {
            return None;
        }
        parts.push(format!(
            "Agent asked {:?}. Operator answered {}",
            field.question,
            json!(values)
        ));
    }
    Some(parts.join("\n"))
}

pub async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
) -> Api<Json<Vec<Value>>> {
    Ok(Json(
        sqlx::query_scalar(
            "SELECT question_info(q)||jsonb_build_object('project_id',p.id,'project_name',p.name,
            'conversation_id',c.id,'title',c.title,'server_ms',run_ms(statement_timestamp()),
            'kind',r.kind,'work_ref',w.work_ref,'feature_ref',w.feature_ref,
            'unit_ref',CASE WHEN q.unit IS NOT NULL THEN (
                SELECT jsonb_build_object('number',q.unit,'title',u->>'title')
                FROM jsonb_array_elements(r.delivery->'units') u WHERE u->>'id'=q.unit::text
            ) END)
         FROM pending_questions a JOIN run_questions q ON q.id=a.id
         JOIN conversations c ON c.id=a.conversation_id JOIN projects p ON p.id=a.project_id
         JOIN runs r ON r.id=q.run_id AND r.conversation_id=c.id
         LEFT JOIN work_references w ON w.run_id=r.id AND w.project_id=p.id
             AND w.conversation_id=c.id AND w.owner_login=$1
         WHERE a.owner_login=$1 ORDER BY q.created_at,q.id",
        )
        .bind(login)
        .fetch_all(&app.db)
        .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    id: Uuid,
    #[serde(default)]
    skip: bool,
    answers: Option<Vec<Answer>>,
}

pub async fn submit(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path((run, id)): Path<(Uuid, Uuid)>,
    Json(raw): Json<Value>,
) -> Api {
    let invalid = || bad("Answer each question with the allowed choices or skip the request.");
    // Reject positional struct encodings, unknown fields and mixed actions.
    if raw.as_object().is_none_or(|v| v.len() != 2)
        || raw["answers"]
            .as_array()
            .is_some_and(|a| !a.iter().all(Value::is_object))
    {
        return Err(invalid());
    }
    let input: Submission = serde_json::from_value(raw).map_err(|_| invalid())?;
    if input.id.is_nil() || input.skip == input.answers.is_some() {
        return Err(invalid());
    }
    let mut tx = app.db.begin().await?;
    let (state, fields, previous, prior) = sqlx::query_as::<
        _,
        (
            String,
            sqlx::types::Json<Vec<Field>>,
            Option<Uuid>,
            Option<Value>,
        ),
    >(
        "SELECT q.status,q.fields,q.submission_id,q.answers FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN run_questions q ON q.run_id=r.id AND q.conversation_id=c.id AND q.role=c.role
             AND q.grant_id=m.grant_id
         WHERE r.id=$1 AND c.owner_login=$2 AND q.id=$3 FOR SHARE OF m,c FOR UPDATE OF r,q",
    )
    .bind(run)
    .bind(&login)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let answers = input.answers.as_ref().map(|a| json!(a));
    let state = if let Some(key) = previous {
        if key != input.id || prior != answers {
            return Err(conflict(
                "Someone already answered or skipped this question.",
            ));
        }
        state
    } else {
        if state != "pending" {
            return Err(conflict(
                "This question is no longer waiting for an answer.",
            ));
        }
        let body = input
            .answers
            .as_ref()
            .map(|a| exchange(&fields, a).ok_or_else(invalid))
            .transpose()?;
        sqlx::query_scalar::<_, String>(
            "UPDATE run_questions SET submission_id=$2,answers=$3,exchange=$4,
                status='submitted',submitted_at=clock_timestamp()
             WHERE id=$1 AND id IN (SELECT id FROM pending_questions WHERE id=$1)
               AND expires_at>clock_timestamp() RETURNING status",
        )
        .bind(id)
        .bind(input.id)
        .bind(answers)
        .bind(body)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("This question is no longer waiting for an answer."))?
    };
    tx.commit().await?;
    if state == "submitted" {
        app.private_changed(&login);
    }
    Ok(Json(json!({"id":id,"status":state})))
}

// The model wrote these fields. The recorded copy never carries a vault value.
fn redact(mut fields: Vec<Field>) -> Vec<Field> {
    use crate::vault::{
        detect::{At, Direction, seen},
        scrub::scrub_owned,
    };
    let clean = |text: String| {
        seen(At::new("question", Direction::Model), &text);
        scrub_owned(text)
    };
    for f in &mut fields {
        f.header = clean(std::mem::take(&mut f.header));
        f.question = clean(std::mem::take(&mut f.question));
        for o in &mut f.options {
            o.label = clean(std::mem::take(&mut o.label));
            o.description = clean(std::mem::take(&mut o.description));
        }
    }
    fields
}

/// Gives a waiting question's time back to the turn: all of it at once, so
/// the limit cannot pass while the person is asked, less what was not used.
struct Waited {
    total: Arc<AtomicU64>,
    until: Instant,
}

impl Waited {
    fn start(total: &Arc<AtomicU64>, wait: Duration) -> Self {
        total.fetch_add(wait.as_millis() as u64, Ordering::Relaxed);
        Self {
            total: total.clone(),
            until: Instant::now() + wait,
        }
    }
}

impl Drop for Waited {
    fn drop(&mut self) {
        let unused = self.until.saturating_duration_since(Instant::now());
        self.total
            .fetch_sub(unused.as_millis() as u64, Ordering::Relaxed);
    }
}

pub type Pending<'a> = Pin<Box<dyn Future<Output = Result<Reply>> + Send + 'a>>;

pub async fn open<'a>(
    job: &'a Job,
    session: &str,
    request: &str,
    fields: Vec<Field>,
    ttl: Option<Duration>,
) -> Result<Option<Pending<'a>>> {
    if !enabled(job)
        || !valid(&fields)
        || !plain(session, 256)
        || session.trim().is_empty()
        || !plain(request, 256)
        || request.trim().is_empty()
    {
        return Ok(None);
    }
    let inbox = job.inbox.as_ref().unwrap();
    let grant = inbox.questions.as_ref().unwrap();
    let fields = redact(fields);
    let now = Instant::now();
    let mut tx = inbox.app.db.begin().await?;
    // Serialize opening with a simultaneous steer, cancellation or grant change.
    let invocation = sqlx::query_scalar::<_, Uuid>(
        "SELECT invocation FROM question_turns WHERE run_id=$1 AND conversation_id=$2
           AND owner_login=$3 AND grant_id=$4 AND role=$5 AND provider=$6 FOR UPDATE",
    )
    .bind(inbox.run)
    .bind(grant.conversation)
    .bind(&inbox.login)
    .bind(grant.id)
    .bind(&grant.role)
    .bind(&job.provider)
    .fetch_one(&mut *tx)
    .await?;
    let ttl = ttl
        .map_or(WAIT, |d| d.saturating_sub(Duration::from_millis(150)))
        .min(patience())
        .saturating_sub(now.elapsed());
    // Each question waits its own ten minutes, however many came before. The
    // wait does not count toward a turn's own clock (`Grant::waited`).
    let opened = sqlx::query_as::<_, (Uuid, i64, bool)>(
        "WITH slot AS (
            SELECT t.*,$4*interval '1 millisecond' AS allowance
            FROM question_turns t WHERE run_id=$1 AND invocation=$2
              AND NOT EXISTS(SELECT FROM run_questions WHERE run_id=$1
                  AND (closed_at IS NULL OR (invocation=$2 AND session_key<>$3)))
              AND NOT EXISTS(SELECT FROM run_inputs WHERE run_id=$1 AND status IN ('pending','sending'))
        )
        INSERT INTO run_questions(run_id,invocation,session_key,request_key,conversation_id,
            grant_id,role,provider,stage,round,unit,fields,expires_at)
        SELECT run_id,invocation,$3,$5,conversation_id,grant_id,role,provider,stage,round,unit,$6,
            statement_timestamp()+allowance FROM slot WHERE allowance>=interval '250 milliseconds'
        ON CONFLICT DO NOTHING RETURNING id,run_ms(expires_at)-run_ms(clock_timestamp()),stage IS NOT NULL")
        .bind(inbox.run).bind(invocation).bind(Sha256::digest(session).to_vec())
        .bind(ttl.as_millis() as f64)
        .bind(Sha256::digest(request).to_vec()).bind(sqlx::types::Json(fields))
        .fetch_optional(&mut *tx).await?;
    let Some((id, ms, reviewed)) = opened else {
        return Ok(None);
    };
    let wait_for = Duration::from_millis(ms.max(0) as u64);
    let deadline = Instant::now() + wait_for;
    let waited = Waited::start(&grant.waited, wait_for);
    let events = inbox.app.events.subscribe();
    tx.commit().await?;
    *grant.invocation.lock().unwrap() = Some(invocation);
    inbox.app.private_changed(&inbox.login);
    Ok(Some(Box::pin(async move {
        let _waited = waited;
        wait(inbox, id, reviewed, deadline, events).await
    })))
}

pub struct Reply {
    id: Uuid,
    pub answers: Option<Vec<Answer>>,
    expired: bool,
    reviewed: bool,
}

impl Reply {
    /// The answer the person gave for good in an earlier turn.
    pub(crate) fn standing(answers: Vec<Answer>) -> Self {
        Reply {
            id: Uuid::nil(),
            answers: Some(answers),
            expired: false,
            reviewed: false,
        }
    }
}

/// What a missed question tells the agent.
fn receipt(reviewed: bool) -> String {
    let report = if reviewed {
        "End your final reply with a fenced block tagged liberties holding a JSON array of these choices, for example [{\"what\":\"Rounded totals to cents\",\"why\":\"No answer came\",\"decision\":\"Decision #4\",\"variance\":\"small: the spec leaves rounding open\"}]. variance says how far it moves from the spec: none, small or large, and how."
    } else {
        "In your final answer, say what you chose, why, which decision you leaned on and how far it varies from the spec."
    };
    format!(
        "Host receipt, not the person's words: no answer came in time. Decide this yourself the way the person usually decides: read their active decisions with project_records first, then the superseded and obsolete ones. {report} You can still ask other questions."
    )
}

async fn wait(
    inbox: &Inbox,
    id: Uuid,
    reviewed: bool,
    deadline: Instant,
    mut events: tokio::sync::broadcast::Receiver<Change>,
) -> Result<Reply> {
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {},
            event = events.recv() => match event {
                Ok(Change::Activity(_)) => continue,
                Ok(Change::Private(login)) if login.as_ref() != inbox.login => continue,
                _ => {}
            }
        }
        let mut tx = inbox.app.db.begin().await?;
        let (state, answers) = sqlx::query_as::<_, (String, Option<sqlx::types::Json<Vec<Answer>>>)>(
            "SELECT q.status,q.answers FROM active_questions a JOIN run_questions q ON q.id=a.id
             WHERE a.id=$1 AND a.run_id=$2 AND a.owner_login=$3 AND q.closed_at IS NULL FOR UPDATE OF q")
            .bind(id).bind(inbox.run).bind(&inbox.login)
            .fetch_optional(&mut *tx).await?.context("This question is no longer active.")?;
        if state == "submitted" {
            return Ok(Reply {
                id,
                answers: answers.map(|a| a.0),
                expired: false,
                reviewed,
            });
        }
        if Instant::now() >= deadline {
            sqlx::query(
                "UPDATE run_questions SET status='expired',closed_at=clock_timestamp() WHERE id=$1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            inbox.app.private_changed(&inbox.login);
            return Ok(Reply {
                id,
                answers: None,
                expired: true,
                reviewed,
            });
        }
    }
}

impl Reply {
    /// The receipt for a question the person did not get to. None when they
    /// answered or skipped it.
    pub fn missed(&self) -> Option<String> {
        self.expired.then(|| receipt(self.reviewed))
    }

    // Successful pipe writes are visible as sent, never as provider approval.
    pub async fn sent(self, job: &Job) -> Result<()> {
        // Nobody was asked: the command was allowed for good before.
        if self.id.is_nil() {
            return Ok(());
        }
        let inbox = job.inbox.as_ref().context("Question input closed.")?;
        sqlx::query("UPDATE run_questions SET sent_at=clock_timestamp(),
            closed_at=coalesce(closed_at,clock_timestamp()),status=CASE WHEN status='expired' THEN status
                WHEN answers IS NULL THEN 'skipped' ELSE 'sent' END
            WHERE id=$1 AND run_id=$2 AND status IN ('submitted','expired') AND sent_at IS NULL RETURNING id")
            .bind(self.id).bind(inbox.run).fetch_one(&inbox.app.db).await?;
        inbox.app.private_changed(&inbox.login);
        Ok(())
    }
}

pub async fn withdraw(job: &Job) -> Result<()> {
    let inbox = job.inbox.as_ref().context("Question input closed.")?;
    sqlx::query("UPDATE run_questions SET status='interrupted',closed_at=clock_timestamp()
         WHERE run_id=$1 AND closed_at IS NULL AND invocation=(SELECT input_invocation FROM runs WHERE id=$1)")
        .bind(inbox.run).execute(&inbox.app.db).await?;
    inbox.app.private_changed(&inbox.login);
    Ok(())
}

// Keep the provider's final text intact. A missed question was the agent's to
// decide. A command nobody allowed stays a host checkpoint in Check in, even
// if the final answer ends inside a Markdown fence.
pub async fn finish(job: &Job) -> Result<Option<String>> {
    let Some(grant) = job.inbox.as_ref().and_then(|i| i.questions.as_ref()) else {
        return Ok(None);
    };
    let Some(invocation) = grant.invocation.lock().unwrap().take() else {
        return Ok(None);
    };
    let inbox = job.inbox.as_ref().unwrap();
    let records = sqlx::query_as::<_, (String, String, Option<String>)>(
        "UPDATE run_questions q SET completed=true FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND c.owner_login=m.login
         WHERE q.run_id=$1 AND r.id=$1 AND q.invocation=$2 AND r.input_invocation=$2
           AND r.status='running' AND NOT r.cancel_requested AND c.role=q.role AND m.grant_id=q.grant_id
         RETURNING q.status,q.fields#>>'{0,question}',q.fields#>>'{0,header}'")
        .bind(inbox.run).bind(invocation).fetch_all(&inbox.app.db).await?;
    ensure!(
        !records.is_empty(),
        "Access or provider invocation changed during the question."
    );
    Ok(records
        .into_iter()
        .find(|(state, _, header)| state == "expired" && header.as_deref() == Some(COMMAND))
        .and_then(|(_, prompt, _)| {
            crate::checkin::question(&format!("Question for you: {prompt}"))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> Field {
        Field {
            header: "Filters".into(),
            question: "Which filters should persist?".into(),
            options: ["Dates", "Region", "Payment"]
                .map(|s| Choice {
                    label: s.into(),
                    description: String::new(),
                })
                .to_vec(),
            multiple: true,
            min: 2,
            max: 3,
            command: None,
            custom: true,
        }
    }

    #[test]
    fn rejects_protected_prompts_and_ambiguous_mappings() {
        let f = field();
        assert!(valid(std::slice::from_ref(&f)));
        assert!(!valid(&[]));
        assert!(!valid(&[f.clone(), f.clone()]));
        for phrase in [
            "",
            "Which password?",
            "Enter an API_KEY",
            "Allow once",
            "Open\nSettings",
            "Approve?",
            "Sign in",
        ] {
            let mut item = field();
            item.question = phrase.to_string();
            assert!(!valid(&[item]), "{phrase:?}");
        }
        let mut item = field();
        item.options[1].label = " DATES ".into();
        assert!(!valid(&[item]));
        assert!(!valid(&[Field { max: 5, ..field() }]));
        assert!(!valid(&[Field {
            multiple: false,
            ..field()
        }]));
        assert!(!valid(&[Field { min: 0, ..field() }]));
        assert!(!valid(&[Field {
            question: "水".repeat(342),
            ..field()
        }]));
    }

    #[test]
    fn counts_custom_choices_once_and_keeps_only_the_selected_text() {
        let f = field();
        let reply = |choices: Vec<usize>, text: &str| Answer {
            choices,
            text: text.into(),
        };
        let exchange_for = |a| exchange(std::slice::from_ref(&f), &[a]);
        let text = exchange_for(reply(vec![2, 0], "Invoices")).unwrap();
        assert!(text.contains("Payment") && text.contains("Dates") && text.contains("Invoices"));
        assert!(!text.contains("Region"));
        for a in [
            reply(vec![2], ""),
            reply(vec![1, 1], ""),
            reply(vec![0, 3], ""),
            reply(vec![0, 1, 2], "Extra"),
            reply(vec![1], "\0"),
            reply(vec![1], " "),
        ] {
            assert!(exchange_for(a).is_none());
        }
        let no_custom = Field {
            custom: false,
            ..field()
        };
        assert!(exchange(&[no_custom], &[reply(vec![0], "Extra")]).is_none());
    }
}
