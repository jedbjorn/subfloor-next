//! The store of entries: the one place that changes a decision or a
//! preference. An entry belongs to one person. A decision holds for one
//! stream of a project or for the whole project, a preference for one
//! project or for all of that person's. What the person changes is saved as
//! made and is in force at once. The engine changes entries through the
//! actions here and in no other way: reworded, combined, replaced, a repeat,
//! widened, placed, related, distilled, left a list, mark. Each checks that
//! everything it touches is still as the caller read it and otherwise changes
//! nothing, so the engine is never the last writer over a person. Each leaves
//! a receipt with Undo and a row in the log.
//!
//! A long record (more than one line or 280 characters) is in force as it is
//! and has a state of its own: it waits for its pass, or it rests after one
//! that left it as it is. Distilled, its lines take its place.
//!
//! A clean-up of one list with the planner (`clean_up`) is many of the
//! person's edits written at once.
mod clean_up;
pub(crate) use clean_up::{Act, Change, CleanUp, clean_up, fullest};

use super::relink;
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict, denied, missing,
    vault::scrub,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction, types::Json as Db};
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;

pub(crate) const MAX_CHARS: usize = 280;
/// How many lines one long record is distilled into at most.
pub(crate) const MAX_LINES: usize = 8;
/// How long an edit rests before its pass, so that several quick edits are
/// one pass. A long record that was written or edited waits as long.
pub(crate) const EDIT_WAIT_SECONDS: f64 = 300.0;
const SECRET: &str = "A vault value appears in this text. Keep secrets out of project records.";

/// A reference to something the person said: the turn and the message in it.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
pub(crate) struct Source {
    pub run: Uuid,
    pub message: String,
}

/// A decision or a preference, as the view `entries` reads both.
#[derive(sqlx::FromRow, Clone, Debug)]
pub(crate) struct Entry {
    pub id: Uuid,
    pub kind: String,
    pub owner: String,
    /// None for a global preference.
    pub project_id: Option<Uuid>,
    /// The stream a decision belongs to. None: the whole project.
    pub stream_id: Option<Uuid>,
    /// The feature a decision was made on. It decides nothing.
    pub made_on: Option<Uuid>,
    pub body: String,
    pub mark: Option<String>,
    pub by_hand: bool,
    /// One line of at most 280 characters. Not so for a longer record.
    pub line: bool,
    pub current: bool,
    pub impact: Option<f64>,
    #[sqlx(json)]
    pub sources: Vec<Source>,
    pub revision: i32,
    /// A long record in force: "waits" for its pass, or "rests" after one
    /// that left it as it is.
    pub distil: Option<String>,
    /// The long record this line was distilled from.
    pub distilled_from: Option<Uuid>,
}

impl Entry {
    pub(crate) fn preference(&self) -> bool {
        self.kind == "preference"
    }
    /// More than one line or 280 characters: the engine distils it and
    /// writes it into no single line.
    pub(crate) fn long(&self) -> bool {
        !one_line(&self.body)
    }
    pub(crate) fn seen(&self) -> Seen {
        Seen {
            id: self.id,
            revision: self.revision,
        }
    }
}

/// An entry as the caller read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub id: Uuid,
    pub revision: i32,
}

/// The pass an engine action belongs to, for its receipt: the job, the chat
/// the entry was filed in, and whether the pass ran with no turn following.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pass {
    pub job: Option<Uuid>,
    pub conversation: Option<Uuid>,
    pub held: bool,
    /// The pass on a long record or on one of its lines: its receipts show
    /// together, once no record of that person waits in the project.
    pub backlog: bool,
    /// The clean-up it belongs to: its receipts show as one line.
    pub clean_up: Option<Cleaned>,
}

/// One clean-up: how many decisions its list held before and after.
#[derive(Clone, Copy, Serialize)]
pub(crate) struct Cleaned {
    pub id: Uuid,
    pub before: i64,
    pub after: i64,
}

/// What an engine action did: its receipt, when it left one, and the entry
/// that is in force for it now.
#[derive(Debug)]
pub(crate) struct Acted {
    /// Read by the tests: the worker needs only the entry.
    #[allow(dead_code)]
    pub receipt: Option<Uuid>,
    pub entry: Uuid,
}

/// One line of at most 280 characters.
pub(crate) fn one_line(body: &str) -> bool {
    let body = body.trim();
    !body.is_empty() && body.chars().count() <= MAX_CHARS && !body.contains(['\n', '\r'])
}

/// How many entries each list holds. The one number, set for the server.
pub(crate) async fn limit(db: impl sqlx::PgExecutor<'_>) -> sqlx::Result<i32> {
    sqlx::query_scalar("SELECT entry_limit FROM decision_settings")
        .fetch_one(db)
        .await
}

pub(crate) async fn entry(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> sqlx::Result<Option<Entry>> {
    sqlx::query_as("SELECT * FROM entries WHERE id=$1")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// These entries, locked, in the order asked for. Fewer when one is gone.
async fn locked(tx: &mut Tx<'_>, ids: &[Uuid]) -> sqlx::Result<Vec<Entry>> {
    for table in ["decisions", "preferences"] {
        sqlx::query(&format!(
            "SELECT FROM {table} WHERE id=ANY($1) ORDER BY id FOR UPDATE"
        ))
        .bind(ids)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query_as(
        "SELECT e.* FROM unnest($1::uuid[]) WITH ORDINALITY t(id,place) JOIN entries e ON e.id=t.id
         ORDER BY t.place",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
}

struct New<'a> {
    kind: &'a str,
    owner: &'a str,
    project: Option<Uuid>,
    stream: Option<Uuid>,
    made_on: Option<Uuid>,
    body: &'a str,
    mark: Option<&'a str>,
    by_hand: bool,
    line: bool,
    impact: Option<f64>,
    sources: &'a [Source],
    supersedes: Option<Uuid>,
    distilled_from: Option<Uuid>,
}

impl<'a> New<'a> {
    /// An entry in the place of `e`, with its evidence and score.
    fn like(e: &'a Entry, body: &'a str) -> Self {
        Self {
            kind: &e.kind,
            owner: &e.owner,
            project: e.project_id,
            stream: e.stream_id,
            made_on: e.made_on,
            body,
            mark: e.mark.as_deref(),
            by_hand: false,
            line: true,
            impact: e.impact,
            sources: &e.sources,
            supersedes: None,
            distilled_from: None,
        }
    }
}

/// A new entry, in force. The database refuses a decision without a project.
/// It is on no card: a stream is where a decision holds. A long one has not
/// had its pass, and waits for it as long as an edit does.
async fn insert(tx: &mut Tx<'_>, n: &New<'_>) -> Api<Uuid> {
    if n.kind == "preference" {
        return Ok(sqlx::query_scalar(
            "INSERT INTO preferences(login,project_id,body,impact,mark,by_hand,sources)
             VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING id",
        )
        .bind(n.owner)
        .bind(n.project)
        .bind(n.body.trim())
        .bind(n.impact)
        .bind(n.mark)
        .bind(n.by_hand)
        .bind(Db(n.sources))
        .fetch_one(&mut **tx)
        .await?);
    }
    Ok(sqlx::query_scalar(
        "INSERT INTO decisions(project_id,author,body,status,memory,stream_id,made_on,impact,later,read_as,
            by_hand,sources,supersedes,distilled_from,distil,distil_from)
         VALUES($1,$2,$3,'active',$4,$5,$6,$7,coalesce($8='later',false),nullif($8,'later'),$9,$10,$11,$12,
            CASE WHEN entry_long($3) THEN 'waits' END,
            CASE WHEN entry_long($3) THEN clock_timestamp()+make_interval(secs=>$13) END)
         RETURNING id",
    )
    .bind(n.project)
    .bind(n.owner)
    .bind(n.body.trim())
    .bind(n.line)
    .bind(n.stream)
    .bind(n.made_on)
    .bind(n.impact)
    .bind(n.mark)
    .bind(n.by_hand)
    .bind(Db(n.sources))
    .bind(n.supersedes)
    .bind(n.distilled_from)
    .bind(EDIT_WAIT_SECONDS)
    .fetch_one(&mut **tx)
    .await?)
}

/// The cards a longer record is linked to, as (feature, decision).
async fn links(tx: &mut Tx<'_>, id: Uuid) -> sqlx::Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as("SELECT feature_id,decision_id FROM feature_decisions WHERE decision_id=$1")
        .bind(id)
        .fetch_all(&mut **tx)
        .await
}

/// Out of force, readable, with why and what took its place. Returns the
/// card links it had, which go with it.
async fn retire(tx: &mut Tx<'_>, e: &Entry, why: &str, by: Option<Uuid>) -> Api<Vec<(Uuid, Uuid)>> {
    retire_for(tx, e, why, by, |_| Vec::new()).await
}

/// The same, with the card links that take the place of its own in one
/// change of the plan: each card is changed once.
async fn retire_for(
    tx: &mut Tx<'_>,
    e: &Entry,
    why: &str,
    by: Option<Uuid>,
    on: impl FnOnce(&[(Uuid, Uuid)]) -> Vec<(Uuid, Uuid)>,
) -> Api<Vec<(Uuid, Uuid)>> {
    if e.preference() {
        sqlx::query(
            "UPDATE preferences SET active=false,retired_why=$2,replaced_by=$3,retired_at=clock_timestamp(),
                revision=revision+1 WHERE id=$1",
        )
        .bind(e.id)
        .bind(why)
        .bind(by)
        .execute(&mut **tx)
        .await?;
        return Ok(Vec::new());
    }
    sqlx::query(
        "UPDATE decisions SET status=CASE WHEN $3::uuid IS NULL THEN 'obsolete' ELSE 'superseded' END,
            retired_why=$2,replaced_by=$3,retired_at=clock_timestamp(),revision=revision+1 WHERE id=$1",
    )
    .bind(e.id)
    .bind(why)
    .bind(by)
    .execute(&mut **tx)
    .await?;
    let off = links(tx, e.id).await?;
    if let Some(project) = e.project_id {
        relink(tx, project, &off, &on(&off)).await?;
    }
    Ok(off)
}

/// Back in force, by the person's hand, so the engine leaves it, and back
/// on those of `cards` that were its own.
async fn restore(tx: &mut Tx<'_>, e: &Entry, cards: &[(Uuid, Uuid)]) -> Api<()> {
    if e.preference() {
        sqlx::query(
            "UPDATE preferences SET active=true,retired_why=NULL,replaced_by=NULL,retired_at=NULL,by_hand=true,
                revision=revision+1 WHERE id=$1",
        )
        .bind(e.id)
        .execute(&mut **tx)
        .await?;
        return Ok(());
    }
    sqlx::query(
        "UPDATE decisions SET status='active',retired_why=NULL,replaced_by=NULL,retired_at=NULL,by_hand=true,
            revision=revision+1 WHERE id=$1",
    )
    .bind(e.id)
    .execute(&mut **tx)
    .await?;
    let on: Vec<_> = cards.iter().copied().filter(|(_, d)| *d == e.id).collect();
    if let Some(project) = e.project_id {
        relink(tx, project, &[], &on).await?;
    }
    Ok(())
}

/// Count a change that leaves the row where it is.
async fn touch(tx: &mut Tx<'_>, e: &Entry, by_hand: bool) -> sqlx::Result<()> {
    let table = if e.preference() {
        "preferences"
    } else {
        "decisions"
    };
    sqlx::query(&format!(
        "UPDATE {table} SET revision=revision+1,by_hand=by_hand OR $2 WHERE id=$1"
    ))
    .bind(e.id)
    .bind(by_hand)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Where a decision holds: one stream, or the whole project.
async fn rehome(tx: &mut Tx<'_>, e: &Entry, stream: Option<Uuid>) -> sqlx::Result<()> {
    sqlx::query("UPDATE decisions SET stream_id=$2 WHERE id=$1")
        .bind(e.id)
        .bind(stream)
        .execute(&mut **tx)
        .await?;
    // A decision is not related to its own stream.
    sqlx::query("DELETE FROM decision_related WHERE decision_id=$1 AND stream_id=$2")
        .bind(e.id)
        .bind(stream)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn set_mark(tx: &mut Tx<'_>, e: &Entry, mark: Option<&str>) -> sqlx::Result<()> {
    let sql = if e.preference() {
        "UPDATE preferences SET mark=$2 WHERE id=$1"
    } else {
        "UPDATE decisions SET later=coalesce($2='later',false),read_as=nullif($2,'later') WHERE id=$1"
    };
    sqlx::query(sql)
        .bind(e.id)
        .bind(mark)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Related streams of earlier decisions go on to the one that takes their
/// place: all of them, or only those the person set or removed.
async fn carry(tx: &mut Tx<'_>, from: &[Uuid], to: Uuid, persons: bool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO decision_related(decision_id,stream_id,score,set_by,removed_by)
         SELECT DISTINCT ON (r.stream_id) $2,r.stream_id,r.score,r.set_by,r.removed_by FROM decision_related r
         WHERE r.decision_id=ANY($1) AND (NOT $3 OR r.set_by='person' OR r.removed_by='person')
           AND r.stream_id IS DISTINCT FROM (SELECT stream_id FROM decisions WHERE id=$2)
         ORDER BY r.stream_id,r.removed_by='person' DESC NULLS LAST,r.set_by='person' DESC
         ON CONFLICT DO NOTHING",
    )
    .bind(from)
    .bind(to)
    .bind(persons)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// The queue.

/// What a pass has to do beside comparing the entry.
#[derive(Clone, Copy, Default)]
struct Wait {
    /// The text is new, so it is judged. Otherwise the entry is only ranked.
    text_changed: bool,
    /// A decision filed where no card gave it a stream: the pass asks which
    /// stream it belongs to, or the whole project.
    unplaced: bool,
}

/// One pass for this entry. An earlier pass that has not started is the same
/// pass: its wait starts again.
async fn enqueue(tx: &mut Tx<'_>, e: &Entry, why: &str, wait: Wait, run: Option<Uuid>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO entry_jobs(owner,kind,entry_id,project_id,why,text_changed,unplaced,run_id,conversation_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,(SELECT conversation_id FROM runs WHERE id=$8))",
    )
    .bind(&e.owner)
    .bind(&e.kind)
    .bind(e.id)
    .bind(e.project_id)
    .bind(why)
    .bind(wait.text_changed)
    .bind(wait.unplaced)
    .bind(run)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The person changed this entry: a pass that waits for it has nothing left
/// to judge. What one that had not started still had to do.
async fn unqueue(tx: &mut Tx<'_>, id: Uuid) -> sqlx::Result<Wait> {
    let open: Vec<(bool, bool)> = sqlx::query_as(
        "UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='edited'
         WHERE entry_id=$1 AND finished_at IS NULL
         RETURNING text_changed AND why='edited' AND started_at IS NULL,unplaced",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(Wait {
        text_changed: open.iter().any(|(text, _)| *text),
        unplaced: open.iter().any(|(_, unplaced)| *unplaced),
    })
}

// Receipts and the log.

struct Row<'a> {
    event: &'a str,
    action: Option<&'a str>,
    reason: Option<&'a str>,
    since: Option<i32>,
    job: Option<Uuid>,
}

/// One row of numbers, codes and identifiers. Never a line or a message.
async fn log(tx: &mut Tx<'_>, e: &Entry, row: Row<'_>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO entry_log(owner,project_id,stream_id,preference,job_id,entry_id,event,action,reason,since_seconds)
         VALUES($1,$2,$3,$4,$5,$6,$7::text::entry_event,$8::text::entry_action,$9::text::entry_reason,$10)",
    )
    .bind(&e.owner)
    .bind(e.project_id)
    .bind(e.stream_id)
    .bind(e.preference())
    .bind(row.job)
    .bind(e.id)
    .bind(row.event)
    .bind(row.action)
    .bind(row.reason)
    .bind(row.since)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// One answer of Jev: the request it belongs to, the writing it checked, the
/// question, the entry or stream it was asked about, and the score.
pub(crate) struct Score {
    pub request: i16,
    pub attempt: i16,
    pub question: String,
    pub subject: Option<Uuid>,
    pub score: f64,
}

/// What one pass on an entry came to, for its row in the log.
#[derive(Default)]
pub(crate) struct Judged {
    pub job: Option<Uuid>,
    /// Why something was left as it was.
    pub reason: Option<&'static str>,
    pub after_turns: Option<i16>,
    pub cut: bool,
    pub requests: i16,
    pub writer_calls: i16,
    pub scores: Vec<Score>,
}

/// The row of one pass on an entry, with every score. Numbers and codes.
pub(crate) async fn judged(db: &PgPool, e: &Entry, j: &Judged) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO entry_log(owner,project_id,stream_id,preference,job_id,entry_id,event,reason,
            after_turns,cut,requests,writer_calls)
         VALUES($1,$2,$3,$4,$5,$6,'judged',$7::text::entry_reason,$8,$9,$10,$11) RETURNING id",
    )
    .bind(&e.owner)
    .bind(e.project_id)
    .bind(e.stream_id)
    .bind(e.preference())
    .bind(j.job)
    .bind(e.id)
    .bind(j.reason)
    .bind(j.after_turns)
    .bind(j.cut)
    .bind(j.requests)
    .bind(j.writer_calls)
    .fetch_one(&mut *tx)
    .await?;
    let (requests, attempts): (Vec<i16>, Vec<i16>) = j.scores.iter().map(|s| (s.request, s.attempt)).unzip();
    let (questions, subjects): (Vec<&str>, Vec<Option<Uuid>>) =
        j.scores.iter().map(|s| (s.question.as_str(), s.subject)).unzip();
    let scores: Vec<f32> = j.scores.iter().map(|s| s.score as f32).collect();
    sqlx::query(
        "INSERT INTO entry_log_scores(log_id,request,attempt,question,subject,score)
         SELECT $1,s.request,s.attempt,s.question::entry_question,s.subject,s.score
         FROM unnest($2::smallint[],$3::smallint[],$4::text[],$5::uuid[],$6::real[])
            s(request,attempt,question,subject,score)",
    )
    .bind(id)
    .bind(requests)
    .bind(attempts)
    .bind(questions)
    .bind(subjects)
    .bind(scores)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Of an `entry_receipts` row: the person's own change in a clean-up, not
/// the engine's. What left a list to make room for one is the engine's.
const BY_PERSON: &str = "(detail ? 'clean_up' AND action<>'left')";

/// A change by the person. Where the engine wrote or marked this entry, the
/// row names that action and the time since, else the time since filing.
async fn log_person(tx: &mut Tx<'_>, e: &Entry, event: &str) -> sqlx::Result<()> {
    let (action, since) = sqlx::query_as::<_, (Option<String>, Option<i32>)>(&format!(
        "SELECT r.action,extract(epoch FROM clock_timestamp()-coalesce(r.created_at,e.created_at))::int
         FROM entries e LEFT JOIN LATERAL (
            SELECT action,created_at FROM entry_receipts WHERE entry_id=e.id AND undone_at IS NULL AND NOT {BY_PERSON}
            ORDER BY created_at DESC LIMIT 1) r ON true
         WHERE e.id=$1"
    ))
    .bind(e.id)
    .fetch_one(&mut **tx)
    .await?;
    log(
        tx,
        e,
        Row {
            event,
            action: action.as_deref(),
            reason: None,
            since,
            job: None,
        },
    )
    .await
}

/// The receipt of one engine action and its row in the log.
async fn receipt(
    tx: &mut Tx<'_>,
    pass: &Pass,
    about: &Entry,
    action: &str,
    entry: Uuid,
    others: &[Uuid],
    detail: Value,
) -> sqlx::Result<Uuid> {
    let id = show(tx, pass, about, action, entry, others, detail).await?;
    let row = Row {
        event: "action",
        action: Some(action),
        reason: None,
        since: None,
        job: pass.job,
    };
    log(tx, &Entry { id: entry, ..about.clone() }, row).await?;
    Ok(id)
}

/// The receipt alone.
async fn show(
    tx: &mut Tx<'_>,
    pass: &Pass,
    about: &Entry,
    action: &str,
    entry: Uuid,
    others: &[Uuid],
    mut detail: Value,
) -> sqlx::Result<Uuid> {
    if let Some(cleaned) = pass.clean_up {
        detail["clean_up"] = json!(cleaned);
    }
    sqlx::query_scalar(
        "INSERT INTO entry_receipts(owner,project_id,job_id,conversation_id,held,action,entry_id,others,detail,shown_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,CASE WHEN $10 THEN 'infinity' ELSE clock_timestamp() END) RETURNING id",
    )
    .bind(&about.owner)
    .bind(about.project_id)
    .bind(pass.job)
    .bind(pass.conversation)
    .bind(pass.held)
    .bind(action)
    .bind(entry)
    .bind(others)
    .bind(detail)
    .bind(pass.backlog)
    .fetch_one(&mut **tx)
    .await
}

/// Tell the clients: everyone for a decision, since members read it, and
/// only its owner for a preference and for a receipt.
fn told(app: &App, e: &Entry) {
    if e.preference() {
        app.private_changed_in(&e.owner, What::about(About::Decisions));
    } else {
        app.changed_in(
            e.project_id
                .map_or_else(What::default, What::project)
                .on(About::Decisions),
        );
    }
}

// The engine's actions.

/// The entries as the caller read them, locked: all in force, at the same
/// revision and one person's. None when any of them changed, by the person's
/// edit as well: the action then changes nothing, and the log says so.
async fn unchanged(
    tx: &mut Tx<'_>,
    pass: &Pass,
    action: &str,
    seen: &[Seen],
) -> Api<Option<Vec<Entry>>> {
    let ids: Vec<_> = seen.iter().map(|s| s.id).collect();
    let found = locked(tx, &ids).await?;
    let same = found.len() == seen.len()
        && found.iter().zip(seen).all(|(e, s)| {
            e.id == s.id && e.current && e.revision == s.revision && e.owner == found[0].owner
        });
    if same {
        return Ok(Some(found));
    }
    if let Some(e) = found.first() {
        let row = Row {
            event: "refused",
            action: Some(action),
            reason: Some("changed"),
            since: None,
            job: pass.job,
        };
        log(tx, e, row).await?;
    }
    Ok(None)
}

/// What the engine writes is one line without a secret.
fn written(line: &str) -> Api<()> {
    if !one_line(line) {
        return Err(bad("Give one line of at most 280 characters."));
    }
    if scrub::contains_secret(line) {
        return Err(bad(SECRET));
    }
    Ok(())
}

/// Reworded: the entry has a new line. The first one is retired and readable.
pub(crate) async fn reworded(app: &App, pass: &Pass, seen: Seen, line: &str) -> Api<Option<Acted>> {
    written(line)?;
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "reworded", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    if e.long() {
        return Err(bad("A long record is distilled into lines, not reworded."));
    }
    let new = insert(&mut tx, &New::like(e, line)).await?;
    carry(&mut tx, &[e.id], new, false).await?;
    let cards = retire(&mut tx, e, "reworded", Some(new)).await?;
    let detail = json!({"cards": cards});
    let receipt = receipt(&mut tx, pass, e, "reworded", new, &[e.id], detail).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: new,
    }))
}

/// What the person said behind all of these, each once.
fn evidence_of(entries: &[Entry]) -> Vec<Source> {
    let mut sources = Vec::new();
    for source in entries.iter().flat_map(|e| &e.sources) {
        if !sources.contains(source) {
            sources.push(source.clone());
        }
    }
    sources
}

/// Combined: one line in the place of the new entry and of each input. It
/// carries the evidence of all of them and the related streams a person set.
pub(crate) async fn combined(
    app: &App,
    pass: &Pass,
    new: Seen,
    inputs: &[Seen],
    line: &str,
) -> Api<Option<Acted>> {
    written(line)?;
    if inputs.is_empty() {
        return Err(bad("Nothing to combine."));
    }
    let mut seen = inputs.to_vec();
    seen.push(new);
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "combined", &seen).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let latest = found.last().expect("the new entry");
    if found.iter().any(|e| e.mark.is_some() || e.kind != latest.kind) {
        return Err(bad("A marked entry is combined with nothing."));
    }
    if found.iter().any(Entry::long) {
        return Err(bad("A long record does not go into one line."));
    }
    let sources = evidence_of(&found);
    let ids: Vec<_> = found.iter().map(|e| e.id).collect();
    let line = insert(
        &mut tx,
        &New {
            sources: &sources,
            ..New::like(latest, line)
        },
    )
    .await?;
    carry(&mut tx, &ids, line, true).await?;
    let mut cards = Vec::new();
    for e in &found {
        cards.extend(retire(&mut tx, e, "combined", Some(line)).await?);
    }
    let detail = json!({"cards": cards});
    let receipt = receipt(&mut tx, pass, latest, "combined", line, &ids, detail).await?;
    tx.commit().await?;
    told(app, latest);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: line,
    }))
}

/// Replaced: the old entry is retired for the new one, with no new text. A
/// project preference that a global one covers leaves as "now global".
pub(crate) async fn replaced(app: &App, pass: &Pass, old: Seen, new: Seen) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "replaced", &[old, new]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let (old, new) = (&found[0], &found[1]);
    if new.mark.is_some() || old.kind != new.kind {
        return Err(bad("A marked entry replaces nothing."));
    }
    let global = old.preference() && old.project_id.is_some() && new.project_id.is_none();
    let why = if global { "now_global" } else { "replaced" };
    let cards = retire(&mut tx, old, why, Some(new.id)).await?;
    let detail = json!({"cards": cards});
    let receipt = receipt(&mut tx, pass, new, "replaced", new.id, &[old.id], detail).await?;
    tx.commit().await?;
    told(app, new);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: new.id,
    }))
}

/// A repeat: the new entry is retired into the old one, which keeps its text
/// and its number.
pub(crate) async fn repeat(app: &App, pass: &Pass, new: Seen, old: Seen) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "repeat", &[new, old]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let (new, old) = (&found[0], &found[1]);
    if old.kind != new.kind {
        return Err(bad("A decision and a preference do not repeat each other."));
    }
    let cards = retire(&mut tx, new, "repeat", Some(old.id)).await?;
    let detail = json!({"cards": cards});
    let receipt = receipt(&mut tx, pass, old, "repeat", old.id, &[new.id], detail).await?;
    tx.commit().await?;
    told(app, old);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: old.id,
    }))
}

/// Widened: a decision of one stream holds for the whole project.
pub(crate) async fn widened(app: &App, pass: &Pass, seen: Seen) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "widened", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    let Some(stream) = e.stream_id else {
        return Err(bad("Only a decision of one stream can be widened."));
    };
    rehome(&mut tx, e, None).await?;
    touch(&mut tx, e, false).await?;
    let detail = json!({"stream": stream});
    let receipt = receipt(&mut tx, pass, e, "widened", e.id, &[], detail).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: e.id,
    }))
}

/// Placed: a decision filed where no card gave it a stream belongs to this
/// one. Left for the whole project, it needs no action.
pub(crate) async fn placed(app: &App, pass: &Pass, seen: Seen, stream: Uuid) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "placed", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    let (Some(project), None, false) = (e.project_id, e.stream_id, e.preference()) else {
        return Err(bad("Only a decision without a stream can be placed."));
    };
    streams_of(&mut tx, project, &[stream]).await?;
    rehome(&mut tx, e, Some(stream)).await?;
    touch(&mut tx, e, false).await?;
    let detail = json!({"stream": stream});
    let receipt = receipt(&mut tx, pass, e, "placed", e.id, &[], detail).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: e.id,
    }))
}

/// Related: the engine's marks of this decision are these streams, each
/// with its score. What a person set or removed, and what left a list, is
/// left alone. A receipt names the streams that are new.
pub(crate) async fn related(
    app: &App,
    pass: &Pass,
    seen: Seen,
    streams: &[(Uuid, f64)],
) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "related", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    if e.stream_id.is_none() || e.mark.is_some() {
        return Err(bad(
            "Only an unmarked decision of one stream has related streams.",
        ));
    }
    let (ids, scores): (Vec<Uuid>, Vec<f64>) = streams.iter().copied().unzip();
    let gone = sqlx::query(
        "DELETE FROM decision_related WHERE decision_id=$1 AND set_by='engine' AND removed_by IS NULL
            AND stream_id<>ALL($2)",
    )
    .bind(e.id)
    .bind(&ids)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let kept = sqlx::query(
        "UPDATE decision_related r SET score=f.score FROM unnest($2::uuid[],$3::float8[]) f(id,score)
         WHERE r.decision_id=$1 AND r.stream_id=f.id AND r.set_by='engine' AND r.removed_by IS NULL
           AND r.score IS DISTINCT FROM f.score",
    )
    .bind(e.id)
    .bind(&ids)
    .bind(&scores)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let added: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO decision_related(decision_id,stream_id,score,set_by)
         SELECT $1,f.id,f.score,'engine' FROM unnest($2::uuid[],$3::float8[]) f(id,score)
         JOIN streams x ON x.id=f.id AND x.project_id=$4 WHERE f.id<>$5
         ON CONFLICT DO NOTHING RETURNING stream_id",
    )
    .bind(e.id)
    .bind(&ids)
    .bind(&scores)
    .bind(e.project_id)
    .bind(e.stream_id)
    .fetch_all(&mut *tx)
    .await?;
    if gone + kept > 0 || !added.is_empty() {
        touch(&mut tx, e, false).await?;
    }
    let receipt = if added.is_empty() {
        None
    } else {
        let detail = json!({"streams": added});
        Some(receipt(&mut tx, pass, e, "related", e.id, &[], detail).await?)
    };
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt,
        entry: e.id,
    }))
}

/// One line a long record is distilled into.
pub(crate) struct Line<'a> {
    pub body: &'a str,
    /// Jev's impact score for it. It only ranks.
    pub impact: Option<f64>,
    /// Read as for the whole project. It decides only for a record that has
    /// no stream and is on no card of one.
    pub project: bool,
}

/// Distilled: the lines of a long record take its place. Each is an entry in
/// force of the record's owner, with the record and its own sources as
/// evidence and the record's mark. A record with a stream gives lines in that
/// stream. One on cards and without a stream of its own gives lines in the
/// stream of its first card, made on that card, and related by the person's
/// hand to the streams of its other cards. One with neither gives lines for
/// the whole project: those read as for it stay there, and the pass of each
/// other one asks for its stream. Every line has its pass queued, without a
/// wait. The record is retired and readable, "distilled into" its lines.
/// Returns the lines beside the receipt.
pub(crate) async fn distilled(
    app: &App,
    pass: &Pass,
    seen: Seen,
    lines: &[Line<'_>],
) -> Api<Option<(Acted, Vec<Uuid>)>> {
    if lines.is_empty() || lines.len() > MAX_LINES {
        return Err(bad("A long record becomes one to eight lines."));
    }
    for line in lines {
        written(line.body)?;
    }
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "distilled", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    if e.preference() || e.distil.as_deref() != Some("waits") {
        return Err(bad("Only a long record that waits for its pass is distilled."));
    }
    // Its cards that are in a stream, as the record lists them.
    let on: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT f.id,f.stream_id FROM feature_decisions l JOIN features f ON f.id=l.feature_id
         JOIN feature_numbers n ON n.feature_id=f.id
         WHERE l.decision_id=$1 AND f.stream_id IS NOT NULL ORDER BY n.number",
    )
    .bind(e.id)
    .fetch_all(&mut *tx)
    .await?;
    let (stream, made_on) = match (e.stream_id, on.first()) {
        (Some(stream), _) => (Some(stream), e.made_on),
        (None, Some((card, stream))) => (Some(*stream), Some(*card)),
        (None, None) => (None, e.made_on),
    };
    let mut also: Vec<Uuid> = on.iter().map(|(_, stream)| *stream).collect();
    also.retain(|other| e.stream_id.is_none() && Some(*other) != stream);
    let mut made = Vec::new();
    for line in lines {
        let new = insert(
            &mut tx,
            &New {
                stream,
                made_on,
                impact: line.impact,
                distilled_from: Some(e.id),
                ..New::like(e, line.body)
            },
        )
        .await?;
        // What the person chose stays theirs: nothing judges it again.
        carry(&mut tx, &[e.id], new, true).await?;
        sqlx::query(
            "INSERT INTO decision_related(decision_id,stream_id,set_by)
             SELECT DISTINCT $1,s,'person' FROM unnest($2::uuid[]) s ON CONFLICT DO NOTHING",
        )
        .bind(new)
        .bind(&also)
        .execute(&mut *tx)
        .await?;
        let now = entry(&mut *tx, new).await?.ok_or_else(missing)?;
        let wait = Wait {
            text_changed: true,
            unplaced: stream.is_none() && !line.project,
        };
        enqueue(&mut tx, &now, "distilled", wait, None).await?;
        made.push(new);
    }
    let cards = retire(&mut tx, e, "distilled", None).await?;
    let detail = json!({"cards": cards});
    let receipt = receipt(&mut tx, pass, e, "distilled", e.id, &made, detail).await?;
    tx.commit().await?;
    told(app, e);
    let acted = Acted {
        receipt: Some(receipt),
        entry: e.id,
    };
    Ok(Some((acted, made)))
}

/// A pass left a long record as it is: it stays in force, unchanged, and
/// rests with the reason until its owner asks again or edits it. The log
/// names the reason. Not for Jev being off: then nothing was asked.
pub(crate) async fn left_as_is(app: &App, pass: &Pass, seen: Seen, reason: &str) -> Api<Option<()>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "distilled", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    if e.distil.as_deref() != Some("waits") {
        return Err(bad("Only a long record that waits for its pass can be left as it is."));
    }
    // The state is not the entry: what the person reads of it is unchanged.
    sqlx::query(
        "UPDATE decisions SET distil='rests',distil_from=NULL,distil_why=$2::text::entry_reason WHERE id=$1",
    )
    .bind(e.id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    let row = Row {
        event: "refused",
        action: Some("distilled"),
        reason: Some(reason),
        since: None,
        job: pass.job,
    };
    log(&mut tx, e, row).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(()))
}

/// Left a list at the limit: the entry is retired, or with a stream the
/// decision stays in force in its own and is no longer related to that one.
pub(crate) async fn left(
    app: &App,
    pass: &Pass,
    seen: Seen,
    stream: Option<Uuid>,
) -> Api<Option<Acted>> {
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "left", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    if e.distil.as_deref() == Some("waits") {
        return Err(bad("A long record that waits for its pass takes no place in a list."));
    }
    let mut detail = json!({"limit": limit(&mut *tx).await?});
    if let Some(stream) = stream {
        let gone = sqlx::query(
            "UPDATE decision_related SET removed_by='engine',changed_at=clock_timestamp()
             WHERE decision_id=$1 AND stream_id=$2 AND removed_by IS NULL",
        )
        .bind(e.id)
        .bind(stream)
        .execute(&mut *tx)
        .await?;
        if gone.rows_affected() == 0 {
            return Err(bad("This decision is not related to that stream."));
        }
        touch(&mut tx, e, false).await?;
        detail["stream"] = json!(stream);
    } else {
        detail["cards"] = json!(retire(&mut tx, e, "limit", None).await?);
    }
    let receipt = receipt(&mut tx, pass, e, "left", e.id, &[], detail).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: e.id,
    }))
}

/// Mark: read as put off, for one case or taken back. It stays on its list.
pub(crate) async fn marked(app: &App, pass: &Pass, seen: Seen, mark: &str) -> Api<Option<Acted>> {
    if !matches!(mark, "later" | "one_case" | "taken_back") {
        return Err(bad("The marks are later, one_case and taken_back."));
    }
    let mut tx = app.db.begin().await?;
    let Some(found) = unchanged(&mut tx, pass, "mark", &[seen]).await? else {
        tx.commit().await?;
        return Ok(None);
    };
    let e = &found[0];
    set_mark(&mut tx, e, Some(mark)).await?;
    touch(&mut tx, e, false).await?;
    let detail = json!({"mark": mark});
    let receipt = receipt(&mut tx, pass, e, "mark", e.id, &[], detail).await?;
    tx.commit().await?;
    told(app, e);
    Ok(Some(Acted {
        receipt: Some(receipt),
        entry: e.id,
    }))
}

/// Jev's impact score. It only ranks, so it is no change to the entry.
pub(crate) async fn scored(db: &PgPool, id: Uuid, impact: f64) -> sqlx::Result<()> {
    for table in ["decisions", "preferences"] {
        sqlx::query(&format!("UPDATE {table} SET impact=$2 WHERE id=$1"))
            .bind(id)
            .bind(impact)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// More of what the person said: references to the turns that followed.
pub(crate) async fn add_evidence(db: &mut PgConnection, id: Uuid, more: &[Source]) -> sqlx::Result<()> {
    for table in ["decisions", "preferences"] {
        sqlx::query(&format!(
            "UPDATE {table} t SET sources=t.sources||coalesce((SELECT jsonb_agg(s) FROM jsonb_array_elements($2) s
                WHERE NOT t.sources @> jsonb_build_array(s)),'[]') WHERE id=$1"
        ))
        .bind(id)
        .bind(Db(more))
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

// Undo.

fn ids(value: &Value) -> Vec<Uuid> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// Undo one engine action or one change of a clean-up, as the person's edit:
/// what comes back is by hand and rests. Refused when the entries are no
/// longer as the action left them.
pub(crate) async fn undo(app: &App, login: &str, id: Uuid) -> Api<()> {
    let gone = || conflict("This has changed since. Open the entry to see it as it is now.");
    let mut tx = app.db.begin().await?;
    type Receipt = (String, Uuid, Vec<Uuid>, Value, bool, i32, bool);
    let (action, entry_id, others, detail, undone, since, persons) = sqlx::query_as::<_, Receipt>(&format!(
        "SELECT action,entry_id,others,detail,undone_at IS NOT NULL,
            extract(epoch FROM clock_timestamp()-created_at)::int,{BY_PERSON}
         FROM entry_receipts WHERE id=$1 AND owner=$2 FOR UPDATE"
    ))
    .bind(id)
    .bind(login)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    if undone {
        return Err(conflict("This is undone already."));
    }
    let mut all = vec![entry_id];
    all.extend(&others);
    let mut found = locked(&mut tx, &all).await?;
    if found.len() != all.len() {
        return Err(gone());
    }
    let e = found.remove(0);
    // What the action retired comes back only if nothing else touched it.
    let replaced_by: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT e.replaced_by FROM unnest($1::uuid[]) WITH ORDINALITY t(id,place) JOIN entries e ON e.id=t.id
         ORDER BY t.place",
    )
    .bind(&others)
    .fetch_all(&mut *tx)
    .await?;
    let back = |found: &[Entry]| {
        found
            .iter()
            .zip(&replaced_by)
            .all(|(o, by)| !o.current && *by == Some(e.id))
    };
    // The cards a longer record was on when the action retired it.
    let cards: Vec<(Uuid, Uuid)> = serde_json::from_value(detail["cards"].clone()).unwrap_or_default();
    let stream = serde_json::from_value::<Uuid>(detail["stream"].clone()).ok();
    match action.as_str() {
        "reworded" | "combined" | "preference" | "moved" | "mark_lifted" if !found.is_empty() => {
            if !e.current || !back(&found) {
                return Err(gone());
            }
            let first = (found.len() == 1).then(|| found[0].id);
            retire(&mut tx, &e, "undone", first).await?;
            for old in &found {
                restore(&mut tx, old, &cards).await?;
            }
        }
        "replaced" | "repeat" => {
            if !back(&found) {
                return Err(gone());
            }
            restore(&mut tx, &found[0], &cards).await?;
        }
        "distilled" => {
            // The record is back as it was and rests. Its lines that are
            // still in force leave for it. One that has left since, and what
            // took its place, stays as it is.
            let distilled: Option<String> =
                sqlx::query_scalar("SELECT retired_why FROM decisions WHERE id=$1")
                    .bind(e.id)
                    .fetch_one(&mut *tx)
                    .await?;
            if e.current || distilled.as_deref() != Some("distilled") {
                return Err(gone());
            }
            for line in found.iter().filter(|line| line.current) {
                sqlx::query(
                    "UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='undone'
                     WHERE entry_id=$1 AND finished_at IS NULL",
                )
                .bind(line.id)
                .execute(&mut *tx)
                .await?;
                retire(&mut tx, line, "undone", Some(e.id)).await?;
            }
            restore(&mut tx, &e, &cards).await?;
            sqlx::query("UPDATE decisions SET distil='rests',distil_from=NULL,distil_why='undone' WHERE id=$1")
                .bind(e.id)
                .execute(&mut *tx)
                .await?;
        }
        "widened" | "placed" | "moved" => {
            // Widened goes back to its stream, placed to none.
            let (was, back) = match action.as_str() {
                "widened" => (None, stream),
                "placed" => (stream, None),
                _ => (stream, serde_json::from_value::<Uuid>(detail["from"].clone()).ok()),
            };
            let there: bool = sqlx::query_scalar(
                "SELECT count(*)=cardinality($1::uuid[]) FROM streams WHERE id=ANY($1) AND project_id=$2",
            )
            .bind([was, back].into_iter().flatten().collect::<Vec<_>>())
            .bind(e.project_id)
            .fetch_one(&mut *tx)
            .await?;
            if !e.current || !there || e.stream_id != was {
                return Err(gone());
            }
            rehome(&mut tx, &e, back).await?;
            if detail["related"] == true {
                sqlx::query(
                    "INSERT INTO decision_related(decision_id,stream_id,set_by) VALUES($1,$2,'person') ON CONFLICT DO NOTHING",
                )
                .bind(e.id)
                .bind(was)
                .execute(&mut *tx)
                .await?;
            }
            touch(&mut tx, &e, true).await?;
        }
        "related" => {
            if !e.current {
                return Err(gone());
            }
            sqlx::query(
                "UPDATE decision_related SET removed_by='person',changed_at=clock_timestamp()
                 WHERE decision_id=$1 AND stream_id=ANY($2)",
            )
            .bind(e.id)
            .bind(ids(&detail["streams"]))
            .execute(&mut *tx)
            .await?;
            touch(&mut tx, &e, false).await?;
        }
        "mark_lifted" => {
            if !e.current || e.mark.is_some() {
                return Err(gone());
            }
            set_mark(&mut tx, &e, detail["mark"].as_str()).await?;
            touch(&mut tx, &e, true).await?;
        }
        "left" | "retired" => match stream {
            Some(stream) => {
                if !e.current {
                    return Err(gone());
                }
                sqlx::query(
                    "UPDATE decision_related SET removed_by=NULL,set_by='person',changed_at=clock_timestamp()
                     WHERE decision_id=$1 AND stream_id=$2",
                )
                .bind(e.id)
                .bind(stream)
                .execute(&mut *tx)
                .await?;
                touch(&mut tx, &e, false).await?;
            }
            None => {
                if e.current {
                    return Err(gone());
                }
                restore(&mut tx, &e, &cards).await?;
            }
        },
        _ => {
            if !e.current || e.mark.as_deref() != detail["mark"].as_str() {
                return Err(gone());
            }
            set_mark(&mut tx, &e, None).await?;
            touch(&mut tx, &e, true).await?;
        }
    }
    sqlx::query("UPDATE entry_receipts SET undone_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let row = Row {
        event: "undone",
        action: (!persons).then_some(&*action),
        reason: None,
        since: Some(since),
        job: None,
    };
    log(&mut tx, &e, row).await?;
    tx.commit().await?;
    told(app, &e);
    // What came back can be a decision where a preference was.
    if let Some(old) = found.first().filter(|old| old.kind != e.kind) {
        told(app, old);
    }
    Ok(())
}

// The person's own changes.

/// What a person changes on their own entry. Each part is optional, and the
/// last edit wins.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    /// Earlier clients send the revision they read.
    #[serde(default, rename = "revision")]
    pub _revision: serde::de::IgnoredAny,
    /// New wording. A decision gets a new number.
    pub body: Option<String>,
    /// "decision" or "preference".
    pub kind: Option<String>,
    /// "stream" or "project" for a decision, "project" or "global" for a preference.
    pub place: Option<String>,
    /// The stream it belongs to, with place "stream".
    pub stream: Option<Uuid>,
    /// The project a global preference goes to.
    pub project: Option<Uuid>,
    /// Lift Later, One case or Taken back.
    #[serde(default)]
    pub lift_mark: bool,
    /// Related streams to add and to remove.
    #[serde(default)]
    pub relate: Vec<Uuid>,
    #[serde(default)]
    pub unrelate: Vec<Uuid>,
}

/// This person's own entry, locked.
async fn own(tx: &mut Tx<'_>, login: &str, id: Uuid) -> Api<Entry> {
    let e = locked(tx, &[id]).await?.pop().ok_or_else(missing)?;
    let reads: bool = sqlx::query_scalar("SELECT entry_read_by($1,$2,$3,$4)")
        .bind(login)
        .bind(&e.owner)
        .bind(&e.kind)
        .bind(e.project_id)
        .fetch_one(&mut **tx)
        .await?;
    if !reads {
        return Err(missing());
    }
    if e.owner != login {
        return Err(denied());
    }
    Ok(e)
}

async fn member(tx: &mut Tx<'_>, login: &str, project: Uuid) -> Api<()> {
    sqlx::query(
        "SELECT FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 FOR SHARE OF m",
    )
    .bind(project)
    .bind(login)
    .fetch_optional(&mut **tx)
    .await?
    .map(|_| ())
    .ok_or_else(missing)
}

async fn streams_of(tx: &mut Tx<'_>, project: Uuid, ids: &[Uuid]) -> Api<()> {
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (SELECT FROM streams WHERE project_id=$1 AND id=ANY($2) FOR SHARE) s",
    )
    .bind(project)
    .bind(ids)
    .fetch_one(&mut **tx)
    .await?;
    let mut distinct = ids.to_vec();
    distinct.sort();
    distinct.dedup();
    if found != distinct.len() as i64 {
        return Err(bad("Choose streams of this project."));
    }
    Ok(())
}

/// The person's edit: text, kind, place, related streams, a mark lifted.
/// Saved as made and in force at once, with one pass queued. Returns the
/// entry as it is now.
pub(crate) async fn edit(app: &App, login: &str, id: Uuid, edit: Edit) -> Api<Uuid> {
    let mut tx = app.db.begin().await?;
    let e = own(&mut tx, login, id).await?;
    if !e.current {
        return Err(conflict("This entry is no longer in force."));
    }
    crate::teammates::acting(&mut tx, login, None).await?;
    let Some((now, wait)) = apply(&mut tx, login, &e, &edit).await? else {
        return Ok(e.id);
    };
    if now.long() {
        // A long record has no job. Its edit starts one more pass of its
        // own, after the same wait: a new text has that state from its
        // saving, and one that stayed gets it here.
        if now.id == e.id {
            sqlx::query(
                "UPDATE decisions SET distil='waits',distil_why=NULL,
                    distil_from=clock_timestamp()+make_interval(secs=>$2) WHERE id=$1",
            )
            .bind(e.id)
            .bind(EDIT_WAIT_SECONDS)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        enqueue(&mut tx, &now, "edited", wait, None).await?;
    }
    tx.commit().await?;
    told(app, &e);
    told(app, &now);
    Ok(now.id)
}

/// One edit of this person's own entry in force, without its pass. A new
/// text or kind is a new entry; the earlier one is retired and stays
/// readable. Returns the entry as it is now and what a pass on it has to do.
/// None: it changes nothing.
async fn apply(tx: &mut Tx<'_>, login: &str, e: &Entry, edit: &Edit) -> Api<Option<(Entry, Wait)>> {
    let kind = edit.kind.as_deref().unwrap_or(&e.kind);
    let preference = match kind {
        "preference" => true,
        "decision" => false,
        _ => return Err(bad("The kinds are decision and preference.")),
    };
    let here = match (e.preference(), e.stream_id, e.project_id) {
        (false, Some(_), _) => "stream",
        (_, _, Some(_)) => "project",
        _ => "global",
    };
    // A changed kind keeps the project; a decision starts on the whole project.
    let place = match edit.place.as_deref() {
        Some(place) => place,
        None if preference == e.preference() => here,
        None => "project",
    };
    let (project, stream) = match (preference, place) {
        (true, "global") => (None, None),
        (false, "global") => {
            return Err(bad(
                "A decision belongs to one project. Make it a preference to hold in all your projects.",
            ));
        }
        (true, "stream") => return Err(bad("A preference belongs to a project or to all of them.")),
        (_, "project" | "stream") => {
            let project = e
                .project_id
                .or(edit.project)
                .ok_or_else(|| bad("Send the project it belongs to."))?;
            member(tx, login, project).await?;
            let stream = match place {
                "stream" => Some(
                    edit.stream
                        .or(e.stream_id)
                        .ok_or_else(|| bad("Send the stream it belongs to."))?,
                ),
                _ => None,
            };
            streams_of(tx, project, stream.as_slice()).await?;
            (Some(project), stream)
        }
        _ => return Err(bad("The places are stream, project and global.")),
    };
    let moved = preference != e.preference() || project != e.project_id || stream != e.stream_id;
    let lifted = edit.lift_mark && e.mark.is_some();
    let line = preference || e.line;
    let body = edit.body.as_deref().unwrap_or(&e.body).trim();
    if edit.body.is_some() || preference != e.preference() {
        if line && !one_line(body) {
            return Err(bad("Give one line of at most 280 characters."));
        }
        crate::api::text(body, 4096)?;
        if scrub::contains_secret(body) {
            return Err(bad(SECRET));
        }
    }
    let mark = e.mark.as_deref().filter(|_| !edit.lift_mark);
    // A wait that had not started is this same pass, with what it had to do.
    let waiting = unqueue(tx, e.id).await?;
    let now = if edit.body.is_some() || preference != e.preference() {
        let new = insert(
            tx,
            &New {
                kind,
                project,
                stream,
                made_on: e.made_on.filter(|_| !preference),
                mark,
                by_hand: true,
                line,
                ..New::like(e, body)
            },
        )
        .await?;
        if !preference && !e.preference() {
            carry(tx, &[e.id], new, false).await?;
        }
        // A longer record stays on its cards under its new number.
        let stays = project.is_some() && !line;
        retire_for(tx, e, "edited", Some(new), |cards| {
            let moved = cards.iter().map(|(card, _)| (*card, new));
            moved.filter(|_| stays).collect()
        })
        .await?;
        entry(&mut **tx, new).await?.ok_or_else(missing)?
    } else {
        if e.preference() {
            sqlx::query("UPDATE preferences SET project_id=$2 WHERE id=$1")
                .bind(e.id)
                .bind(project)
                .execute(&mut **tx)
                .await?;
        } else if moved {
            rehome(tx, e, stream).await?;
        }
        if lifted {
            set_mark(tx, e, None).await?;
        }
        Entry {
            project_id: project,
            stream_id: stream,
            ..e.clone()
        }
    };
    let (mut added, mut removed) = (0, 0);
    if !edit.relate.is_empty() || !edit.unrelate.is_empty() {
        let (Some(project), Some(own), false) = (now.project_id, now.stream_id, now.preference())
        else {
            return Err(bad("Only a decision of one stream has related streams."));
        };
        let all: Vec<Uuid> = edit.relate.iter().chain(&edit.unrelate).copied().collect();
        streams_of(tx, project, &all).await?;
        if all.contains(&own) {
            return Err(bad("A decision is not related to its own stream."));
        }
        // The person's choice stays: nothing sets a removed one again.
        for (streams, gone) in [(&edit.relate, None), (&edit.unrelate, Some("person"))] {
            let changed = sqlx::query(
                "INSERT INTO decision_related(decision_id,stream_id,set_by,removed_by)
                 SELECT DISTINCT $1,s,'person',$3 FROM unnest($2::uuid[]) s
                 ON CONFLICT (decision_id,stream_id) DO UPDATE SET removed_by=$3,changed_at=clock_timestamp(),
                    set_by=CASE WHEN $3 IS NULL THEN 'person' ELSE decision_related.set_by END,
                    score=CASE WHEN $3 IS NULL THEN NULL ELSE decision_related.score END",
            )
            .bind(now.id)
            .bind(streams)
            .bind(gone)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if gone.is_none() {
                added += changed;
            } else {
                removed += changed;
            }
        }
    }
    let changes = [
        (edit.body.is_some(), "edited"),
        (moved, "moved"),
        (lifted, "mark_lifted"),
        (added > 0, "related_added"),
        (removed > 0, "related_removed"),
    ];
    if !changes.iter().any(|(changed, _)| *changed) {
        return Ok(None);
    }
    for (_, event) in changes.iter().filter(|(changed, _)| *changed) {
        log_person(tx, e, event).await?;
    }
    if now.id == e.id {
        touch(tx, e, true).await?;
    }
    // Where the person chose a place, nothing is left to ask about it.
    let wait = Wait {
        text_changed: edit.body.is_some() || waiting.text_changed,
        unplaced: waiting.unplaced && edit.place.is_none() && !now.preference() && now.stream_id.is_none(),
    };
    Ok(Some((now, wait)))
}

/// Retire: out of force at once. It stays readable.
pub(crate) async fn retire_own(app: &App, login: &str, id: Uuid) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let e = own(&mut tx, login, id).await?;
    if !e.current {
        return Err(conflict("This entry is no longer in force."));
    }
    crate::teammates::acting(&mut tx, login, None).await?;
    retire_by_hand(&mut tx, &e).await?;
    tx.commit().await?;
    told(app, &e);
    Ok(())
}

async fn retire_by_hand(tx: &mut Tx<'_>, e: &Entry) -> Api<Vec<(Uuid, Uuid)>> {
    unqueue(tx, e.id).await?;
    log_person(tx, e, "retired").await?;
    retire(tx, e, "retired", None).await
}

/// Try again: a long record that a pass left as it is, or whose distilling
/// its owner undid, gets one more pass, at once.
pub(crate) async fn again(app: &App, login: &str, id: Uuid) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let e = own(&mut tx, login, id).await?;
    if !e.current || e.distil.as_deref() != Some("rests") {
        return Err(conflict("This record is not left as it is."));
    }
    crate::teammates::acting(&mut tx, login, None).await?;
    sqlx::query("UPDATE decisions SET distil='waits',distil_why=NULL,distil_from=clock_timestamp() WHERE id=$1")
        .bind(e.id)
        .execute(&mut *tx)
        .await?;
    let row = Row {
        event: "again",
        action: Some("distilled"),
        reason: None,
        since: None,
        job: None,
    };
    log(&mut tx, &e, row).await?;
    tx.commit().await?;
    told(app, &e);
    Ok(())
}

/// A decision written directly, by CLI or API: that member's own, in force
/// at once, of any length. It can replace one of their own. A long one has
/// not had its pass.
pub(crate) async fn write(
    tx: &mut Tx<'_>,
    project: Uuid,
    login: &str,
    body: &str,
    supersedes: Option<Uuid>,
) -> Api<Uuid> {
    sqlx::query(
        "SELECT FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(project)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?;
    crate::teammates::acting(tx, login, None).await?;
    let body = crate::api::text(body, 4096)?;
    let gone = || conflict("The original decision is no longer active.");
    let old = match supersedes {
        Some(id) => {
            let old = locked(tx, &[id]).await?.pop().ok_or_else(gone)?;
            if old.preference() || old.project_id != Some(project) || !old.current {
                return Err(gone());
            }
            if old.owner != login {
                return Err(denied());
            }
            Some(old)
        }
        None => None,
    };
    let id = insert(
        tx,
        &New {
            kind: "decision",
            owner: login,
            project: Some(project),
            // In the place of the one it replaces.
            stream: old.as_ref().and_then(|old| old.stream_id),
            made_on: None,
            body,
            mark: None,
            by_hand: false,
            line: false,
            impact: None,
            sources: &[],
            supersedes,
            distilled_from: None,
        },
    )
    .await?;
    if let Some(old) = old {
        unqueue(tx, old.id).await?;
        // It takes the cards of the one it replaces.
        retire_for(tx, &old, "edited", Some(id), |cards| {
            cards.iter().map(|(card, _)| (*card, id)).collect()
        })
        .await?;
    }
    Ok(id)
}

// Reading, for the app and the API.

/// One decision as the app shows it: $1 the reader, $2 the server owner's
/// name, $3 the project. From `decisions d` with its number `n`. A long
/// record in force says whether it waits for its pass or rests and why; a
/// distilled one names its lines, and a line the record it came from.
const DECISION: &str = "jsonb_build_object('id',d.id,'kind','decision','number',n.number,
    'title',decision_title(d.body),'status',d.status,'memory',d.memory,
    'mark',CASE WHEN d.later THEN 'later' ELSE d.read_as END,
    'revision',d.revision,'created_at',d.created_at,
    'mine',coalesce(d.accepted_by,d.author)=$1,
    'author',credit(coalesce(d.accepted_by,d.author),NULL,(SELECT sole_member($3)),$2),
    'features',coalesce(CASE WHEN EXISTS(SELECT FROM feature_decisions WHERE decision_id=d.id)
        THEN decision_feature_refs(d.id) END,'[]'),
    'stream',stream_reference(d.stream_id),'made_on',feature_reference(d.project_id,d.made_on),
    'related',coalesce((SELECT jsonb_agg(stream_reference(r.stream_id)||jsonb_build_object('by',r.set_by)
            ORDER BY r.changed_at,r.stream_id)
        FROM decision_related r WHERE r.decision_id=d.id AND r.removed_by IS NULL AND d.stream_id IS NOT NULL),'[]'),
    'retired_why',d.retired_why,'retired_at',d.retired_at,'replaced_by',d.replaced_by,
    'distil',CASE WHEN d.status='active' THEN d.distil END,
    'distil_why',CASE WHEN d.status='active' THEN d.distil_why END,
    'distilled_into',coalesce((SELECT jsonb_agg(jsonb_build_object('id',l.id,'number',o.number) ORDER BY o.number)
        FROM decisions l JOIN decision_numbers o ON o.decision_id=l.id
        WHERE l.distilled_from=d.id AND d.retired_why='distilled'),'[]'))";

const DECISION_DETAIL: &str = "jsonb_build_object('body',d.body,'project_id',d.project_id,
    'later',d.later,'by_hand',d.by_hand,'stream_id',d.stream_id,'supersedes',d.supersedes,
    'distilled_from',(SELECT jsonb_build_object('id',o.decision_id,'number',o.number)
        FROM decision_numbers o WHERE o.decision_id=d.distilled_from))";

/// One preference, for its owner. From `preferences p`.
const PREFERENCE: &str = "jsonb_build_object('id',p.id,'kind','preference','body',p.body,
    'project_id',p.project_id,'global',p.project_id IS NULL,'status',CASE WHEN p.active THEN 'active' ELSE 'retired' END,
    'mark',p.mark,'by_hand',p.by_hand,'revision',p.revision,'created_at',p.created_at,'mine',true,
    'retired_why',p.retired_why,'retired_at',p.retired_at,'replaced_by',p.replaced_by)";

/// The project's decisions the reader may read: their own, and by the read
/// rule their teammates', in force.
pub(crate) async fn decisions(app: &App, login: &str, project: Option<Uuid>) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(&format!(
        "SELECT {DECISION}||{DECISION_DETAIL}
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         JOIN members m ON m.project_id=d.project_id AND m.login=$1
         WHERE d.project_id=$3 AND d.status='active'
           AND entry_read_by($1,coalesce(d.accepted_by,d.author),'decision',d.project_id)
         ORDER BY d.created_at DESC,n.number"
    ))
    .bind(login)
    .bind(crate::teammates::owner(app))
    .bind(project)
    .fetch_all(&app.db)
    .await
}

/// The reader's own preferences in force: this project's, then the global ones.
pub(crate) async fn preferences(db: &PgPool, login: &str, project: Option<Uuid>) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(&format!(
        "SELECT {PREFERENCE} FROM preferences p WHERE p.login=$1 AND p.active
            AND (p.project_id IS NULL OR p.project_id=$2)
         ORDER BY p.project_id IS NULL,p.created_at DESC,p.id"
    ))
    .bind(login)
    .bind(project)
    .fetch_all(db)
    .await
}

/// The reader's own entries that are no longer in force, the newest first.
pub(crate) async fn retired(app: &App, login: &str, project: Uuid) -> Api<Value> {
    let decisions: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT {DECISION}||{DECISION_DETAIL}
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         JOIN members m ON m.project_id=d.project_id AND m.login=$1
         WHERE d.project_id=$3 AND d.status IN ('superseded','obsolete') AND coalesce(d.accepted_by,d.author)=$1
         ORDER BY coalesce(d.retired_at,d.created_at) DESC,n.number LIMIT 500"
    ))
    .bind(login)
    .bind(crate::teammates::owner(app))
    .bind(project)
    .fetch_all(&app.db)
    .await?;
    let preferences: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT {PREFERENCE} FROM preferences p WHERE p.login=$1 AND NOT p.active
            AND (p.project_id IS NULL OR p.project_id=$2)
         ORDER BY coalesce(p.retired_at,p.created_at) DESC,p.id LIMIT 500"
    ))
    .bind(login)
    .bind(project)
    .fetch_all(&app.db)
    .await?;
    Ok(json!({"decisions": decisions, "preferences": preferences}))
}

#[derive(Default, Deserialize)]
pub(crate) struct EntryList {
    #[serde(default)]
    query: String,
    #[serde(default)]
    retired: bool,
    feature: Option<Uuid>,
    entry: Option<Uuid>,
    stream: Option<Uuid>,
}

/// Search the stored text before returning the fields the list shows.
pub(crate) async fn summaries(app: &App, login: &str, project: Option<Uuid>, list: &EntryList) -> Api<Value> {
    let query = list.query.trim();
    let collation = crate::api::search_collation(&app.db, !query.is_empty()).await?;
    let decisions: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT {DECISION} FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         JOIN members m ON m.project_id=d.project_id AND m.login=$1
         WHERE d.project_id=$3 AND entry_read_by($1,coalesce(d.accepted_by,d.author),'decision',d.project_id)
           AND (d.id=$7 OR (CASE WHEN $5 THEN d.status IN ('superseded','obsolete')
                    AND coalesce(d.accepted_by,d.author)=$1 ELSE d.status='active' END
                AND ($6::uuid IS NULL OR EXISTS(
                    SELECT FROM feature_decisions f WHERE f.feature_id=$6 AND f.decision_id=d.id))
                AND ($8::uuid IS NULL OR EXISTS(
                    WITH RECURSIVE ancestors AS (
                        SELECT id,parent_id FROM streams WHERE project_id=$3 AND id=$8
                        UNION SELECT s.id,s.parent_id FROM ancestors a
                        JOIN streams s ON s.id=a.parent_id AND s.project_id=$3
                    )
                    SELECT FROM ancestors a WHERE a.id=d.stream_id OR EXISTS(
                        SELECT FROM decision_related r WHERE r.decision_id=d.id
                            AND r.stream_id=a.id AND r.removed_by IS NULL AND d.stream_id IS NOT NULL)))
                AND CASE WHEN $4='' THEN true
                    WHEN $4 ~ '^#[0-9]+$' THEN n.number::text=ltrim(substr($4,2),'0')
                    ELSE strpos(lower(d.body COLLATE {collation}),lower($4 COLLATE {collation}))>0
                      OR strpos(lower(('Decision #'||n.number||' · '||decision_title(d.body)) COLLATE {collation}),lower($4 COLLATE {collation}))>0
                      OR strpos(lower(credit(coalesce(d.accepted_by,d.author),NULL,(SELECT sole_member($3)),$2) COLLATE {collation}),lower($4 COLLATE {collation}))>0
                      OR EXISTS(SELECT FROM streams s JOIN stream_numbers sn ON sn.stream_id=s.id
                          WHERE s.id=d.stream_id AND strpos(lower(('Stream #'||sn.number||' · '||s.name) COLLATE {collation}),lower($4 COLLATE {collation}))>0)
                      OR EXISTS(SELECT FROM jsonb_array_elements(decision_feature_refs(d.id)) f
                          WHERE strpos(lower(('Feature #'||(f->>'number')||' · '||(f->>'title')) COLLATE {collation}),lower($4 COLLATE {collation}))>0)
                    END))
         ORDER BY CASE WHEN $5 THEN coalesce(d.retired_at,d.created_at) ELSE d.created_at END DESC,n.number
         LIMIT CASE WHEN $5 AND $4='' AND $7 IS NULL THEN 500 END"
    ))
    .bind(login)
    .bind(crate::teammates::owner(app))
    .bind(project)
    .bind(query)
    .bind(list.retired)
    .bind(list.feature)
    .bind(list.entry)
    .bind(list.stream)
    .fetch_all(&app.db)
    .await?;
    let preferences: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT jsonb_build_object('id',p.id,'kind','preference','title',decision_title(p.body),
            'project_id',p.project_id,'global',p.project_id IS NULL,
            'status',CASE WHEN p.active THEN 'active' ELSE 'retired' END,
            'mark',p.mark,'revision',p.revision,'created_at',p.created_at,'mine',true,
            'retired_why',p.retired_why,'retired_at',p.retired_at,'replaced_by',p.replaced_by)
         FROM preferences p WHERE p.login=$1 AND (p.project_id IS NULL OR
             (p.project_id=$2 AND EXISTS(SELECT FROM members WHERE project_id=$2 AND login=$1)))
           AND (p.id=$6 OR (p.active<>$4 AND $5::uuid IS NULL AND $7::uuid IS NULL
                AND strpos(lower(p.body COLLATE {collation}),lower($3 COLLATE {collation}))>0))
         ORDER BY CASE WHEN NOT $4 THEN p.project_id IS NULL END,
             CASE WHEN $4 THEN coalesce(p.retired_at,p.created_at) ELSE p.created_at END DESC,p.id
         LIMIT CASE WHEN $4 AND $3='' AND $6 IS NULL THEN 500 END",
    ))
    .bind(login)
    .bind(project)
    .bind(query)
    .bind(list.retired)
    .bind(list.feature)
    .bind(list.entry)
    .bind(list.stream)
    .fetch_all(&app.db)
    .await?;
    Ok(json!({"decisions": decisions, "personal_preferences": preferences}))
}

pub(crate) async fn bodies(app: &App, login: &str, project: Uuid, ids: &[Uuid]) -> Api<Value> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',e.id,'revision',e.revision,'body',e.body) FROM entries e
         JOIN members m ON m.project_id=$2 AND m.login=$1
         WHERE e.id=ANY($3) AND (e.project_id=$2 OR (e.kind='preference' AND e.project_id IS NULL))
           AND entry_read_by($1,e.owner,e.kind,e.project_id)",
    )
    .bind(login)
    .bind(project)
    .bind(ids)
    .fetch_all(&app.db)
    .await?;
    Ok(json!(rows))
}

async fn shown(app: &App, login: &str, e: &Entry) -> sqlx::Result<Value> {
    if e.preference() {
        return sqlx::query_scalar(&format!(
            "SELECT {PREFERENCE} FROM preferences p WHERE p.id=$2 AND p.login=$1"
        ))
        .bind(login)
        .bind(e.id)
        .fetch_one(&app.db)
        .await;
    }
    sqlx::query_scalar(&format!(
        "SELECT {DECISION}||{DECISION_DETAIL}
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id WHERE d.id=$4"
    ))
    .bind(login)
    .bind(crate::teammates::owner(app))
    .bind(e.project_id)
    .bind(e.id)
    .fetch_one(&app.db)
    .await
}

/// One entry for a reader the rule lets read it: as it was recorded, the
/// entry that stands for it now, what it was combined or reworded from, and
/// for its owner what they said.
pub(crate) async fn one(app: &App, login: &str, id: Uuid) -> Api<Value> {
    let db = &app.db;
    let readable = "SELECT e.* FROM entries e WHERE e.id=$1 AND entry_read_by($2,e.owner,e.kind,e.project_id)";
    let e: Entry = sqlx::query_as(readable)
        .bind(id)
        .bind(login)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)?;
    let now: Option<Entry> = sqlx::query_as(&readable.replace("e.id=$1", "e.id=entry_now($1) AND e.id<>$1"))
        .bind(id)
        .bind(login)
        .fetch_optional(db)
        .await?;
    let latest = now.as_ref().unwrap_or(&e);
    let from: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',o.id,'kind',o.kind,'body',o.body,'why',o.retired_why,
            'number',(SELECT number FROM decision_numbers WHERE decision_id=o.id))
         FROM entries o WHERE o.replaced_by=$1 AND entry_read_by($2,o.owner,o.kind,o.project_id)
         ORDER BY o.created_at,o.id",
    )
    .bind(latest.id)
    .bind(login)
    .fetch_all(db)
    .await?;
    let mut out = json!({"entry": shown(app, login, &e).await?, "from": from});
    if let Some(now) = &now {
        out["now"] = shown(app, login, now).await?;
    }
    if latest.owner == login {
        let said = super::evidence(db, login, &latest.sources).await?;
        out["evidence"] = json!(said.into_iter().map(|(_, text)| text).collect::<Vec<_>>());
    }
    Ok(out)
}

/// The receipts of the last 30 days for their owner, the newest first, each
/// with the current text of its entries and the reply it shows under: the
/// newest one of its chat when the pass ran, or for a held one the reply of
/// the next turn the person started themselves (`own_turns`), never one the
/// host started for them. Worked out here, from stored times. The receipts
/// of a backlog of long records show from when its last record had its pass
/// (`shown_at`), and not before. All of them: Undo is on the receipt, and a
/// backlog can leave hundreds at once.
pub(crate) async fn receipts(db: &PgPool, login: &str, project: Option<Uuid>) -> sqlx::Result<Vec<Value>> {
    receipts_in_chat(db, login, project, None).await
}

pub(crate) async fn receipts_in_chat(db: &PgPool, login: &str, project: Option<Uuid>, chat: Option<Uuid>) -> sqlx::Result<Vec<Value>> {
    const BRIEF: &str = "jsonb_build_object('id',x.id,'kind',x.kind,'body',x.body,'current',x.current,
        'revision',x.revision,'number',(SELECT number FROM decision_numbers WHERE decision_id=x.id),
        'global',x.kind='preference' AND x.project_id IS NULL,'stream',stream_reference(x.stream_id))";
    sqlx::query_scalar(&format!(
        "SELECT jsonb_build_object('id',r.id,'action',r.action,'at',r.created_at,'undone',r.undone_at IS NOT NULL,
            'project_id',r.project_id,'conversation_id',r.conversation_id,'held',r.held,
            'run_id',shown.id,
            'entry',(SELECT {BRIEF} FROM entries x WHERE x.id=r.entry_id),
            'others',coalesce((SELECT jsonb_agg({BRIEF} ORDER BY o.place)
                FROM unnest(r.others) WITH ORDINALITY o(id,place) JOIN entries x ON x.id=o.id),'[]'),
            'streams',coalesce((SELECT jsonb_agg(stream_reference(f.id) ORDER BY f.place)
                FROM (SELECT (v #>> '{{}}')::uuid AS id,place FROM jsonb_array_elements(
                    coalesce(r.detail->'streams','[]')||CASE WHEN r.detail ? 'stream'
                        THEN jsonb_build_array(r.detail->'stream') ELSE '[]' END) WITH ORDINALITY v(v,place)) f),'[]'),
            'mark',r.detail->'mark','limit',r.detail->'limit','clean_up',r.detail->'clean_up')
         FROM entry_receipts r
         LEFT JOIN LATERAL (
            (SELECT t.id,t.conversation_id FROM own_turns t JOIN conversations c ON c.id=t.conversation_id
             WHERE r.held AND c.owner_login=r.owner AND (r.project_id IS NULL OR c.project_id=r.project_id)
               AND t.created_at>r.shown_at ORDER BY t.created_at,t.id LIMIT 1)
            UNION ALL
            (SELECT t.id,t.conversation_id FROM runs t WHERE NOT r.held AND t.conversation_id=r.conversation_id
               AND t.created_at<=r.created_at ORDER BY t.created_at DESC,t.id DESC LIMIT 1)
         ) shown ON true
         WHERE r.owner=$1 AND (r.project_id IS NULL OR r.project_id=$2)
           AND ($3::uuid IS NULL OR ((r.held OR r.conversation_id=$3) AND shown.conversation_id=$3))
           AND r.created_at>clock_timestamp()-interval '30 days' AND r.shown_at<=clock_timestamp()
         ORDER BY r.created_at DESC,r.id"
    ))
    .bind(login)
    .bind(project)
    .bind(chat)
    .fetch_all(db)
    .await
}

/// A person's own log of the last 30 days: counts by what happened, and the
/// rows with their scores, so an agent can audit it. Numbers and codes only.
pub(crate) async fn own_log(db: &PgPool, login: &str, project: Option<Uuid>) -> Api<Value> {
    let mut out = own_counts(db, login, project).await?;
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(l)-'owner'||jsonb_build_object('scores',coalesce((SELECT jsonb_agg(to_jsonb(s)-'log_id'
            ORDER BY s.request,s.attempt,s.question) FROM entry_log_scores s WHERE s.log_id=l.id),'[]'))
         FROM entry_log l WHERE l.owner=$1 AND ($2::uuid IS NULL OR l.project_id IS NULL OR l.project_id=$2)
            AND l.at>clock_timestamp()-interval '30 days'
         ORDER BY l.at DESC,l.id DESC LIMIT 500",
    )
    .bind(login)
    .bind(project)
    .fetch_all(db)
    .await?;
    out["rows"] = json!(rows);
    Ok(out)
}

/// The counts of that log without its rows, and how many long records wait:
/// what a screen shows.
pub(crate) async fn own_counts(db: &PgPool, login: &str, project: Option<Uuid>) -> Api<Value> {
    let counts: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(c) FROM (
            SELECT event,action,reason,CASE WHEN since_seconds<=86400 THEN 'day'
                WHEN since_seconds<=604800 THEN 'week' END AS within,count(*) AS count
            FROM entry_log WHERE owner=$1 AND ($2::uuid IS NULL OR project_id IS NULL OR project_id=$2)
                AND at>clock_timestamp()-interval '30 days'
            GROUP BY 1,2,3,4 ORDER BY 1,2,3,4) c",
    )
    .bind(login)
    .bind(project)
    .fetch_all(db)
    .await?;
    // The long records of theirs that have not had their pass, and since when.
    let waiting: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('count',count(*),'since',min(created_at)) FROM decisions
         WHERE coalesce(accepted_by,author)=$1 AND ($2::uuid IS NULL OR project_id=$2)
           AND status='active' AND distil='waits'",
    )
    .bind(login)
    .bind(project)
    .fetch_one(db)
    .await?;
    Ok(json!({"counts": counts, "long_waiting": waiting}))
}

/// Totals for the whole server: numbers only, no entry and no name.
pub(crate) async fn totals(db: &PgPool) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('event',event,'action',action,'reason',reason,'count',count(*))
         FROM entry_log WHERE at>clock_timestamp()-interval '30 days'
         GROUP BY event,action,reason ORDER BY event,action,reason",
    )
    .fetch_all(db)
    .await
}

/// A new entry from a chat or a step of reviewed work, with its pass queued
/// in the same transaction. A decision takes the stream of the chat's card.
/// Where no card gives it one and it was not filed for the whole project,
/// the pass asks for its stream. Returns it with its number, if it has one,
/// and whether it is new: the same text in force in the same place, or filed
/// by this turn before, is that one.
pub(crate) async fn file(
    tx: &mut Tx<'_>,
    f: &super::Filing<'_>,
    sources: &[Source],
) -> Api<(Uuid, Option<i32>, bool)> {
    let made_on = f.feature.filter(|_| !f.preference);
    let stream: Option<Uuid> = match made_on.filter(|_| !f.wide) {
        Some(card) => sqlx::query_scalar("SELECT stream_id FROM features WHERE id=$1 AND project_id=$2")
            .bind(card)
            .bind(f.project)
            .fetch_optional(&mut **tx)
            .await?
            .flatten(),
        None => None,
    };
    let kind = if f.preference { "preference" } else { "decision" };
    let project = (!(f.preference && f.wide)).then_some(f.project);
    let there = sqlx::query_as::<_, (Uuid, Option<i32>)>(
        "SELECT e.id,n.number FROM entries e LEFT JOIN decision_numbers n ON n.decision_id=e.id
         WHERE e.owner=$1 AND e.kind=$2 AND e.project_id IS NOT DISTINCT FROM $3 AND e.current AND e.body=$4
            AND (e.stream_id IS NOT DISTINCT FROM $5
                OR NOT $7 AND EXISTS(SELECT FROM run_record_writes w WHERE w.run_id=$6 AND w.item_id=e.id))
         LIMIT 1",
    )
    .bind(f.login)
    .bind(kind)
    .bind(project)
    .bind(f.body)
    .bind(stream)
    .bind(f.run)
    .bind(f.wide)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((id, number)) = there {
        if f.wide {
            // It holds for the whole project now: no pass looks for its stream.
            sqlx::query("UPDATE entry_jobs SET unplaced=false WHERE entry_id=$1 AND finished_at IS NULL")
                .bind(id)
                .execute(&mut **tx)
                .await?;
        }
        return Ok((id, number, false));
    }
    let id = insert(
        tx,
        &New {
            kind,
            owner: f.login,
            project,
            stream,
            made_on,
            body: f.body,
            mark: None,
            by_hand: false,
            line: true,
            impact: None,
            sources,
            supersedes: None,
            distilled_from: None,
        },
    )
    .await?;
    let e = entry(&mut **tx, id).await?.ok_or_else(missing)?;
    let wait = Wait {
        text_changed: true,
        unplaced: !f.preference && !f.wide && stream.is_none(),
    };
    enqueue(tx, &e, "filed", wait, Some(f.run)).await?;
    let number = sqlx::query_scalar("SELECT number FROM decision_numbers WHERE decision_id=$1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok((id, number, true))
}
