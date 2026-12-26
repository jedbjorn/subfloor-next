//! Decisions learn when to ask. A shell submits a decision it recognised,
//! with the person's own words (`records::write`). The host checks those
//! words against what they wrote in the chat, lets Jev score the submission
//! when the owner turned that on (`jev`), and decides by rule (`rule`): note
//! it at once with Undo, ask for one tap, or keep it as a hint so a repeat
//! counts. How each one ended is kept, and is all the rule learns from.
//! Jev also files it: the stream, the features it governs, every decision it
//! replaces, and whether it is for later. A refinement, an exception or an
//! unresolved conflict needs a person to reconcile the wording.
//!
//! Authority is the app's: only a project admin's submission can become
//! active, a member's proposes. Accepting, turning down, undoing and filing
//! are requests of a signed-in admin. A shell has no way to make one.
mod jev;
mod review;
mod rule;

use crate::{
    Api, App, api,
    auth::{LOCAL, Operator},
    conflict, denied, handoff, launch, missing,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use jev::{Judged, Material, Unjudged};
use rule::{End, Outcome, Past};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction, types::Json as Db};
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;

/// What a shell reads about decisions, beside the other records.
macro_rules! decision_guidance {
    () => {
        "Use record_decision only for a choice the person settled that future work needs to follow, including a commitment for later. Keep details specific to one spec in that spec. Skip chat orders, corrected facts and your own choices. Read related active decisions first. Skip repeats, ask about unresolved conflicts and wait for open questions to be settled. For a change or exception, carry forward everything that still holds in one complete statement and name the decision it supersedes. Keep future changes separate from decisions in force now. If the timing is wrong, an admin can change it in Filing. Give the reason and quote the person's own words."
    };
}
pub(crate) use decision_guidance;

const NOT_THEIRS: &str = "Those words are not in the person's messages in this chat. Copy them exactly. Your own choice goes in your report, not here.";
const TURNED_DOWN: &str =
    "The person already turned this down. Submit it again only if they say it again.";
const CLOSED: &str =
    "The original decision is no longer active. Read it again with project_records, then retry.";

/// The longest quote kept.
const WORDS: usize = 2000;
/// A repeat of a decision on record is not recorded again from here up.
const SAME: f64 = 0.8;
/// How many decisions on record, and how many features, Jev is asked about.
/// The closest by text come first.
const OFFERED: i64 = 12;

pub fn routes() -> Router<App> {
    Router::new()
        .merge(review::routes())
        .route("/api/server/decisions", get(settings).post(set))
        .route("/api/projects/{id}/decisions/record", get(record))
        .route("/api/decisions/{id}/dismiss", post(dismiss))
        .route("/api/decisions/{id}/undo", post(undo))
        .route("/api/decisions/{id}/filing", post(file))
}

// ---------------------------------------------------------------------------
// What a shell submits.

pub(crate) struct Submission<'a> {
    pub project: Uuid,
    pub login: &'a str,
    pub run: Uuid,
    pub body: &'a str,
    pub words: Option<&'a str>,
    /// Number of the decision it replaces, or of a waiting one it rewords.
    pub supersedes: Option<i32>,
}

/// A submission checked and scored, not yet written.
pub(crate) struct Prepared {
    said: Option<Said>,
    /// The waiting decision this rewords.
    rewords: Option<Uuid>,
    replaces: Option<Numbered>,
    /// A decision on record with this exact text.
    already: Option<Numbered>,
    judged: Result<Judged, Unjudged>,
    known: Vec<Numbered>,
    hints: Vec<Hint>,
    streams: Vec<Numbered>,
    features: Vec<Numbered>,
}

type Numbered = (Uuid, i32);

struct Said {
    /// Which message: "prompt", "input", "question" or "answer" and its id.
    source: String,
    words: String,
}

struct Hint {
    said_in: Option<String>,
}

/// What became of a submission, for the receipt and the shell. One kept as
/// a hint is not a decision and has none of this.
pub(crate) struct Settled {
    pub decision: Uuid,
    /// "noted" without asking; "asked", which waits for the person's tap;
    /// "proposed" by a member, which waits for an admin; "same" as this one.
    pub action: &'static str,
    /// Numbers of the decisions it replaced.
    pub replaced: Vec<i32>,
    pub later: bool,
    pub needs_review: bool,
}

/// Something the person wrote in this chat.
pub(crate) struct Message {
    source: String,
    pub(crate) text: String,
    /// The assistant's words just before it.
    before: String,
    /// The turn it belongs to.
    pub(crate) run: Uuid,
    /// That turn is an ordinary one: not reviewed work, where PLN may pass
    /// on the person's words in its own.
    pub(crate) plain: bool,
}

/// The person's own messages in the chat of `run`, newest first: what they
/// sent, live updates and answers to questions. A turn the host or another
/// role started, a message or an answer a role passed on, a launch form a role
/// filled in, what stands in for a message without words and generated reviews
/// carry other words and are left out.
pub(crate) async fn messages(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Message>> {
    type Row = (
        String,
        Uuid,
        String,
        Option<String>,
        Option<Value>,
        Uuid,
        bool,
    );
    let rows = sqlx::query_as::<_, Row>(
        "WITH own AS (
            SELECT r.*,(SELECT right(b.answer,1500) FROM runs b WHERE b.conversation_id=r.conversation_id
                AND (b.created_at,b.id)<(r.created_at,r.id) ORDER BY b.created_at DESC,b.id DESC LIMIT 1) AS before
            FROM runs r JOIN run_requests q ON q.run_id=r.id
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=$1)
            ORDER BY r.created_at DESC,r.id DESC LIMIT 200)
         SELECT source,id,body,before,answers,m.run,(SELECT delivery IS NULL AND sprint_run IS NULL FROM runs WHERE runs.id=m.run)
         FROM (
            SELECT 'prompt' AS source,id,prompt AS body,before,NULL::jsonb AS answers,created_at,id AS run FROM own
            WHERE role_message IS NULL AND job_parent IS NULL AND NOT unspoken
              AND NOT EXISTS(SELECT FROM run_requests q WHERE q.run_id=own.id AND q.sprint_go)
              AND NOT EXISTS(SELECT FROM spec_reviews s WHERE s.run_id=own.id)
              AND NOT EXISTS(SELECT FROM stream_splits s WHERE s.run_id=own.id)
              AND NOT EXISTS(SELECT FROM launch_proposals l WHERE l.launched_run=own.id)
              AND NOT EXISTS(SELECT FROM question_answers a WHERE a.run_id=own.id AND a.place='woke')
            UNION ALL SELECT 'input',i.id,i.body,NULL,NULL,i.created_at,i.run_id
            FROM run_inputs i JOIN runs r ON r.id=i.run_id
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=$1) AND NOT i.passed_on AND NOT i.unspoken
              AND NOT EXISTS(SELECT FROM question_answers a WHERE a.id=i.id)
            UNION ALL SELECT 'question',q.id,concat_ws(E'\n',q.options->q.choice->>'label',nullif(q.comment,'')),q.body,NULL,
                q.closed_at,coalesce(a.run_id,a.asked_run)
            FROM question_answers a JOIN questions q ON q.id=ANY(a.questions) AND q.submission=a.submission
            JOIN runs r ON r.id=coalesce(a.run_id,a.asked_run)
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=$1)
              AND q.status='answered' AND NOT q.handed_back AND NOT a.passed_on
            UNION ALL SELECT 'answer',q.id,'',NULL,jsonb_build_object('fields',q.fields,'answers',q.answers),q.submitted_at,q.run_id
            FROM run_questions q
            WHERE q.conversation_id=(SELECT conversation_id FROM runs WHERE id=$1) AND q.answers IS NOT NULL
              AND NOT q.passed_on
         ) m ORDER BY created_at DESC LIMIT 400",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    let offered = handoff::lines(db, run).await?;
    let mut all = Vec::new();
    for (source, id, body, before, answers, run, plain) in rows {
        let Some(answers) = answers else {
            all.push(Message {
                source: format!("{source}:{id}"),
                text: launch::own_text(&body, &offered),
                before: before.unwrap_or_default(),
                run,
                plain,
            });
            continue;
        };
        for (i, question, text) in answered(&answers) {
            all.push(Message {
                source: format!("{source}:{id}:{i}"),
                text,
                before: question,
                run,
                plain,
            });
        }
    }
    Ok(all)
}

/// Each question with what the person picked and typed.
fn answered(value: &Value) -> Vec<(usize, String, String)> {
    let empty = Vec::new();
    let fields = value["fields"].as_array().unwrap_or(&empty);
    let answers = value["answers"].as_array().unwrap_or(&empty);
    fields
        .iter()
        .zip(answers)
        .enumerate()
        .map(|(i, (field, answer))| {
            let mut said: Vec<&str> = answer["choices"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter_map(|c| field["options"][c.as_u64()? as usize]["label"].as_str())
                .collect();
            said.extend(answer["text"].as_str().filter(|t| !t.is_empty()));
            let question = field["question"].as_str().unwrap_or_default();
            (i, question.to_owned(), said.join("\n"))
        })
        .collect()
}

/// The part of a long message around the quote.
fn around(text: &str, words: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = flat
        .find(&words)
        .or_else(|| {
            let lower = flat.to_lowercase();
            // Lowercasing can move bytes in some scripts; then take the start.
            (lower.len() == flat.len())
                .then(|| lower.find(&words.to_lowercase()))
                .flatten()
        })
        .unwrap_or(0);
    let start = flat.floor_char_boundary(at.saturating_sub(max / 2));
    jev::clip(&flat[start..], max)
}

fn failed(e: sqlx::Error) -> String {
    crate::records::refusal(&crate::ApiError::from(e))
}

/// Check a submission and have it scored. Nothing is locked or written, so
/// a slow answer holds nobody else up. An error is the shell's sentence.
pub(crate) async fn prepare(app: &App, s: &Submission<'_>) -> Result<Prepared, String> {
    let db = &app.db;
    let mut message = None;
    let mut said = None;
    if let Some(words) = s.words {
        let found = messages(db, s.run)
            .await
            .map_err(failed)?
            .into_iter()
            .find(|m| launch::holds(&m.text, words, 2))
            .ok_or(NOT_THEIRS)?;
        said = Some(Said {
            source: found.source.clone(),
            words: jev::clip(words, WORDS),
        });
        message = Some(found);
    }

    let (mut replaces, mut rewords) = (None, None);
    if let Some(number) = s.supersedes {
        let (id, status, parent, theirs) = sqlx::query_as::<_, (Uuid, String, Option<Uuid>, bool)>(
            "SELECT d.id,d.status,d.supersedes,d.author=$3
                 FROM decision_numbers n JOIN decisions d ON d.id=n.decision_id
                 WHERE d.project_id=$1 AND n.number=$2",
        )
        .bind(s.project)
        .bind(number)
        .bind(s.login)
        .fetch_optional(db)
        .await
        .map_err(failed)?
        .ok_or_else(|| format!("No decision numbered {number} in this project."))?;
        match status.as_str() {
            "active" => replaces = Some((id, number)),
            "proposed" if !theirs => {
                return Err(format!("Decision #{number} is someone else's proposal."));
            }
            "proposed" if said.is_none() => {
                return Err(format!(
                    "Send the person's words that change Decision #{number}."
                ));
            }
            "proposed" => {
                rewords = Some(id);
                if let Some(parent) = parent {
                    replaces = sqlx::query_as(
                        "SELECT decision_id,number FROM decision_numbers WHERE decision_id=$1",
                    )
                    .bind(parent)
                    .fetch_optional(db)
                    .await
                    .map_err(failed)?;
                }
            }
            _ => return Err(CLOSED.to_owned()),
        }
    }

    // The same text from the same message as one they turned down is the
    // shell trying again, not the person saying it again.
    let again: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM decision_submissions WHERE project_id=$1 AND login=$2
            AND lower(btrim(body))=lower(btrim($3)) AND said_in IS NOT DISTINCT FROM $4
            AND ended IN ('refused','undone'))",
    )
    .bind(s.project)
    .bind(s.login)
    .bind(s.body)
    .bind(said.as_ref().map(|s| &s.source))
    .fetch_one(db)
    .await
    .map_err(failed)?;
    if again {
        return Err(TURNED_DOWN.to_owned());
    }
    let already = sqlx::query_as(
        "SELECT d.id,n.number FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         WHERE d.project_id=$1 AND d.status IN ('active','proposed') AND lower(btrim(d.body))=lower(btrim($2))
         ORDER BY d.status,n.number LIMIT 1",
    )
    .bind(s.project)
    .bind(s.body)
    .fetch_optional(db)
    .await
    .map_err(failed)?;

    let mut prepared = Prepared {
        said,
        rewords,
        replaces,
        already,
        judged: Err(Unjudged::Unquoted),
        known: Vec::new(),
        hints: Vec::new(),
        streams: Vec::new(),
        features: Vec::new(),
    };
    let Some(message) = message.filter(|_| prepared.already.is_none()) else {
        return Ok(prepared);
    };
    prepared.judged = if enabled(db).await.map_err(failed)? {
        let material = gather(db, s, &message, &mut prepared)
            .await
            .map_err(failed)?;
        jev::judge(&material).await
    } else {
        Err(Unjudged::Off)
    };
    Ok(prepared)
}

/// What Jev is shown: the submission with the words around it, the closest
/// decisions, how this person's most similar submissions ended, what they
/// said before that was not noted, and the project's streams and features.
async fn gather(
    db: &PgPool,
    s: &Submission<'_>,
    message: &Message,
    p: &mut Prepared,
) -> sqlx::Result<Material> {
    const TERMS: &str =
        "replace(plainto_tsquery('english',left($1,1000))::text,' & ',' | ')::tsquery";
    let rank = format!("ts_rank(to_tsvector('english',body),{TERMS}) DESC,created_at DESC LIMIT 8");
    let known = sqlx::query_as::<_, (Uuid, i32, bool, bool, String)>(&format!(
        "SELECT id,number,status='active',later,body FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         WHERE d.project_id=$2 AND status IN ('active','proposed') AND id IS DISTINCT FROM $3
         ORDER BY id IS NOT DISTINCT FROM $4 DESC,
            EXISTS(SELECT FROM decision_retires r WHERE r.decision_id=$3 AND r.retires=d.id) DESC,
            ts_rank(to_tsvector('english',body),{TERMS}) DESC,created_at DESC LIMIT {OFFERED}"
    ))
    .bind(s.body)
    .bind(s.project)
    .bind(p.rewords)
    .bind(p.replaces.map(|r| r.0))
    .fetch_all(db)
    .await?;
    let earlier = sqlx::query_as::<_, (String, Option<String>, String)>(&format!(
        "SELECT body,words,ended FROM decision_submissions
         WHERE project_id=$2 AND login=$3 AND ended IS NOT NULL AND ended<>'overtaken' ORDER BY {rank}"
    ))
    .bind(s.body)
    .bind(s.project)
    .bind(s.login)
    .fetch_all(db)
    .await?;
    let hints = sqlx::query_as::<_, (String, Option<String>, Option<String>)>(&format!(
        "SELECT body,words,said_in FROM decision_submissions
         WHERE project_id=$2 AND login=$3 AND outcome='hint' ORDER BY {rank}"
    ))
    .bind(s.body)
    .bind(s.project)
    .bind(s.login)
    .fetch_all(db)
    .await?;
    let streams = sqlx::query_as::<_, (Uuid, i32, String, String)>(
        "SELECT s.id,n.number,s.name,s.purpose FROM streams s JOIN stream_numbers n ON n.stream_id=s.id
         WHERE s.project_id=$1 AND NOT EXISTS(SELECT FROM streams c WHERE c.parent_id=s.id)
         ORDER BY (SELECT max(f.updated_at) FROM features f WHERE f.stream_id=s.id) DESC NULLS LAST,n.number LIMIT 50",
    )
    .bind(s.project)
    .fetch_all(db)
    .await?;
    // The feature this chat works on first, then the closest by text.
    let features = sqlx::query_as::<_, (Uuid, i32, bool, String, String)>(&format!(
        "WITH own AS (SELECT r.feature_id AS id FROM runs r JOIN runs here ON here.conversation_id=r.conversation_id
            WHERE here.id=$3 AND r.feature_id IS NOT NULL ORDER BY r.id=here.id DESC,r.created_at DESC LIMIT 1)
         SELECT f.id,n.number,own.id IS NOT NULL,f.title,f.summary
         FROM features f JOIN feature_numbers n ON n.feature_id=f.id LEFT JOIN own ON own.id=f.id
         WHERE f.project_id=$2 AND (f.status<>'retired' OR own.id IS NOT NULL)
         ORDER BY own.id IS NULL,ts_rank(to_tsvector('english',f.title||' '||f.summary),{TERMS}) DESC,
            f.updated_at DESC,n.number LIMIT {OFFERED}"
    ))
    .bind(s.body)
    .bind(s.project)
    .bind(s.run)
    .fetch_all(db)
    .await?;
    p.known = known.iter().map(|k| (k.0, k.1)).collect();
    p.features = features.iter().map(|f| (f.0, f.1)).collect();
    p.streams = streams.iter().map(|s| (s.0, s.1)).collect();
    p.hints = hints
        .iter()
        .map(|h| Hint {
            said_in: h.2.clone(),
        })
        .collect();
    Ok(Material {
        body: s.body.to_owned(),
        words: p.said.as_ref().map(|s| s.words.clone()).unwrap_or_default(),
        before: jev::clip(&message.before, 1500),
        message: around(&message.text, s.words.unwrap_or_default(), 2000),
        replaces: p.replaces.map(|r| r.1),
        known: known
            .into_iter()
            .map(|(_, number, active, later, body)| jev::Known {
                number,
                active,
                later,
                body,
            })
            .collect(),
        earlier: earlier
            .into_iter()
            .map(|(body, words, ended)| jev::Earlier {
                body,
                words,
                ended: Some(ended),
            })
            .collect(),
        hints: hints
            .into_iter()
            .map(|(body, words, _)| jev::Earlier {
                body,
                words,
                ended: None,
            })
            .collect(),
        streams: streams
            .into_iter()
            .map(|(_, number, name, purpose)| jev::Stream {
                number,
                name,
                purpose,
            })
            .collect(),
        features: features
            .into_iter()
            .map(|(_, number, own, title, summary)| jev::Feature {
                number,
                own,
                title,
                summary,
            })
            .collect(),
    })
}

/// How this person's scored submissions in this project ended, newest first.
/// One noted by itself and left alone, or overtaken, says nothing.
async fn past(tx: &mut Tx<'_>, project: Uuid, login: &str) -> sqlx::Result<Vec<Past>> {
    let rows = sqlx::query_as::<_, (f64, f64, bool, String, bool)>(
        "SELECT score,lasting,relation='replaces',ended,ended_by=login FROM decision_submissions
         WHERE project_id=$1 AND login=$2 AND model=$3 AND ended IS NOT NULL
           AND ended NOT IN ('noted','overtaken') ORDER BY ended_at DESC,created_at DESC LIMIT 500",
    )
    .bind(project)
    .bind(login)
    .bind(jev::MODEL)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(score, lasting, replaces, ended, own)| Past {
            score,
            lasting,
            replaces,
            end: match ended.as_str() {
                "accepted" | "moved" if own => End::Kept,
                "refused" | "undone" => End::Unwanted,
                _ => End::Other,
            },
        })
        .collect())
}

/// Write the submission and what it became; None when it was kept as a hint.
/// The caller adds the receipt and commits.
pub(crate) async fn settle(
    tx: &mut Tx<'_>,
    s: &Submission<'_>,
    p: Prepared,
) -> Result<Option<Settled>, crate::ApiError> {
    let admin = api::decision_admin(tx, s.project, s.login).await?;
    let on_record = |number: i32| p.known.iter().find(|k| k.1 == number).copied();
    // Every decision it replaces: the one the shell named, then Jev's.
    let mut replaces: Vec<Numbered> = p.replaces.into_iter().collect();
    let mut same = p.already.map(|a| a.0);
    let (mut score, mut stream, mut later) = (None, None, false);
    let mut features: Vec<Uuid> = Vec::new();
    let mut outcome = Outcome::Ask;
    // Rewording cannot approve or clear an earlier request for review,
    // even if Jev is now unavailable or no longer sees that original.
    let previous: Option<Value> = match p.rewords {
        Some(old) if same.is_none() => {
            sqlx::query_scalar("SELECT decision_review($1)")
                .bind(old)
                .fetch_one(&mut **tx)
                .await?
        }
        _ => None,
    };
    if let Ok(j) = &p.judged {
        for number in j.replaced() {
            if !replaces.iter().any(|r| r.1 == number) {
                replaces.extend(on_record(number));
            }
        }
        // A possible conflict with one decision wins over a repeat of
        // another. Keep the whole proposal for a person to reconcile.
        let review = previous.is_some() || j.needs_review();
        if !review
            && replaces.is_empty()
            && let Some((number, sure)) = j.same()
            && sure >= SAME
        {
            same = on_record(number).map(|k| k.0);
        }
        // Sure of all of it: a lasting decision, in their sense, and each
        // decision on record replaced or left standing as filed.
        let numbers: Vec<i32> = replaces.iter().map(|r| r.1).collect();
        let sure = rule::sure(j.lasting, j.faithful, &j.relations(&numbers));
        score = Some(sure);
        later = j.later();
        stream = j
            .stream()
            .and_then(|n| p.streams.iter().find(|s| s.1 == n))
            .map(|s| s.0);
        let governs = j.features();
        features = p
            .features
            .iter()
            .filter(|f| governs.contains(&f.1))
            .map(|f| f.0)
            .collect();
        if !review {
            let past = past(tx, s.project, s.login).await?;
            outcome = rule::outcome(sure, j.lasting, !replaces.is_empty(), &past);
        }
        if outcome == Outcome::Hint {
            // Said again in another message, it counts.
            let said_in = p.said.as_ref().map(|s| &s.source);
            let repeat = j
                .repeats()
                .and_then(|i| p.hints.get(i))
                .is_some_and(|h| h.said_in.as_ref() != said_in);
            if repeat || p.rewords.is_some() || (later && !replaces.is_empty()) {
                outcome = Outcome::Ask;
            }
        }
    }
    if outcome == Outcome::Note && !admin {
        outcome = Outcome::Ask;
    }

    let still: bool = sqlx::query_scalar(
        "SELECT $1::uuid IS NOT NULL AND EXISTS(SELECT FROM decisions WHERE id=$1 AND status IN ('active','proposed'))",
    )
    .bind(same)
    .fetch_one(&mut **tx)
    .await?;
    let same = same.filter(|_| still);
    let target = replaces.first().map(|r| r.0);
    if let Some(on) = p.rewords.filter(|r| same != Some(*r)) {
        sqlx::query(
            "UPDATE decisions SET status='obsolete' WHERE id=$1 AND status='proposed' RETURNING id",
        )
        .bind(on)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| conflict("This proposal is no longer pending."))?;
        end(tx, on, "reworded", s.login).await?;
    }
    let recorded = match (same, outcome) {
        (None, Outcome::Note | Outcome::Ask) => {
            Some(api::propose(tx, s.project, s.login, s.body, target).await?)
        }
        _ => None,
    };
    if let Some(id) = recorded {
        let others: Vec<Uuid> = replaces.iter().skip(1).map(|r| r.0).collect();
        sqlx::query(
            "WITH filed AS (UPDATE decisions SET stream_id=$2,later=$3 WHERE id=$1),
             linked AS (INSERT INTO decision_links(decision_id,feature_id) SELECT $1,unnest($4::uuid[]))
             INSERT INTO decision_retires(decision_id,retires) SELECT $1,unnest($5::uuid[])",
        )
        .bind(id)
        .bind(stream)
        .bind(later)
        .bind(&features)
        .bind(&others)
        .execute(&mut **tx)
        .await?;
    }
    let judged = p.judged.as_ref();
    sqlx::query(
        "INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,decision_id,relation,
            refers_to,stream_id,model,lasting,score,answers,unjudged,outcome)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
    )
    .bind(s.project)
    .bind(s.login)
    .bind(s.run)
    .bind(s.body)
    .bind(p.said.as_ref().map(|s| &s.words))
    .bind(p.said.as_ref().map(|s| &s.source))
    .bind(recorded)
    .bind(match (same, target) {
        (Some(_), _) => "same",
        (None, Some(_)) => "replaces",
        _ => "new",
    })
    .bind(same.or(target))
    .bind(stream)
    .bind(judged.ok().map(|_| jev::MODEL))
    .bind(judged.ok().map(|j| j.lasting))
    .bind(score)
    .bind(keep_review(judged.ok().map(Judged::record), previous).map(Db))
    .bind(judged.err().filter(|_| p.already.is_none()).map(|e| e.key()))
    .bind(match (same, outcome) {
        (Some(_), _) => "same",
        (None, Outcome::Note) => "noted",
        (None, Outcome::Ask) => "asked",
        (None, Outcome::Hint) => "hint",
    })
    .execute(&mut **tx)
    .await?;
    if let (Some(id), Some(old)) = (recorded, p.rewords) {
        keep_filing(tx, id, old, p.judged.is_ok()).await?;
    }
    // Apply the same guard as manual publication, under the project lock.
    // A reword can inherit a different Later mark from the one Jev chose.
    // If the final filing would retire a rule still in force, keep it pending.
    if let Some(id) = recorded
        && outcome == Outcome::Note
        && sqlx::query(
            "UPDATE decision_submissions SET outcome='asked'
             WHERE decision_id=$1 AND decision_review($1) IS NOT NULL",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?
        .rows_affected()
            != 0
    {
        outcome = Outcome::Ask;
    }
    let Some(decision) = same.or(recorded) else {
        return Ok(None);
    };
    let action = match (same, outcome) {
        (Some(_), _) => "same",
        (None, Outcome::Note) => {
            api::publish(tx, s.project, decision, s.login, Published::Noted).await?;
            "noted"
        }
        _ if admin => "asked",
        _ => "proposed",
    };
    let (later, needs_review, replaced) = sqlx::query_as(
        "SELECT later,status='proposed' AND decision_review(d.id) IS NOT NULL,
                ARRAY(SELECT n.number FROM decision_replaces r JOIN decision_numbers n ON n.decision_id=r.replaces
            WHERE r.decision_id=d.id ORDER BY n.number) FROM decisions d WHERE id=$1",
    )
    .bind(decision)
    .fetch_one(&mut **tx)
    .await?;
    Ok(Some(Settled {
        decision,
        action,
        replaced,
        later,
        needs_review,
    }))
}

/// Keep all the decisions that still need a person's attention. Rewording
/// cannot downgrade an unresolved conflict, even if Jev reclassifies it.
/// The Later guard is calculated from the actual filing on every read.
fn keep_review(mut answers: Option<Value>, previous: Option<Value>) -> Option<Value> {
    if let Some(Value::Array(old)) = previous {
        let current = answers.get_or_insert_with(|| json!({"review": []}));
        let review = current["review"].as_array_mut().expect("Jev review list");
        for item in old.into_iter().filter(|item| item["relation"] != "later") {
            match review.iter_mut().find(|r| r["number"] == item["number"]) {
                Some(r) if item["relation"] == "conflicts" => *r = item,
                Some(_) => (),
                None => review.push(item),
            }
        }
    }
    answers
}

#[test]
fn rewording_cannot_clear_a_review() {
    let old = json!([{"number":5,"relation":"exception"},{"number":6,"relation":"refines"}]);
    assert_eq!(keep_review(None, None), None);
    assert_eq!(keep_review(None, Some(old.clone())).unwrap()["review"], old);
    let new = json!({"review":[{"number":6,"relation":"conflicts"}],"lasting":1.0});
    let kept = keep_review(Some(new), Some(old)).unwrap();
    assert_eq!(
        kept["review"],
        json!([{"number":6,"relation":"conflicts"},{"number":5,"relation":"exception"}])
    );
    assert_eq!(kept["lasting"], 1.0);
    for relation in ["refines", "exception"] {
        let fresh = json!({"review":[{"number":6,"relation":relation}]});
        let again = keep_review(Some(fresh), Some(kept["review"].clone())).unwrap();
        assert_eq!(again["review"], kept["review"]);
    }
}

#[test]
fn timing_reviews_follow_the_current_filing() {
    let timing = json!({"number":5,"relation":"later"});
    let old = json!([timing]);
    assert_eq!(keep_review(None, Some(old)).unwrap()["review"], json!([]));
    let conflict = json!({"number":5,"relation":"conflicts"});
    let mixed = json!([timing, conflict, {"number":6,"relation":"later"}]);
    assert_eq!(
        keep_review(None, Some(mixed)).unwrap()["review"],
        json!([conflict])
    );
}

/// Other words for one that waits: what the person changed in its filing
/// stays, and all of it when there is no answer to file the new one by.
async fn keep_filing(tx: &mut Tx<'_>, id: Uuid, old: Uuid, judged: bool) -> sqlx::Result<()> {
    let keep: bool = sqlx::query_scalar(
        "UPDATE decisions d SET stream_id=o.stream_id,later=o.later FROM decisions o
            JOIN decision_submissions s ON s.decision_id=o.id
         WHERE d.id=$1 AND o.id=$2 AND (s.refiled OR NOT $3) RETURNING true",
    )
    .bind(id)
    .bind(old)
    .bind(judged)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false);
    if !keep {
        return Ok(());
    }
    sqlx::query(
        "WITH gone AS (DELETE FROM decision_links WHERE decision_id=$1 AND feature_id NOT IN
                (SELECT feature_id FROM decision_links WHERE decision_id=$2)),
         links AS (INSERT INTO decision_links SELECT $1,feature_id,linked FROM decision_links WHERE decision_id=$2
                ON CONFLICT (decision_id,feature_id) DO UPDATE SET linked=excluded.linked),
         retires AS (INSERT INTO decision_retires SELECT $1,r.retires FROM decision_retires r JOIN decisions d ON d.id=$1
                WHERE NOT $3 AND r.decision_id=$2 AND r.retires IS DISTINCT FROM d.supersedes ON CONFLICT DO NOTHING)
         UPDATE decision_submissions s SET stream_id=d.stream_id,refiled=o.refiled
         FROM decisions d,decision_submissions o WHERE d.id=$1 AND s.decision_id=$1 AND o.decision_id=$2",
    )
    .bind(id)
    .bind(old)
    .bind(judged)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// How submissions end.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Published {
    /// A person's own act.
    Accepted,
    /// Noted without asking.
    Noted,
}

/// What publishing a decision changed elsewhere, to put back on Undo.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Replaced {
    /// Every decision it replaced.
    pub retired: Vec<Uuid>,
    /// Their links, each a feature and the decision.
    pub links: Vec<(Uuid, Uuid)>,
    /// Proposals to replace one of them, set aside.
    pub proposals: Vec<Uuid>,
    /// Review proposals already waiting when the change landed. Restore
    /// exactly the targets each named, even after a many-to-one replacement.
    pub guarded: Vec<(Uuid, Uuid, bool)>,
    /// As noted before one could replace several: features linked to the one
    /// it replaced.
    #[serde(skip_serializing)]
    features: Vec<Uuid>,
}

/// Take links between features and decisions off the plan and add others.
/// Each feature that changed and the plan get a new revision, so an editor
/// that is open on them notices.
pub(crate) async fn relink(
    tx: &mut Tx<'_>,
    project: Uuid,
    off: &[(Uuid, Uuid)],
    on: &[(Uuid, Uuid)],
) -> sqlx::Result<()> {
    let split = |links: &[(Uuid, Uuid)]| links.iter().copied().unzip::<_, _, Vec<_>, Vec<_>>();
    let ((off, from), (on, to)) = (split(off), split(on));
    sqlx::query(
        "WITH removed AS (
            DELETE FROM feature_decisions fd USING unnest($2::uuid[],$3::uuid[]) l(feature,decision)
            WHERE fd.feature_id=l.feature AND fd.decision_id=l.decision RETURNING fd.feature_id
         ), added AS (
            INSERT INTO feature_decisions(feature_id,decision_id)
            SELECT f.id,l.decision FROM unnest($4::uuid[],$5::uuid[]) l(feature,decision)
            JOIN features f ON f.id=l.feature AND f.project_id=$1
            ON CONFLICT DO NOTHING RETURNING feature_id
         ), changed AS (
            UPDATE features SET revision=revision+1,updated_at=now()
            WHERE id IN (SELECT feature_id FROM removed UNION SELECT feature_id FROM added) RETURNING id
         )
         UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1 AND EXISTS(SELECT FROM changed)",
    )
    .bind(project)
    .bind(off)
    .bind(from)
    .bind(on)
    .bind(to)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn end(tx: &mut Tx<'_>, decision: Uuid, ended: &str, login: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE decision_submissions SET ended=$2,ended_by=$3,ended_at=clock_timestamp() WHERE decision_id=$1",
    )
    .bind(decision)
    .bind(ended)
    .bind(login)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// `api::publish` made `id` active: close its submission, if a shell
/// submitted it, and those of the proposals it overtook.
pub(crate) async fn published(
    tx: &mut Tx<'_>,
    id: Uuid,
    login: &str,
    how: Published,
    change: &Replaced,
) -> Api<()> {
    sqlx::query(
        "UPDATE decision_submissions s SET undo=$4,ended_by=$3,ended_at=clock_timestamp(),
            ended=CASE WHEN $2 THEN 'noted' WHEN s.refiled THEN 'moved' ELSE 'accepted' END
         WHERE s.decision_id=$1",
    )
    .bind(id)
    .bind(how == Published::Noted)
    .bind(login)
    .bind(Db(change))
    .execute(&mut **tx)
    .await?;
    for other in &change.proposals {
        end(tx, *other, "overtaken", login).await?;
    }
    Ok(())
}

type Actor = Extension<Operator>;

/// The project of decision `id`, locked, for its admin only.
async fn administer(tx: &mut Tx<'_>, id: Uuid, login: &str) -> Api<Uuid> {
    let (project, admin) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT p.id,m.role='admin' FROM projects p JOIN members m ON m.project_id=p.id
         JOIN decisions d ON d.project_id=p.id
         WHERE d.id=$1 AND m.login=$2 FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(id)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?;
    if !admin {
        return Err(denied());
    }
    crate::teammates::acting(tx, login, None).await?;
    Ok(project)
}

/// Turn down a decision a shell submitted.
async fn dismiss(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let mut tx = app.db.begin().await?;
    administer(&mut tx, id, &login).await?;
    sqlx::query(
        "UPDATE decisions d SET status='obsolete' FROM decision_submissions s
         WHERE d.id=$1 AND s.decision_id=d.id AND d.status='proposed' RETURNING d.id",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict("This proposal is no longer pending."))?;
    end(&mut tx, id, "refused", &login).await?;
    api::decision_receipt(&app, tx, id).await
}

/// Undo a decision that was noted without asking. Everything it replaced is
/// in force again, with its links and the proposals it set aside, and its own
/// links are gone.
async fn undo(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let project = administer(&mut tx, id, &login).await?;
    let (parent, before) = sqlx::query_as::<_, (Option<Uuid>, Option<Db<Replaced>>)>(
        "UPDATE decisions d SET status='obsolete' FROM decision_submissions s
         WHERE d.id=$1 AND s.decision_id=d.id AND s.outcome='noted' AND d.status='active'
         RETURNING d.supersedes,s.undo",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict("This decision can no longer be undone."))?;
    let mut before = before.map(|b| b.0).unwrap_or_default();
    if let Some(parent) = parent
        && before.retired.is_empty()
    {
        before.retired.push(parent);
        before.links = before.features.iter().map(|f| (*f, parent)).collect();
    }
    sqlx::query("UPDATE decisions SET status='active' WHERE id=ANY($1) AND status='superseded'")
        .bind(&before.retired)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "WITH back AS (UPDATE decisions SET status='proposed'
            WHERE id=ANY($1) AND status='obsolete' RETURNING id)
         UPDATE decision_submissions SET ended=NULL,ended_at=NULL,ended_by=NULL
         WHERE decision_id IN (SELECT id FROM back) AND ended='overtaken'",
    )
    .bind(&before.proposals)
    .execute(&mut *tx)
    .await?;
    // A pre-existing exception to A did not also apply to B just because
    // the decision being undone merged A and B. Only restore changed edges.
    for &(proposal, original, primary) in &before.guarded {
        if primary {
            sqlx::query("UPDATE decisions SET supersedes=$2 WHERE id=$1 AND status='proposed' AND supersedes=$3")
                .bind(proposal).bind(original).bind(id).execute(&mut *tx).await?;
        } else {
            sqlx::query("WITH gone AS (
                    DELETE FROM decision_retires r USING decisions d
                    WHERE d.id=$1 AND d.status='proposed' AND r.decision_id=d.id AND r.retires=$3
                ) INSERT INTO decision_retires(decision_id,retires)
                    SELECT id,$2 FROM decisions WHERE id=$1 AND status='proposed' ON CONFLICT DO NOTHING")
                .bind(proposal).bind(original).bind(id).execute(&mut *tx).await?;
        }
    }
    // Proposals to replace this one now replace what it replaced, or nothing.
    sqlx::query(
        "WITH heirs AS (UPDATE decisions SET supersedes=$2 WHERE supersedes=$1 AND status='proposed' RETURNING id),
         beside AS (DELETE FROM decision_retires r USING decisions d
            WHERE r.retires=$1 AND d.id=r.decision_id AND d.status='proposed' RETURNING r.decision_id)
         INSERT INTO decision_retires(decision_id,retires)
         SELECT id,old FROM heirs,unnest($3::uuid[]) old WHERE old IS DISTINCT FROM $2
         UNION SELECT decision_id,old FROM beside,unnest($3::uuid[]) old
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(parent)
    .bind(&before.retired)
    .execute(&mut *tx)
    .await?;
    let links = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT feature_id,decision_id FROM feature_decisions WHERE decision_id=$1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    relink(&mut tx, project, &links, &before.links).await?;
    end(&mut tx, id, "undone", &login).await?;
    api::decision_receipt(&app, tx, id).await
}

/// How a decision is filed. What is left out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filing {
    /// Null for no stream.
    #[serde(default, deserialize_with = "given")]
    stream_id: Option<Option<Uuid>>,
    /// Every feature it is linked to.
    features: Option<Vec<Uuid>>,
    later: Option<bool>,
}

/// Null is an answer; only a field that is not there is none.
fn given<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<Uuid>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// Change a decision's stream, its feature links or its later mark.
async fn file(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(to): Json<Filing>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let project = administer(&mut tx, id, &login).await?;
    let known: bool = sqlx::query_scalar(
        "SELECT ($2::uuid IS NULL OR EXISTS(SELECT FROM streams WHERE id=$2 AND project_id=$1))
            AND NOT EXISTS(SELECT FROM unnest($3::uuid[]) l(id) WHERE NOT EXISTS(
                SELECT FROM features f WHERE f.id=l.id AND f.project_id=$1))",
    )
    .bind(project)
    .bind(to.stream_id.flatten())
    .bind(&to.features)
    .fetch_one(&mut *tx)
    .await?;
    if !known {
        return Err(missing());
    }
    let (active, stream, later, linked) =
        sqlx::query_as::<_, (bool, Option<Uuid>, bool, Vec<Uuid>)>(
            "SELECT status='active',stream_id,later,ARRAY(SELECT feature_id FROM decision_features(d.id))
             FROM decisions d WHERE id=$1 AND status IN ('active','proposed')",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("This decision is no longer active."))?;
    let (new_stream, new_later) = (to.stream_id.unwrap_or(stream), to.later.unwrap_or(later));
    let links = to.features.unwrap_or_else(|| linked.clone());
    let less = |all: &[Uuid], without: &[Uuid]| -> Vec<(Uuid, Uuid)> {
        all.iter()
            .filter(|f| !without.contains(f))
            .map(|f| (*f, id))
            .collect()
    };
    let (off, on) = (less(&linked, &links), less(&links, &linked));
    sqlx::query(
        "UPDATE decisions SET stream_id=$2,later=$3,
            later_changed=CASE WHEN later<>$3 AND status='active' THEN clock_timestamp() ELSE later_changed END
         WHERE id=$1",
    )
    .bind(id)
    .bind(new_stream)
    .bind(new_later)
    .execute(&mut *tx)
    .await?;
    if active {
        relink(&mut tx, project, &off, &on).await?;
    } else {
        for (links, linked) in [(&off, false), (&on, true)] {
            sqlx::query(
                "INSERT INTO decision_links(decision_id,feature_id,linked) SELECT DISTINCT $1::uuid,f,$3 FROM unnest($2::uuid[]) f
                 ON CONFLICT (decision_id,feature_id) DO UPDATE SET linked=excluded.linked",
            )
            .bind(id)
            .bind(links.iter().map(|l| l.0).collect::<Vec<_>>())
            .bind(linked)
            .execute(&mut *tx)
            .await?;
        }
    }
    // Filing one that is in force keeps it: the person saw it and filed it.
    if (new_stream, new_later) != (stream, later) || !off.is_empty() || !on.is_empty() {
        sqlx::query("UPDATE decision_submissions SET refiled=true WHERE decision_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE decision_submissions SET ended='moved',ended_by=$2,ended_at=clock_timestamp()
             WHERE decision_id=$1 AND ended IN ('accepted','noted')",
        )
        .bind(id)
        .bind(&login)
        .execute(&mut *tx)
        .await?;
    }
    api::decision_receipt(&app, tx, id).await
}

/// For Check in: what waits for this person's tap.
pub(crate) async fn waiting_on(db: &PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('id',w.id,'project_id',w.project_id,'project_name',p.name,
            'number',n.number,'title',decision_title(d.body),'created_at',w.created_at,
            'run_id',r.id,'conversation_id',r.conversation_id,'decision',decision_submission_item(w.id,w.login))
         FROM waiting_decisions w JOIN decisions d ON d.id=w.id JOIN decision_numbers n ON n.decision_id=w.id
         JOIN projects p ON p.id=w.project_id LEFT JOIN runs r ON r.id=w.run_id
         WHERE w.login=$1 ORDER BY w.created_at DESC LIMIT 100",
    )
    .bind(login)
    .fetch_all(db)
    .await
}

/// What this person's shells submitted here, in three numbers, with the
/// decisions they undid.
async fn record(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    let counts: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('noted',count(*) FILTER (WHERE outcome='noted'),
            'submitted',count(*) FILTER (WHERE outcome IN ('noted','asked')),
            'undone',count(*) FILTER (WHERE ended='undone'),
            'by_hand',(SELECT count(*) FROM decisions d WHERE d.project_id=$1 AND d.author=$2
                AND NOT EXISTS(SELECT FROM decision_submissions x WHERE x.decision_id=d.id)
                AND NOT EXISTS(SELECT FROM legacy_items l WHERE l.kind='decision' AND l.id=d.id)
                AND d.created_at>=min(s.created_at)),
            'undone_decisions',coalesce((SELECT jsonb_agg(jsonb_build_object('id',d.id,'number',n.number,
                    'title',decision_title(d.body),'body',d.body,'undone_at',u.ended_at) ORDER BY u.ended_at DESC)
                FROM decision_submissions u JOIN decisions d ON d.id=u.decision_id
                JOIN decision_numbers n ON n.decision_id=d.id
                WHERE u.project_id=$1 AND u.ended='undone'),'[]'::jsonb))
         FROM members m LEFT JOIN decision_submissions s ON s.project_id=m.project_id AND s.login=m.login
         WHERE m.project_id=$1 AND m.login=$2 GROUP BY m.project_id",
    )
    .bind(project)
    .bind(&login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(missing)?;
    Ok(Json(counts))
}

// ---------------------------------------------------------------------------
// The server's setting.

async fn enabled(db: &PgPool) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT jev FROM decision_settings")
        .fetch_one(db)
        .await
}

async fn settings(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let key: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(check_status='rejected',false) FROM vault_entries
         WHERE kind=$1 AND project_id IS NULL AND sealed IS NOT NULL",
    )
    .bind(jev::KIND)
    .fetch_optional(&app.db)
    .await?;
    let key = match key {
        None => "missing",
        Some(true) => "rejected",
        Some(false) => "present",
    };
    let page = crate::vault::key_pages::key_page(jev::KIND);
    Ok(Json(
        json!({"jev": enabled(&app.db).await?, "key": key, "key_page": page}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setting {
    jev: bool,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(choice): Json<Setting>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    sqlx::query("UPDATE decision_settings SET jev=$1")
        .bind(choice.jev)
        .execute(&app.db)
        .await?;
    settings(State(app), Extension(Operator(login))).await
}
