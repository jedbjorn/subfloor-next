//! The pass on a long record: a decision of more than one line or 280
//! characters. It is in force as it is. The writer model writes what it
//! rules as short standalone lines, Jev checks them against the record, and
//! the lines take its place through the store. A failure leaves the record
//! as it is, in force, and it rests until its owner asks again or edits it.
use super::{
    lines, packets,
    store::{self, Entry, Judged},
    worker::{Job, Stop, ask, ask_all, note, place_of, write},
};
use crate::App;
use serde_json::Value;

/// Where the record's lines will hold, and whether Jev is asked if a line is
/// for the whole project: only for a record without a stream that is on no
/// card of one.
async fn place(app: &App, e: &Entry) -> sqlx::Result<(String, bool)> {
    let on_card: Option<uuid::Uuid> = sqlx::query_scalar(
        "SELECT f.stream_id FROM feature_decisions l JOIN features f ON f.id=l.feature_id
         JOIN feature_numbers n ON n.feature_id=f.id
         WHERE l.decision_id=$1 AND f.stream_id IS NOT NULL ORDER BY n.number LIMIT 1",
    )
    .bind(e.id)
    .fetch_optional(&app.db)
    .await?;
    let there = Entry {
        stream_id: e.stream_id.or(on_card),
        ..e.clone()
    };
    let (place, _) = place_of(&app.db, &there, false).await?;
    Ok((place, there.stream_id.is_none()))
}

/// Distil one long record. Never more than two writer calls and two checks.
pub(super) async fn pass(app: &App, job: &Job, e: &Entry, told: &mut Judged) -> Result<(), Stop> {
    let db = &app.db;
    if e.body.len() > packets::RECORD {
        return Err(Stop("too_long"));
    }
    let (place, ask_project) = place(app, e).await?;
    let date: String = sqlx::query_scalar(
        "SELECT to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD') FROM decisions WHERE id=$1",
    )
    .bind(e.id)
    .fetch_one(db)
    .await?;
    let mut again: Option<(Vec<String>, Vec<String>)> = None;
    for attempt in 1..=2 {
        let first = again
            .as_ref()
            .map(|(lines, failed)| (lines.as_slice(), failed.as_slice()));
        let prompt = packets::writer_record(&place, &e.body, &date, first);
        let written =
            packets::written_lines(&write(app, told, &e.owner, prompt).await?).map_err(Stop)?;
        // Each line alone against the record, and the set once.
        let mut packets: Vec<Value> = written
            .iter()
            .map(|line| packets::request_6a(&place, &e.body, line, ask_project))
            .collect();
        packets.push(packets::request_6b(&place, &e.body, &written));
        let answers = ask_all(told, &packets).await?;
        let mut failed = Vec::new();
        for (n, scores) in answers.iter().enumerate() {
            note(told, 6, attempt, scores, |_| None);
            let line = (n < written.len()).then_some(n + 1);
            failed.extend(
                lines::failed(scores)
                    .iter()
                    .map(|question| packets::failed_line(question, line)),
            );
        }
        if failed.is_empty() {
            let made: Vec<store::Line> = written
                .iter()
                .zip(&answers)
                .map(|(body, scores)| store::Line {
                    body,
                    impact: scores.get("impact").copied(),
                    project: scores
                        .get("project")
                        .is_some_and(|p| lines::whole_project(*p)),
                })
                .collect();
            let done = store::distilled(app, &job.pass(), e.seen(), &made).await?;
            // The record changed while the pass ran: its owner's edit stands.
            return done.map(drop).ok_or(Stop("changed"));
        }
        again = Some((written, failed));
    }
    Err(Stop("failed_twice"))
}

/// A pass left the record as it is: it rests, with the reason. From now on
/// it counts as one entry of its list, so it is asked how much it matters,
/// as a hand edit is. Not where a model could not be reached just now.
pub(super) async fn rest(app: &App, job: &Job, e: &Entry, reason: &'static str, told: &mut Judged) {
    match store::left_as_is(app, &job.pass(), e.seen(), reason).await {
        Ok(Some(())) => {}
        Ok(None) => return,
        Err(refused) => return eprintln!("A long record could not be put to rest: {}", refused.1),
    }
    if matches!(
        reason,
        "limited" | "timeout" | "unavailable" | "writer_unavailable" | "rejected" | "no_key"
    ) {
        return;
    }
    let Ok((place, _)) = place_of(&app.db, e, false).await else {
        return;
    };
    let subject = packets::Subject {
        kind: e.kind.clone(),
        place,
        made_on: String::new(),
        line: packets::middle(&e.body, packets::RECORD_ENTRY, &mut false),
        context: packets::context(&Default::default()),
    };
    let Ok(scores) = ask(
        told,
        1,
        1,
        &packets::request_1(&subject, packets::Ask::Impact),
    )
    .await
    else {
        return;
    };
    if let Err(e) = store::scored(&app.db, e.id, scores["impact"]).await {
        eprintln!("A long record's score could not be saved: {e}");
    }
}
