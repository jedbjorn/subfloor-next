//! The background pass on entries. An entry is in force when it is filed;
//! this works on it afterwards. It waits until the chat has gone on, asks
//! Jev what the person meant, compares the answers with the fixed lines
//! (`lines`), and carries out what they say through the store's actions and
//! in no other way. A long record is distilled into lines (`record`).
//!
//! Every wait is worked out from stored times and turn records, so a restart
//! loses nothing and a job that was interrupted is found. Nothing here reads
//! a text to decide: code waits, counts turns, compares scores and revisions,
//! and makes room by score. The worker is no run: it takes no machine, no
//! place in a queue of work and no session, and stops nothing that runs.
use super::{
    jev,
    lines::{self, Pair, Scores},
    packets::{self, Around, Ask, Older, Streams, Subject, Turn},
    store::{self, Entry, Judged, Pass, Seen, Source},
};
use crate::{
    App,
    changes::{About, What},
    loops::{On, REST, SOON, run_loop},
};
use futures_util::{StreamExt, stream};
use serde_json::Value;
use sqlx::PgPool;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;
use uuid::Uuid;

/// Five minutes after the last turn of a chat with none following.
const QUIET_SECONDS: f64 = 300.0;
/// The writer model's patience, as for any short text.
const WRITER_WAIT: Duration = Duration::from_secs(60);
/// One pass. Past it the pass ends with "timeout" and nothing is asked again.
const PASS_LIMIT: Duration = Duration::from_secs(900);
/// A job that started this long ago and never ended was interrupted.
const LOST_SECONDS: f64 = 1800.0;
/// After Jev or the writer could not be reached for a long record, no other
/// record of that queue is started for this long, so that an outage does not
/// leave a whole backlog to be tried again by hand.
const RECORD_PAUSE_SECONDS: f64 = 600.0;
const WHOLE: &str = "the whole project";

/// Why a pass ended before its end. What it had done by then stays.
#[derive(Debug)]
pub(super) struct Stop(pub &'static str);

impl From<sqlx::Error> for Stop {
    fn from(e: sqlx::Error) -> Self {
        eprintln!("The pass on an entry could not read or save: {e}");
        Stop("unavailable")
    }
}

impl From<crate::ApiError> for Stop {
    fn from(e: crate::ApiError) -> Self {
        eprintln!("The pass on an entry was refused: {}", e.1);
        Stop("unavailable")
    }
}

impl From<jev::Unjudged> for Stop {
    fn from(e: jev::Unjudged) -> Self {
        Stop(e.code())
    }
}

const CHANGED: Stop = Stop("changed");

/// The open jobs of one person's decisions in one project are one queue,
/// those of one person's preferences another. One job at a time in each.
#[derive(Clone, PartialEq, Eq, Hash, sqlx::FromRow)]
struct Queue {
    owner: String,
    preference: bool,
    project: Option<Uuid>,
}

#[derive(Clone, sqlx::FromRow)]
pub(super) struct Job {
    pub id: Uuid,
    pub entry_id: Uuid,
    /// filed, edited, upgrade, distilled (a line of a long record) or record.
    pub why: String,
    pub text_changed: bool,
    pub unplaced: bool,
    pub run_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub held: bool,
}

impl Job {
    pub(super) fn pass(&self) -> Pass {
        Pass {
            job: Some(self.id),
            conversation: self.conversation_id,
            held: self.held,
            clean_up: None,
            backlog: matches!(self.why.as_str(), "distilled" | "record"),
        }
    }
}

type Busy = Arc<Mutex<HashSet<Queue>>>;

/// Frees a queue when its task ends, however it ends.
struct Free(Busy, Queue);

impl Drop for Free {
    fn drop(&mut self) {
        self.0.lock().expect("queues").remove(&self.1);
    }
}

pub(crate) async fn worker(app: App, stop: watch::Receiver<bool>) {
    use About::*;
    let hears = [Decisions, Work, Queue, Settings];
    run_loop(
        &app,
        stop,
        On {
            name: "The pass on decisions and preferences",
            hears: &hears,
            wake: None,
        },
        (false, Busy::default()),
        |app, _, (started, busy)| {
            Box::pin(async move {
                tick(app, busy, !*started).await?;
                *started = true;
                // A wait for a quiet chat ends by the clock.
                let open: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM entry_jobs WHERE finished_at IS NULL)
                         OR EXISTS(SELECT FROM entry_receipts WHERE shown_at='infinity')",
                )
                .fetch_one(&app.db)
                .await?;
                Ok(if open { SOON } else { REST })
            })
        },
    )
    .await;
}

async fn tick(app: &App, busy: &Busy, starting: bool) -> sqlx::Result<()> {
    interrupted(app, starting).await?;
    release(&app.db).await?;
    let off = jev_off(&app.db).await?;
    show_backlog(app, off.is_some()).await?;
    // What goes out is checked for the vault's values first.
    if crate::vault::closed().await {
        return Ok(());
    }
    for queue in queues(&app.db, off.is_none()).await? {
        if !busy.lock().expect("queues").insert(queue.clone()) {
            continue;
        }
        let (app, free) = (app.clone(), Free(busy.clone(), queue));
        tokio::spawn(async move {
            if let Err(e) = work(&app, &free.1).await {
                eprintln!("The pass on decisions and preferences waits for the next try: {e}");
            }
        });
    }
    Ok(())
}

/// One round of the worker in line, for the tests: what a tick does, with
/// each queue worked through before it returns.
#[cfg(test)]
pub(super) async fn round(app: &App) -> sqlx::Result<()> {
    interrupted(app, false).await?;
    release(&app.db).await?;
    let off = jev_off(&app.db).await?;
    show_backlog(app, off.is_some()).await?;
    for queue in queues(&app.db, off.is_none()).await? {
        work(app, &queue).await?;
    }
    Ok(())
}

/// Why Jev is not asked: the switch is off, the server has no key, or the
/// key was refused. None: it is asked.
pub(super) async fn jev_off(db: &PgPool) -> sqlx::Result<Option<&'static str>> {
    let state: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN NOT s.jev THEN 'off' WHEN k.status IS NULL THEN 'no_key'
            WHEN k.status='rejected' THEN 'rejected' END
         FROM decision_settings s LEFT JOIN LATERAL (
            SELECT coalesce(check_status,'') AS status FROM vault_entries
            WHERE kind=$1 AND project_id IS NULL AND sealed IS NOT NULL LIMIT 1) k ON true",
    )
    .bind(jev::KIND)
    .fetch_one(db)
    .await?;
    Ok(match state.as_deref() {
        Some("off") => Some("off"),
        Some("no_key") => Some("no_key"),
        Some(_) => Some("rejected"),
        None => None,
    })
}

// The wait.

/// End the waits that are over, from stored times and turn records alone.
///
/// A filing waits until the third turn the person started after its turn has
/// finished in that chat, or until no turn of the chat is running and five
/// minutes have passed since its last one finished. In reviewed work the
/// person's live updates and answers are the turns. Every filing of that
/// person in that chat that waits by then goes with the first one, and is
/// held when the wait ended on the five minutes: they are released as one,
/// with one time, and run in the order they were filed. An edit waits five minutes
/// from its last change. A line of a long record does not wait.
pub(super) async fn release(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "WITH first AS (
            SELECT DISTINCT ON (j.owner,j.conversation_id) j.owner,j.conversation_id,j.queued_at,
                   r.id AS run,r.created_at,r.delivery IS NOT NULL OR r.sprint_run IS NOT NULL AS reviewed
            FROM entry_jobs j JOIN runs r ON r.id=j.run_id
            WHERE j.finished_at IS NULL AND j.ready_at IS NULL AND j.why IN ('filed','upgrade')
              AND j.conversation_id IS NOT NULL
            ORDER BY j.owner,j.conversation_id,j.queued_at,j.id
         ), waited AS (
            SELECT f.owner,f.conversation_id,w.turns,w.quiet FROM first f CROSS JOIN LATERAL (
                SELECT count(*) AS turns,
                       NOT EXISTS(SELECT FROM runs a WHERE a.conversation_id=f.conversation_id
                            AND a.status IN ('queued','running'))
                       AND (SELECT max(coalesce(a.finished_at,a.created_at)) FROM runs a
                            WHERE a.conversation_id=f.conversation_id)
                           <=clock_timestamp()-make_interval(secs=>$1) AS quiet
                FROM own_turns t WHERE t.conversation_id=f.conversation_id
                  AND (t.created_at,t.id)>(f.created_at,f.run) AND t.status NOT IN ('queued','running')
                HAVING NOT f.reviewed
                UNION ALL
                SELECT count(*),greatest(f.queued_at,max(s.at))<=clock_timestamp()-make_interval(secs=>$1)
                FROM (SELECT i.created_at AS at FROM run_inputs i
                      WHERE i.run_id=f.run AND NOT i.passed_on AND NOT i.unspoken AND i.created_at>f.queued_at
                      UNION ALL
                      SELECT q.submitted_at FROM run_questions q
                      WHERE q.run_id=f.run AND q.answers IS NOT NULL AND NOT q.passed_on
                        AND q.submitted_at>f.queued_at) s
                HAVING f.reviewed) w
         )
         UPDATE entry_jobs j SET ready_at=statement_timestamp(),held=w.turns<$2
         FROM waited w
         WHERE (w.turns>=$2 OR w.quiet) AND j.owner=w.owner AND j.conversation_id=w.conversation_id
           AND j.finished_at IS NULL AND j.ready_at IS NULL AND j.why IN ('filed','upgrade')",
    )
    .bind(QUIET_SECONDS)
    .bind(packets::TURNS as i64)
    .execute(db)
    .await?;
    sqlx::query(
        "UPDATE entry_jobs SET ready_at=clock_timestamp(),held=true
         WHERE finished_at IS NULL AND ready_at IS NULL AND (why='distilled'
            OR (why='edited' AND queued_at<=clock_timestamp()-make_interval(secs=>$1))
            OR (why IN ('filed','upgrade') AND (conversation_id IS NULL OR run_id IS NULL)
                AND queued_at<=clock_timestamp()-make_interval(secs=>$2)))",
    )
    .bind(store::EDIT_WAIT_SECONDS)
    .bind(QUIET_SECONDS)
    .execute(db)
    .await?;
    Ok(())
}

/// The queues with something to take: a job whose wait is over, or with Jev
/// on a long record that has not had its pass.
async fn queues(db: &PgPool, records: bool) -> sqlx::Result<Vec<Queue>> {
    sqlx::query_as(
        "SELECT DISTINCT owner,kind='preference' AS preference,CASE WHEN kind='decision' THEN project_id END AS project
         FROM entry_jobs WHERE finished_at IS NULL AND started_at IS NULL AND ready_at IS NOT NULL
         UNION
         SELECT DISTINCT coalesce(accepted_by,author),false,project_id FROM decisions
         WHERE $1 AND status='active' AND distil='waits' AND distil_from<=clock_timestamp()",
    )
    .bind(records)
    .fetch_all(db)
    .await
}

/// The next job of a queue whose wait is over, taken. What the person just
/// said or edited goes before a line of a long record. A person who has no
/// access to the project is given nothing, and nothing of theirs is worked on.
async fn take(db: &PgPool, queue: &Queue) -> sqlx::Result<Option<Job>> {
    sqlx::query_as(
        "UPDATE entry_jobs SET started_at=clock_timestamp() WHERE id=(
            SELECT j.id FROM entry_jobs j
            WHERE j.finished_at IS NULL AND j.started_at IS NULL AND j.ready_at IS NOT NULL
              AND j.owner=$1 AND (j.kind='preference')=$2 AND ($2 OR j.project_id=$3)
              AND (j.project_id IS NULL OR EXISTS(SELECT FROM members m
                    WHERE m.project_id=j.project_id AND m.login=j.owner))
            ORDER BY j.why='distilled',j.queued_at,j.id LIMIT 1 FOR UPDATE SKIP LOCKED)
         AND finished_at IS NULL RETURNING *",
    )
    .bind(&queue.owner)
    .bind(queue.preference)
    .bind(queue.project)
    .fetch_optional(db)
    .await
}

/// The oldest long record of a queue that has not had its pass, taken. The
/// pass is a job while it runs, so one that is interrupted is found.
async fn take_record(db: &PgPool, queue: &Queue) -> sqlx::Result<Option<Job>> {
    sqlx::query_as(
        "INSERT INTO entry_jobs(owner,kind,entry_id,project_id,why,ready_at,started_at,held)
         SELECT $1,'decision',d.id,d.project_id,'record',clock_timestamp(),clock_timestamp(),true
         FROM decisions d JOIN members m ON m.project_id=d.project_id AND m.login=$1
         WHERE coalesce(d.accepted_by,d.author)=$1 AND d.project_id=$2 AND d.status='active'
           AND d.distil='waits' AND d.distil_from<=clock_timestamp()
           AND NOT EXISTS(SELECT FROM entry_jobs p WHERE p.owner=$1 AND p.project_id=$2 AND p.why='record'
                AND p.ended IN ('limited','timeout','unavailable','writer_unavailable','rejected','no_key')
                AND p.finished_at>clock_timestamp()-make_interval(secs=>$3))
         ORDER BY d.created_at,d.id LIMIT 1
         ON CONFLICT DO NOTHING RETURNING *",
    )
    .bind(&queue.owner)
    .bind(queue.project)
    .bind(RECORD_PAUSE_SECONDS)
    .fetch_optional(db)
    .await
}

async fn finish(db: &PgPool, job: Uuid, ended: &str) {
    let done = sqlx::query(
        "UPDATE entry_jobs SET finished_at=clock_timestamp(),ended=$2 WHERE id=$1 AND finished_at IS NULL",
    )
    .bind(job)
    .bind(ended)
    .execute(db)
    .await;
    if let Err(e) = done {
        eprintln!("A pass on an entry could not be closed: {e}");
    }
}

/// A job that started and never ended was interrupted: it ends here, with
/// that reason in the log, and asks no model again. A long record it was
/// distilling is left as it is and rests.
pub(super) async fn interrupted(app: &App, all: bool) -> sqlx::Result<()> {
    let lost: Vec<Job> = sqlx::query_as(
        "UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='interrupted'
         WHERE finished_at IS NULL AND started_at IS NOT NULL
           AND ($1 OR started_at<clock_timestamp()-make_interval(secs=>$2)) RETURNING *",
    )
    .bind(all)
    .bind(LOST_SECONDS)
    .fetch_all(&app.db)
    .await?;
    for job in lost {
        let Some(e) = store::entry(&app.db, job.entry_id).await? else {
            continue;
        };
        if job.why == "record"
            && e.current
            && e.distil.as_deref() == Some("waits")
            && let Err(e) = store::left_as_is(app, &job.pass(), e.seen(), "interrupted").await
        {
            eprintln!("An interrupted record could not be put to rest: {}", e.1);
        }
        let row = Judged {
            job: Some(job.id),
            reason: Some("interrupted"),
            ..Default::default()
        };
        store::judged(&app.db, &e, &row).await?;
    }
    Ok(())
}

/// The receipts of a backlog of long records show together, once no record
/// of that person waits in the project and none of their lines is still in
/// its pass. With Jev not asked nothing moves on, so nothing is held back.
async fn show_backlog(app: &App, idle: bool) -> sqlx::Result<()> {
    let owners: Vec<String> = sqlx::query_scalar(
        "UPDATE entry_receipts r SET shown_at=clock_timestamp() WHERE r.shown_at='infinity'
           AND NOT EXISTS(SELECT FROM entry_jobs j WHERE j.owner=r.owner AND j.project_id=r.project_id
                AND j.why IN ('distilled','record') AND j.finished_at IS NULL)
           AND ($1 OR NOT EXISTS(SELECT FROM decisions d WHERE coalesce(d.accepted_by,d.author)=r.owner
                AND d.project_id=r.project_id AND d.status='active' AND d.distil='waits'))
         RETURNING r.owner",
    )
    .bind(idle)
    .fetch_all(&app.db)
    .await?;
    for owner in owners.iter().collect::<HashSet<_>>() {
        app.private_changed_in(owner, What::about(About::Decisions));
    }
    Ok(())
}

/// Work through a queue: its jobs in order, then with Jev on its long
/// records, the oldest first.
async fn work(app: &App, queue: &Queue) -> sqlx::Result<()> {
    let db = &app.db;
    loop {
        let job = match take(db, queue).await? {
            Some(job) => job,
            None if !queue.preference && jev_off(db).await?.is_none() => {
                let Some(job) = take_record(db, queue).await? else {
                    break;
                };
                job
            }
            None => break,
        };
        run(app, &job).await;
    }
    show_backlog(app, jev_off(db).await?.is_some()).await
}

/// One job: the pass, its row in the log, and its end.
async fn run(app: &App, job: &Job) {
    let db = &app.db;
    let found = store::entry(db, job.entry_id).await.ok().flatten();
    let Some(e) = found.filter(|e| e.current) else {
        return finish(db, job.id, "gone").await;
    };
    let mut told = Judged {
        job: Some(job.id),
        ..Default::default()
    };
    let pass = async {
        if job.why == "record" {
            super::record::pass(app, job, &e, &mut told).await
        } else {
            entry_pass(app, job, &e, &mut told).await
        }
    };
    let outcome = tokio::time::timeout(PASS_LIMIT, pass)
        .await
        .unwrap_or(Err(Stop("timeout")));
    if let Err(Stop(reason)) = outcome {
        told.reason = Some(reason);
    }
    if job.why == "record"
        && let Some(reason) = told.reason.filter(|reason| *reason != "changed")
    {
        super::record::rest(app, job, &e, reason, &mut told).await;
    }
    if let Err(e) = store::judged(db, &e, &told).await {
        eprintln!("A pass on an entry could not be logged: {e}");
    }
    finish(db, job.id, told.reason.unwrap_or("done")).await;
}

// Asking.

/// Record the scores of one request for the log: the question without its
/// number, and the entry or stream it was asked about.
pub(super) fn note(
    told: &mut Judged,
    request: i16,
    attempt: i16,
    scores: &Scores,
    subject: impl Fn(&str) -> Option<Uuid>,
) {
    for (question, score) in scores {
        told.scores.push(store::Score {
            request,
            attempt,
            question: question.split('_').next().unwrap_or(question).to_owned(),
            subject: subject(question),
            score: *score,
        });
    }
}

/// One request to Jev.
pub(super) async fn ask(
    told: &mut Judged,
    request: i16,
    attempt: i16,
    packet: &Value,
) -> Result<Scores, Stop> {
    told.requests += 1;
    let scores = jev::yes_or_no(packet).await?;
    note(told, request, attempt, &scores, |_| None);
    Ok(scores)
}

/// Several requests, four at a time, their answers in the order asked. One
/// that fails fails them all: nothing is carried out on a part of the answers.
pub(super) async fn ask_all(told: &mut Judged, packets: &[Value]) -> Result<Vec<Scores>, Stop> {
    told.requests += packets.len() as i16;
    let answers: Vec<_> = stream::iter(packets)
        .map(jev::yes_or_no)
        .buffered(4)
        .collect()
        .await;
    answers.into_iter().map(|a| a.map_err(Stop::from)).collect()
}

/// One text by the owner's research model, without tools. A secret in what
/// it is sent or in what it answers ends the writing, also one the runner
/// has already redacted.
pub(super) async fn write(
    app: &App,
    told: &mut Judged,
    login: &str,
    prompt: String,
) -> Result<String, Stop> {
    told.writer_calls += 1;
    let secret = |text: &str, needles: &crate::vault::scrub::Needles| {
        jev::holds_secret(needles, &Value::Null, text)
    };
    let needles = crate::vault::scrub::complete()
        .await
        .map_err(|_| Stop("unavailable"))?;
    if secret(&prompt, &needles) {
        return Err(Stop("secret"));
    }
    let begun = Instant::now();
    let Some((_, answer)) = crate::research::note(
        app,
        login,
        prompt,
        Some(super::packets::writer_schema()),
        WRITER_WAIT,
    )
    .await
    else {
        let late = begun.elapsed() >= WRITER_WAIT;
        let why = if late {
            "timeout"
        } else {
            "writer_unavailable"
        };
        return Err(Stop(why));
    };
    // The runner redacts a secret in what a model wrote before it gets here.
    // A line with a redaction in it is no line of the person's: it ends the
    // writing like the secret it stood for.
    let needles = crate::vault::scrub::complete()
        .await
        .map_err(|_| Stop("unavailable"))?;
    if answer.contains(crate::vault::scrub::REDACTED) || secret(&answer, &needles) {
        return Err(Stop("secret"));
    }
    Ok(answer)
}

// Reading what a request is built from.

pub(super) async fn fresh(db: &PgPool, id: Uuid) -> Result<Entry, Stop> {
    store::entry(db, id)
        .await?
        .filter(|e| e.current)
        .ok_or(CHANGED)
}

/// Where an entry holds and the feature it was made on, in words.
pub(super) async fn place_of(
    db: &PgPool,
    e: &Entry,
    unplaced: bool,
) -> sqlx::Result<(String, String)> {
    let (stream, made_on): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT (SELECT 'Stream #'||n.number||' · '||s.name FROM streams s
                 JOIN stream_numbers n ON n.stream_id=s.id WHERE s.id=$1),
                (SELECT 'Feature #'||n.number||' · '||f.title FROM features f
                 JOIN feature_numbers n ON n.feature_id=f.id WHERE f.id=$2)",
    )
    .bind(e.stream_id)
    .bind(e.made_on)
    .fetch_one(db)
    .await?;
    let place = match (e.preference(), e.project_id, stream) {
        (true, Some(_), _) => "this project".to_owned(),
        (true, None, _) => "all of the person's projects".to_owned(),
        (false, _, Some(stream)) => stream,
        (false, _, None) if unplaced => "no stream yet".to_owned(),
        (false, _, None) => WHOLE.to_owned(),
    };
    Ok((place, made_on.unwrap_or_default()))
}

/// The long record a line was distilled from.
async fn record_of(db: &PgPool, e: &Entry) -> sqlx::Result<Option<String>> {
    match e.distilled_from {
        Some(record) => {
            sqlx::query_scalar("SELECT body FROM decisions WHERE id=$1")
                .bind(record)
                .fetch_optional(db)
                .await
        }
        None => Ok(None),
    }
}

/// The person's own messages an entry's references point to, the oldest first.
async fn said(db: &PgPool, e: &Entry) -> sqlx::Result<Vec<String>> {
    let found = super::evidence(db, &e.owner, &e.sources).await?;
    Ok(found.into_iter().map(|(_, text)| text).collect())
}

/// An entry beside a newer one: its line and what its references point to.
async fn older(db: &PgPool, e: &Entry) -> sqlx::Result<Older> {
    let record = match e.long() {
        true => Some(e.body.clone()),
        false => record_of(db, e).await?,
    };
    let said = said(db, e).await?;
    let state = match (&record, e.sources.is_empty(), said.is_empty()) {
        (Some(_), _, _) => "record",
        (None, true, _) => "none",
        (None, false, true) => "gone",
        (None, false, false) => "kept",
    };
    Ok(Older {
        line: e.body.clone(),
        long: e.long(),
        evidence: record.into_iter().chain(said).collect(),
        evidence_state: state.to_owned(),
        mark: e.mark.as_deref().map(|mark| mark.replace('_', " ")),
    })
}

/// What was said around an entry, read again from the owner's own chat, and
/// the references to what the person said in the turns that followed. For a
/// line of a long record the record is what was said. `filing`: the turn it
/// was filed in, for an entry that has just waited.
pub(super) async fn around(
    db: &PgPool,
    e: &Entry,
    filing: Option<Uuid>,
) -> sqlx::Result<(Around, Vec<Source>)> {
    if let Some(record) = record_of(db, e).await? {
        let around = Around {
            said: vec![record],
            ..Default::default()
        };
        return Ok((around, Vec::new()));
    }
    let mut around = Around {
        said: said(db, e).await?,
        ..Default::default()
    };
    let turn: Option<(String, bool)> = match filing {
        Some(run) => {
            sqlx::query_as(
                "SELECT r.answer,r.delivery IS NOT NULL OR r.sprint_run IS NOT NULL FROM runs r
                 JOIN conversations c ON c.id=r.conversation_id
                 JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
                 WHERE r.id=$1 AND c.owner_login=$2",
            )
            .bind(run)
            .bind(&e.owner)
            .fetch_optional(db)
            .await?
        }
        None => None,
    };
    let (Some(run), Some((reply, reviewed))) = (filing, turn) else {
        return Ok((around, Vec::new()));
    };
    let source = |m: &super::Message| Source {
        run: m.run,
        message: m.source.clone(),
    };
    if reviewed {
        // In reviewed work the person's live updates and answers are the
        // turns: those of this work that the entry does not hold yet.
        let mut own = super::read_messages(db, &[run], true).await?;
        own.reverse();
        let later: Vec<_> = own
            .iter()
            .filter(|m| !m.text.trim().is_empty() && !m.source.starts_with("prompt:"))
            .filter(|m| !e.sources.contains(&source(m)))
            .take(packets::TURNS)
            .collect();
        around.after = later
            .iter()
            .map(|m| Turn {
                person: m.text.clone(),
                assistant: String::new(),
            })
            .collect();
        return Ok((around, later.into_iter().map(source).collect()));
    }
    around.reply = reply;
    // Up to three turns the person started before the filing turn, and up to
    // three that have finished after it.
    let turns: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT t.id,t.answer,t.later FROM runs f CROSS JOIN LATERAL (
            (SELECT b.id,b.answer,b.created_at,false AS later FROM own_turns b
             WHERE b.conversation_id=f.conversation_id AND (b.created_at,b.id)<(f.created_at,f.id)
             ORDER BY b.created_at DESC,b.id DESC LIMIT $2)
            UNION ALL
            (SELECT a.id,a.answer,a.created_at,true FROM own_turns a
             WHERE a.conversation_id=f.conversation_id AND (a.created_at,a.id)>(f.created_at,f.id)
               AND a.status NOT IN ('queued','running')
             ORDER BY a.created_at,a.id LIMIT $2)) t
         WHERE f.id=$1 ORDER BY t.created_at,t.id",
    )
    .bind(run)
    .bind(packets::TURNS as i64)
    .fetch_all(db)
    .await?;
    let ids: Vec<Uuid> = turns.iter().map(|(id, ..)| *id).collect();
    let mut own = super::read_messages(db, &ids, true).await?;
    own.reverse();
    let mut later = Vec::new();
    for (id, answer, after) in turns {
        let mine: Vec<_> = own
            .iter()
            .filter(|m| m.run == id && !m.text.trim().is_empty())
            .collect();
        let turn = Turn {
            person: mine
                .iter()
                .map(|m| m.text.trim())
                .collect::<Vec<_>>()
                .join("\n\n"),
            assistant: answer,
        };
        if after {
            later.extend(mine.into_iter().map(source));
            around.after.push(turn);
        } else {
            around.before.push(turn);
        }
    }
    Ok((around, later))
}

/// The streams of a project that hold cards, but `home`, by their number.
async fn streams(
    db: &PgPool,
    project: Option<Uuid>,
    home: Option<Uuid>,
) -> sqlx::Result<Vec<(Uuid, packets::Stream)>> {
    let rows: Vec<(Uuid, i32, String, String, Vec<String>)> = sqlx::query_as(
        "SELECT s.id,n.number,s.name,s.purpose,ARRAY(SELECT f.title FROM features f
                JOIN feature_numbers c ON c.feature_id=f.id WHERE f.stream_id=s.id ORDER BY c.number DESC LIMIT 20)
         FROM streams s JOIN stream_numbers n ON n.stream_id=s.id
         WHERE s.project_id=$1 AND s.id IS DISTINCT FROM $2
           AND EXISTS(SELECT FROM features f WHERE f.stream_id=s.id)
         ORDER BY n.number",
    )
    .bind(project)
    .bind(home)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, number, name, purpose, features)| {
            let stream = packets::Stream {
                number,
                name,
                purpose,
                features,
            };
            (id, stream)
        })
        .collect())
}

/// Request 4 for these streams: the score of each.
async fn ask_streams(
    told: &mut Judged,
    subject: &Subject,
    home: &str,
    streams: &[(Uuid, packets::Stream)],
    ask: Streams,
) -> Result<Vec<(Uuid, i32, f64)>, Stop> {
    let listed: Vec<_> = streams.iter().map(|(_, stream)| stream.clone()).collect();
    let answers = ask_all(told, &packets::request_4(subject, home, &listed, ask)).await?;
    let mut scores = Vec::new();
    for (id, stream) in streams {
        let question = format!("{}_{}", ask.question(), stream.number);
        // A stream that no page could hold was not asked about.
        let score = *answers
            .iter()
            .find_map(|a| a.get(&question))
            .ok_or(Stop("too_large"))?;
        told.scores.push(store::Score {
            request: 4,
            attempt: 1,
            question: ask.question().to_owned(),
            subject: Some(*id),
            score,
        });
        scores.push((*id, stream.number, score));
    }
    Ok(scores)
}

// The pass on one entry.

/// A current entry in the list of the one in its pass.
#[derive(sqlx::FromRow)]
pub(super) struct Neighbour {
    #[sqlx(flatten)]
    pub e: Entry,
    /// The person said it after the one in its pass: in this pair it is the
    /// new one.
    pub newer: bool,
    /// It is in the person's other preference list.
    pub across: bool,
}

/// The current entries an entry meets in round 1: the person's decisions of
/// its stream with those of a stream it was split from, or their whole-project
/// decisions; for a preference its list and the person's other one. Not one
/// that still has a pass of its own to come, where it meets this one, and
/// not the other lines of the same long record. The oldest said first.
pub(super) async fn neighbours(db: &PgPool, e: &Entry) -> sqlx::Result<Vec<Neighbour>> {
    sqlx::query_as(
        "SELECT n.*,entry_said(n.id)>entry_said($1) AS newer,n.project_id IS DISTINCT FROM $3 AS across
         FROM entries n
         WHERE n.owner=$2 AND n.kind=$4 AND n.current AND n.id<>$1
           AND NOT EXISTS(SELECT FROM entry_jobs j WHERE j.entry_id=n.id AND j.finished_at IS NULL)
           AND ($6::uuid IS NULL OR n.distilled_from IS DISTINCT FROM $6)
           AND CASE WHEN n.kind='decision' THEN n.project_id=$3 AND CASE WHEN $5::uuid IS NULL
                    THEN n.stream_id IS NULL ELSE n.stream_id IN (SELECT split_from($5)) END
                ELSE n.project_id IS NOT DISTINCT FROM $3 OR n.project_id IS NULL
                    OR ($3::uuid IS NULL AND EXISTS(SELECT FROM members m
                        WHERE m.project_id=n.project_id AND m.login=n.owner)) END
         ORDER BY entry_said(n.id),n.created_at,n.id",
    )
    .bind(e.id)
    .bind(&e.owner)
    .bind(e.project_id)
    .bind(&e.kind)
    .bind(e.stream_id)
    .bind(e.distilled_from)
    .fetch_all(db)
    .await
}

/// One pair of round 1 and what its answers amount to.
struct Read {
    other: Entry,
    /// The other one is the new one of the pair, the one in its pass the entry.
    swapped: bool,
    across: bool,
    pair: Pair,
    scores: Scores,
}

/// The pass on one entry that was filed or edited, or on one line of a long
/// record. With Jev not asked it still does what needs no model: it adds the
/// later evidence and makes room.
async fn entry_pass(app: &App, job: &Job, me: &Entry, told: &mut Judged) -> Result<(), Stop> {
    let db = &app.db;
    let pass = job.pass();
    let line_of_record = job.why == "distilled";
    let by_hand = job.why == "edited";
    let mut lists = vec![List::of(me)];
    // A line of a long record is not protected as just recorded.
    let mut keep: Vec<Uuid> = (!line_of_record).then_some(me.id).into_iter().collect();

    let (around, later) = around(db, me, job.run_id).await?;
    store::add_evidence(&mut *db.acquire().await?, me.id, &later).await?;
    let context = packets::context(&around);
    told.after_turns = job.run_id.map(|_| context.after_turns as i16);
    told.cut = context.cut;
    if let Some(off) = jev_off(db).await? {
        make_room(app, &pass, &lists, &keep).await?;
        return Err(Stop(off));
    }
    let (place, made_on) = place_of(db, me, job.unplaced).await?;
    let mut subject = Subject {
        kind: me.kind.clone(),
        place,
        made_on,
        line: me.body.clone(),
        context,
    };
    let mut e = me.clone();
    // It may meet the current entries, and its line is final: its related
    // streams may be asked for.
    let (mut meets, mut settled) = (e.mark.is_none(), e.mark.is_none());
    let mut unplaced = job.unplaced;
    if by_hand {
        // The person's own text is their intent. It is only ranked.
        let scores = ask(told, 1, 1, &packets::request_1(&subject, Ask::Impact)).await?;
        store::scored(db, e.id, scores["impact"]).await?;
        if rests(db, e.id).await? {
            (meets, settled) = (false, false);
        }
    } else if !line_of_record {
        let look = first_look(app, job, &pass, told, e, &mut subject).await?;
        (e, meets, settled) = (look.e, look.meets, look.settled);
        unplaced &= !look.whole;
    }
    if unplaced && settled {
        e = find_home(app, &pass, told, e, &mut subject).await?;
    }
    let before = lines_said_before(db, &e).await?;
    let mut text_changed = !by_hand || job.text_changed;
    if meets {
        match round_1(app, job, &pass, told, &e, &subject).await? {
            Met::Gone => settled = false,
            Met::Stands => {}
            Met::Combined(written) => {
                (e, subject) = *written;
                text_changed = true;
            }
        }
    }
    if settled && text_changed {
        e = relate(app, &pass, told, e, &subject).await?;
    }
    if meets {
        said_again(told, &subject, &before).await;
    }
    // Every list the pass touched comes back to the limit. The lists of a
    // long record's lines do when all of its lines are through.
    if line_of_record {
        let Some(record) = me.distilled_from else {
            return Ok(());
        };
        let Some(all) = lists_of_record(db, record, job.id).await? else {
            return Ok(());
        };
        lists = all;
    } else if let Some(now) = store::entry(db, e.id).await?.filter(|now| now.current) {
        keep.push(now.id);
        lists.push(List::of(&now));
        lists.extend(related_lists(db, &now).await?);
    }
    make_room(app, &pass, &lists, &keep).await
}

/// An edit of a line that the one pass of an earlier edit wrote: it is saved
/// as written and only ranked.
async fn rests(db: &PgPool, entry: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM entries old
            JOIN entry_receipts r ON r.entry_id=old.id AND r.action='combined'
            JOIN entry_jobs j ON j.id=r.job_id AND j.why='edited'
            WHERE old.replaced_by=$1 AND old.retired_why='edited')",
    )
    .bind(entry)
    .fetch_one(db)
    .await
}

struct Look {
    e: Entry,
    /// The person means it from now on and its line says so: it meets the
    /// current entries.
    meets: bool,
    /// It has no mark and its line is final.
    settled: bool,
    /// Without a stream, and read as for the whole project: it stays there.
    whole: bool,
}

/// Request 1 on a new entry, and what its answers say: a mark, one
/// rewording, and where a decision holds.
async fn first_look(
    app: &App,
    job: &Job,
    pass: &Pass,
    told: &mut Judged,
    mut e: Entry,
    subject: &mut Subject,
) -> Result<Look, Stop> {
    let db = &app.db;
    let project = !e.preference() && (e.stream_id.is_some() || job.unplaced);
    let scores = ask(
        told,
        1,
        1,
        &packets::request_1(subject, Ask::Entry { project }),
    )
    .await?;
    store::scored(db, e.id, scores["impact"]).await?;
    let mark = lines::mark(scores["withdrawn"], scores["later"], scores["standing"]);
    let apart = |e: Entry| Look {
        e,
        meets: false,
        settled: false,
        whole: false,
    };
    if let Some(mark) = mark {
        store::marked(app, pass, e.seen(), mark)
            .await?
            .ok_or(CHANGED)?;
        e = fresh(db, e.id).await?;
    }
    if mark == Some("taken_back") {
        return Ok(apart(e));
    }
    let failed = lines::failed(&scores);
    if !failed.is_empty() {
        // One rewording with the failed point named, and one more look. A
        // line that fails again leaves the entry as first recorded.
        match reword(app, pass, told, &e, subject, &failed).await? {
            Some(reworded) => {
                subject.line = reworded.body.clone();
                e = reworded;
            }
            None => return Ok(apart(e)),
        }
    }
    if mark.is_some() {
        return Ok(apart(e));
    }
    let mut whole = false;
    if let Some(project) = scores.get("project").copied() {
        if e.stream_id.is_some() && lines::widens(project) {
            store::widened(app, pass, e.seen()).await?.ok_or(CHANGED)?;
            e = fresh(db, e.id).await?;
            subject.place = WHOLE.to_owned();
        } else if e.stream_id.is_none() && lines::whole_project(project) {
            whole = true;
            subject.place = WHOLE.to_owned();
        }
    }
    Ok(Look {
        e,
        meets: lines::standing(scores["standing"]),
        settled: true,
        whole,
    })
}

/// One rewording of a single entry. None, with the reason for the log: the
/// writer's line did not fit, or it failed its check too.
async fn reword(
    app: &App,
    pass: &Pass,
    told: &mut Judged,
    e: &Entry,
    subject: &Subject,
    failed: &[String],
) -> Result<Option<Entry>, Stop> {
    let answer = write(
        app,
        told,
        &e.owner,
        packets::writer_reworded(subject, failed),
    )
    .await?;
    let line = match packets::written_line(&answer) {
        Ok(line) => line,
        Err(why) => {
            told.reason = Some(why);
            return Ok(None);
        }
    };
    let again = Subject {
        line: line.clone(),
        ..subject.clone()
    };
    let scores = ask(told, 1, 2, &packets::request_1(&again, Ask::Line)).await?;
    if !lines::failed(&scores).is_empty() {
        told.reason = Some("failed_twice");
        return Ok(None);
    }
    let acted = store::reworded(app, pass, e.seen(), &line)
        .await?
        .ok_or(CHANGED)?;
    Ok(Some(fresh(&app.db, acted.entry).await?))
}

/// Request 4 for a decision that has no stream yet: the stream Jev reads it
/// as about becomes its own. With none it stays for the whole project.
async fn find_home(
    app: &App,
    pass: &Pass,
    told: &mut Judged,
    e: Entry,
    subject: &mut Subject,
) -> Result<Entry, Stop> {
    let all = streams(&app.db, e.project_id, None).await?;
    let scores = match all.is_empty() {
        true => Vec::new(),
        false => ask_streams(told, subject, "none yet", &all, Streams::Home).await?,
    };
    let numbered: Vec<(i32, f64)> = scores
        .iter()
        .map(|(_, number, score)| (*number, *score))
        .collect();
    let home =
        lines::home(&numbered).and_then(|number| all.iter().find(|(_, s)| s.number == number));
    let Some((stream, named)) = home else {
        subject.place = WHOLE.to_owned();
        return Ok(e);
    };
    store::placed(app, pass, e.seen(), *stream)
        .await?
        .ok_or(CHANGED)?;
    subject.place = format!("Stream #{} · {}", named.number, named.name);
    fresh(&app.db, e.id).await
}

/// What round 1 came to for the entry in its pass.
enum Met {
    /// It is no longer in force: it was a repeat, or a newer entry replaced it.
    Gone,
    /// It stands as it is.
    Stands,
    /// It went into a combined line, which is in force in its place, with
    /// what that line was written from.
    Combined(Box<(Entry, Subject)>),
}

/// Round 1 and round 2: the entry against each current entry of its list,
/// what the four answers amount to, and the one combined line.
async fn round_1(
    app: &App,
    job: &Job,
    pass: &Pass,
    told: &mut Judged,
    me: &Entry,
    subject: &Subject,
) -> Result<Met, Stop> {
    let db = &app.db;
    let mine = older(db, me).await?;
    let (mut pairs, mut packets_2) = (Vec::new(), Vec::new());
    for n in neighbours(db, me).await? {
        // A newer entry is the new one of its pair. One that is marked
        // replaces nothing, a long record's lines meet this one in their
        // own pass, and nothing but a repeat crosses the preference lists.
        if n.newer && (n.e.mark.is_some() || n.e.long() || n.across) {
            continue;
        }
        packets_2.push(match n.newer {
            true => packets::request_2(&subject_of(db, &n.e, subject).await?, &mine),
            false => packets::request_2(subject, &older(db, &n.e).await?),
        });
        pairs.push(n);
    }
    let answers = ask_all(told, &packets_2).await?;
    let reads: Vec<Read> = pairs
        .into_iter()
        .zip(answers)
        .map(|(n, scores)| {
            note(told, 2, 1, &scores, |_| Some(n.e.id));
            Read {
                pair: lines::pair(
                    scores["same"],
                    scores["breaks"],
                    scores["left"],
                    scores["adds"],
                ),
                swapped: n.newer,
                across: n.across,
                other: n.e,
                scores,
            }
        })
        .collect();

    // A repeat: this entry is retired into the old one, which keeps its text
    // and its number. Never into a marked one, which is not applied.
    let repeat = reads
        .iter()
        .filter(|r| !r.swapped && r.pair == Pair::Repeat && r.other.mark.is_none())
        .filter(|r| !r.across || r.other.project_id.is_none())
        .max_by(|a, b| a.scores["same"].total_cmp(&b.scores["same"]));
    if let Some(old) = repeat {
        store::repeat(app, pass, me.seen(), old.other.seen())
            .await?
            .ok_or(CHANGED)?;
        return Ok(Met::Gone);
    }
    // A newer entry replaces this one whole.
    if let Some(new) = reads.iter().find(|r| r.swapped && r.pair == Pair::Replaced) {
        store::replaced(app, pass, me.seen(), new.other.seen())
            .await?
            .ok_or(CHANGED)?;
        return Ok(Met::Gone);
    }
    for r in &reads {
        let whole = match (r.swapped, r.across) {
            // A newer entry that adds nothing to this one is retired into it.
            (true, _) => {
                if r.pair == Pair::Repeat {
                    store::repeat(app, pass, r.other.seen(), me.seen())
                        .await?
                        .ok_or(CHANGED)?;
                }
                false
            }
            // A global preference retires the project one it says again or
            // covers whole. Nothing else crosses the two lists.
            (false, true) => {
                me.project_id.is_none()
                    && r.other.mark.is_none()
                    && lines::now_global(r.scores["same"], r.scores["breaks"], r.scores["left"])
            }
            // Replaced whole: retired at once, with no writer. An entry put
            // off can be replaced; one for one case or taken back cannot.
            (false, false) => {
                r.pair == Pair::Replaced && matches!(r.other.mark.as_deref(), None | Some("later"))
            }
        };
        if whole {
            store::replaced(app, pass, r.other.seen(), me.seen())
                .await?
                .ok_or(CHANGED)?;
        }
    }
    // Combined: one line in the place of this entry and its inputs. Never
    // with a marked entry, a long record, one the person wrote by hand, or
    // one of the other preference list.
    let with: Vec<&Read> = reads
        .iter()
        .filter(|r| r.pair == Pair::Combined && !r.across)
        .filter(|r| r.other.mark.is_none() && !r.other.by_hand && !r.other.long())
        .collect();
    if with.is_empty() {
        return Ok(Met::Stands);
    }
    if with.len() > packets::INPUTS {
        told.reason = Some("too_many");
        return Ok(Met::Stands);
    }
    // The newest of them is the person's latest word; the rest are inputs.
    let newest = with.iter().rfind(|r| r.swapped);
    let (new, new_subject) = match newest {
        Some(r) => (&r.other, subject_of(db, &r.other, subject).await?),
        None => (me, subject.clone()),
    };
    let mut inputs: Vec<&Entry> = with
        .iter()
        .map(|r| &r.other)
        .filter(|e| e.id != new.id)
        .collect();
    if new.id != me.id {
        inputs.push(me);
    }
    let mut olders = Vec::new();
    for input in &inputs {
        olders.push(older(db, input).await?);
    }
    let seen: Vec<Seen> = inputs.iter().map(|e| e.seen()).collect();
    // The one loop: a line that fails is written once more with the failed
    // points named and checked once more. An edit gets one writing.
    let writings = if job.why == "edited" { 1 } else { 2 };
    let mut again: Option<(String, Vec<String>)> = None;
    for attempt in 1..=writings {
        let failed = again
            .as_ref()
            .map(|(line, failed)| (line.as_str(), failed.as_slice()));
        let prompt = packets::writer_combined(&new_subject, &olders, failed);
        let line = match packets::written_line(&write(app, told, &me.owner, prompt).await?) {
            Ok(line) => line,
            Err(why) => {
                told.reason = Some(why);
                return Ok(Met::Stands);
            }
        };
        told.requests += 1;
        let scores = jev::yes_or_no(&packets::request_3(&new_subject, &line, &olders)).await?;
        note(told, 3, attempt, &scores, |question| {
            let n: usize = question.split_once('_')?.1.parse().ok()?;
            inputs.get(n.checked_sub(1)?).map(|e| e.id)
        });
        let failed = lines::failed(&scores);
        if failed.is_empty() {
            let acted = store::combined(app, pass, new.seen(), &seen, &line)
                .await?
                .ok_or(CHANGED)?;
            let written = Subject {
                line,
                ..new_subject
            };
            return Ok(Met::Combined(Box::new((
                fresh(db, acted.entry).await?,
                written,
            ))));
        }
        again = Some((line, failed));
    }
    // Failed again: everything is left as it was. What was replaced whole
    // stays retired.
    told.reason = Some("failed_twice");
    Ok(Met::Stands)
}

/// A current entry as the new one of a pair: its line, with what its
/// references point to as what was said. It holds where the other one does.
async fn subject_of(db: &PgPool, e: &Entry, beside: &Subject) -> sqlx::Result<Subject> {
    let (around, _) = around(db, e, None).await?;
    Ok(Subject {
        kind: e.kind.clone(),
        place: beside.place.clone(),
        made_on: String::new(),
        line: e.body.clone(),
        context: packets::context(&around),
    })
}

/// Request 4 for the related streams of a decision in a stream whose line is
/// final: asked once, about every stream that holds cards but its own. What
/// the person set or removed is left alone by the store.
async fn relate(
    app: &App,
    pass: &Pass,
    told: &mut Judged,
    e: Entry,
    subject: &Subject,
) -> Result<Entry, Stop> {
    let db = &app.db;
    let (false, Some(home), None) = (e.preference(), e.stream_id, &e.mark) else {
        return Ok(e);
    };
    let others = streams(db, e.project_id, Some(home)).await?;
    if others.is_empty() {
        return Ok(e);
    }
    let (place, made_on) = place_of(db, &e, false).await?;
    let about = Subject {
        made_on,
        ..subject.clone()
    };
    let scores = ask_streams(told, &about, &place, &others, Streams::Related).await?;
    let marked: Vec<(Uuid, f64)> = scores
        .into_iter()
        .filter(|(_, _, score)| lines::affects(*score))
        .map(|(id, _, score)| (id, score))
        .collect();
    store::related(app, pass, e.seen(), &marked)
        .await?
        .ok_or(CHANGED)?;
    fresh(db, e.id).await
}

/// The lines the engine retired from this entry's list in the last 30 days,
/// read before the pass retires anything: for request 5.
async fn lines_said_before(db: &PgPool, e: &Entry) -> sqlx::Result<Vec<(Uuid, String)>> {
    sqlx::query_as(
        "SELECT o.id,o.body FROM entries o
         WHERE o.owner=$2 AND o.kind=$4 AND NOT o.current AND o.id<>$1
           AND o.retired_why IN ('replaced','combined','limit','now_global')
           AND o.retired_at>clock_timestamp()-interval '30 days' AND entry_now(o.id) IS DISTINCT FROM $1
           AND o.project_id IS NOT DISTINCT FROM $3
           AND (o.kind='preference' OR CASE WHEN $5::uuid IS NULL THEN o.stream_id IS NULL
                ELSE o.stream_id IN (SELECT split_from($5)) END)
         ORDER BY o.retired_at DESC,o.id LIMIT $6",
    )
    .bind(e.id)
    .bind(&e.owner)
    .bind(e.project_id)
    .bind(&e.kind)
    .bind(e.stream_id)
    .bind(packets::RETIRED as i64)
    .fetch_all(db)
    .await
}

/// Request 5, said again: whether the new line states again what an entry
/// the engine retired held. The answers are logged. Nothing acts on them,
/// and a request that fails changes nothing.
async fn said_again(told: &mut Judged, subject: &Subject, retired: &[(Uuid, String)]) {
    if retired.is_empty() {
        return;
    }
    let texts: Vec<String> = retired.iter().map(|(_, line)| line.clone()).collect();
    told.requests += 1;
    let Ok(scores) = jev::yes_or_no(&packets::request_5(subject, &texts)).await else {
        return;
    };
    note(told, 5, 1, &scores, |question| {
        let n: usize = question.split_once('_')?.1.parse().ok()?;
        retired.get(n.checked_sub(1)?).map(|(id, _)| *id)
    });
}

// Making room.

/// One list under the limit.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum List {
    /// A person's decisions of one stream, or with none of the whole project.
    Decisions(String, Uuid, Option<Uuid>),
    /// A person's decisions related to one stream.
    Related(String, Uuid, Uuid),
    /// A person's preferences of one project, or with none their global ones.
    Preferences(String, Option<Uuid>),
}

impl List {
    pub(super) fn of(e: &Entry) -> Self {
        match (e.preference(), e.project_id) {
            (false, Some(project)) => List::Decisions(e.owner.clone(), project, e.stream_id),
            _ => List::Preferences(e.owner.clone(), e.project_id),
        }
    }
}

/// The lists of the streams a decision is related to.
async fn related_lists(db: &PgPool, e: &Entry) -> sqlx::Result<Vec<List>> {
    let (false, Some(project)) = (e.preference(), e.project_id) else {
        return Ok(Vec::new());
    };
    let streams: Vec<Uuid> = sqlx::query_scalar(
        "SELECT stream_id FROM decision_related WHERE decision_id=$1 AND removed_by IS NULL ORDER BY stream_id",
    )
    .bind(e.id)
    .fetch_all(db)
    .await?;
    Ok(streams
        .into_iter()
        .map(|stream| List::Related(e.owner.clone(), project, stream))
        .collect())
}

/// The lists of what a long record's lines became, once every one of its
/// lines is through its pass. None while another line is still to come.
async fn lists_of_record(db: &PgPool, record: Uuid, job: Uuid) -> sqlx::Result<Option<Vec<List>>> {
    let more: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM entry_jobs j JOIN decisions d ON d.id=j.entry_id
            WHERE d.distilled_from=$1 AND j.finished_at IS NULL AND j.id<>$2)",
    )
    .bind(record)
    .bind(job)
    .fetch_one(db)
    .await?;
    if more {
        return Ok(None);
    }
    let now: Vec<Entry> = sqlx::query_as(
        "SELECT DISTINCT e.* FROM decisions l JOIN entries e ON e.id=entry_now(l.id)
         WHERE l.distilled_from=$1 AND e.current",
    )
    .bind(record)
    .fetch_all(db)
    .await?;
    let mut lists = Vec::new();
    for e in &now {
        lists.push(List::of(e));
        lists.extend(related_lists(db, e).await?);
    }
    Ok(Some(lists))
}

/// An entry of a list, in the order in which entries leave it.
#[derive(sqlx::FromRow)]
struct Place {
    id: Uuid,
    revision: i32,
    /// The person brought it back to this list: it does not leave it again.
    restored: bool,
}

/// Bring each list back to the limit. A marked entry goes first, then the
/// lowest score, the oldest on a tie; one without a score counts as 0.5. In
/// a related list the score is Jev's for that stream, a mark the person set
/// is the last to go, and what goes is the mark: the decision stays in force
/// in its own stream. Never an entry in `keep`, one the person brought back,
/// a long record that has not had its pass, or what a stream has from one it
/// was split from. Each one that leaves has its receipt.
pub(super) async fn make_room(
    app: &App,
    pass: &Pass,
    lists: &[List],
    keep: &[Uuid],
) -> Result<(), Stop> {
    let db = &app.db;
    let limit = store::limit(db).await? as usize;
    let mut done: Vec<&List> = Vec::new();
    for list in lists {
        if done.contains(&list) {
            continue;
        }
        done.push(list);
        const RESTORED: &str =
            "EXISTS(SELECT FROM entry_receipts x WHERE x.entry_id=e.id AND x.action='left'
            AND x.undone_at IS NOT NULL AND x.detail->>'stream' IS NOT DISTINCT FROM $3::text)";
        let (rows, stream): (Vec<Place>, Option<Uuid>) = match list {
            List::Decisions(owner, project, stream) => {
                let sql = format!(
                    "SELECT e.id,e.revision,{} AS restored
                     FROM decisions_for($1,$2,$4) f JOIN entries e ON e.id=f.id
                     WHERE f.counts AND f.list=CASE WHEN $4::uuid IS NULL THEN 'project' ELSE 'stream' END
                     ORDER BY e.mark IS NULL,coalesce(e.impact,0.5),e.created_at,e.id",
                    RESTORED
                );
                let rows = sqlx::query_as(&sql)
                    .bind(owner)
                    .bind(project)
                    .bind(None::<Uuid>)
                    .bind(stream)
                    .fetch_all(db)
                    .await?;
                (rows, None)
            }
            List::Related(owner, project, stream) => {
                let sql = format!(
                    "SELECT e.id,e.revision,{} AS restored
                     FROM decisions_for($1,$2,$3) f JOIN entries e ON e.id=f.id
                     JOIN decision_related r ON r.decision_id=e.id AND r.stream_id=$3 AND r.removed_by IS NULL
                     WHERE f.counts AND f.list='related'
                     ORDER BY r.set_by='person',coalesce(r.score,0.5),e.created_at,e.id",
                    RESTORED
                );
                let rows = sqlx::query_as(&sql)
                    .bind(owner)
                    .bind(project)
                    .bind(stream)
                    .fetch_all(db)
                    .await?;
                (rows, Some(*stream))
            }
            List::Preferences(owner, project) => {
                let sql = format!(
                    "SELECT e.id,e.revision,{} AS restored FROM entries e
                     WHERE e.kind='preference' AND e.owner=$1 AND e.current AND e.project_id IS NOT DISTINCT FROM $2
                     ORDER BY e.mark IS NULL,coalesce(e.impact,0.5),e.created_at,e.id",
                    RESTORED
                );
                let rows = sqlx::query_as(&sql)
                    .bind(owner)
                    .bind(project)
                    .bind(None::<Uuid>)
                    .fetch_all(db)
                    .await?;
                (rows, None)
            }
        };
        let mut over = rows.len().saturating_sub(limit);
        for row in rows
            .iter()
            .filter(|row| !row.restored && !keep.contains(&row.id))
        {
            if over == 0 {
                break;
            }
            let seen = Seen {
                id: row.id,
                revision: row.revision,
            };
            // One that changed meanwhile stays: the next one leaves instead.
            if store::left(app, pass, seen, stream).await?.is_some() {
                over -= 1;
            }
        }
    }
    Ok(())
}
