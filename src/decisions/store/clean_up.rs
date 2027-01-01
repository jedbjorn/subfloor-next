//! A clean-up of one list of decisions with the planner: a person's decisions
//! in one stream, or those for the whole project. The New chat screen offers
//! it past [`FULL`] decisions. What comes out of it is written in one call:
//! all of it or nothing, each change as the person's own edit, without a pass.
use super::*;
use crate::decisions::worker::{self, List};
use std::collections::BTreeMap;

/// More decisions than this in one list and a clean-up is offered.
const FULL: i64 = 12;

/// How many decisions in force each list of $1 in the project $2 holds: one
/// stream's own, or with no stream the whole project's. A long record that
/// waits for its pass takes no place yet.
const HELD: &str = "SELECT d.stream_id,count(*) AS held FROM decisions d
    WHERE coalesce(d.accepted_by,d.author)=$1 AND d.project_id=$2 AND d.status='active'
      AND d.distil IS DISTINCT FROM 'waits' GROUP BY d.stream_id";

/// This person's fullest list past the line, as the New chat card names it:
/// its stream, or none for the whole project, and the number. On a tie the
/// whole project goes first, then the stream with the lower number.
pub(crate) async fn fullest(db: &PgPool, login: &str, project: Option<Uuid>) -> sqlx::Result<Option<Value>> {
    sqlx::query_scalar(&format!(
        "SELECT jsonb_build_object('stream',stream_reference(l.stream_id),'count',l.held)
         FROM ({HELD}) l LEFT JOIN stream_numbers n ON n.stream_id=l.stream_id
         WHERE l.held>$3 ORDER BY l.held DESC,n.number NULLS FIRST LIMIT 1"
    ))
    .bind(login)
    .bind(project)
    .bind(FULL)
    .fetch_optional(db)
    .await
}

/// What becomes of the decisions a change names.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Act {
    Reword,
    Combine,
    Retire,
    Preference,
    Move,
    LiftMark,
}

impl Act {
    /// The action on its receipt.
    fn receipt(self) -> &'static str {
        match self {
            Act::Reword => "reworded",
            Act::Combine => "combined",
            Act::Retire => "retired",
            Act::Preference => "preference",
            Act::Move => "moved",
            Act::LiftMark => "mark_lifted",
        }
    }
}

pub(crate) struct Change {
    pub act: Act,
    /// Each decision by its number, with the revision that was read.
    pub entries: Vec<(i32, i32)>,
    /// The new line.
    pub body: Option<String>,
    /// Where a decision moves: a stream by its number, or the whole project.
    pub stream: Option<i32>,
    /// A preference for all of the person's projects.
    pub global: bool,
}

pub(crate) struct CleanUp<'a> {
    pub project: Uuid,
    pub login: &'a str,
    pub role: &'a str,
    pub run: Uuid,
    /// The list: a stream by its number, or the whole project.
    pub stream: Option<i32>,
    pub changes: &'a [Change],
}

/// Refused, and why. All or nothing: nothing is written.
fn refused<T>(why: String) -> Api<T> {
    Err(bad(&format!("{why} Nothing is written.")))
}

/// A stream by its number, with the words that name it.
async fn place(tx: &mut Tx<'_>, project: Uuid, stream: Option<i32>) -> Api<(Option<Uuid>, String)> {
    let Some(number) = stream else {
        return Ok((None, "the whole project".into()));
    };
    let found: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT s.id,'Stream #'||n.number||' · '||s.name FROM streams s JOIN stream_numbers n ON n.stream_id=s.id
         WHERE s.project_id=$1 AND n.number=$2",
    )
    .bind(project)
    .bind(number)
    .fetch_optional(&mut **tx)
    .await?;
    match found {
        Some((id, name)) => Ok((Some(id), name)),
        None => refused(format!("No stream numbered {number} in this project.")),
    }
}

async fn held(tx: &mut Tx<'_>, c: &CleanUp<'_>, stream: Option<Uuid>) -> sqlx::Result<i64> {
    let held = sqlx::query_scalar(&format!(
        "SELECT held FROM ({HELD}) l WHERE stream_id IS NOT DISTINCT FROM $3"
    ))
    .bind(c.login)
    .bind(c.project)
    .bind(stream)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(held.unwrap_or(0))
}

impl Change {
    /// The new line, if it has one. Refused when the change is not one.
    fn line(&self) -> Api<Option<String>> {
        let one = self.entries.len() == 1;
        let why = match (self.act, &self.body) {
            _ if self.entries.is_empty() => "Name the decisions of each change.",
            (Act::Combine, _) if one => "Name two or more decisions to combine.",
            (Act::Combine | Act::Reword, None) => "Send the new line as body.",
            (Act::Retire, Some(_)) => "A retired decision takes no body.",
            (Act::Combine, _) | (_, None) => "",
            _ if !one => "A new line is for one decision.",
            _ => "",
        };
        if !why.is_empty() {
            return refused(why.into());
        }
        let Some(body) = &self.body else {
            return Ok(None);
        };
        let line = body.split_whitespace().collect::<Vec<_>>().join(" ");
        if !one_line(&line) {
            let start: String = line.chars().take(60).collect();
            return refused(format!(
                "“{start}…” has {} characters. A line has 1 to {MAX_CHARS}.",
                line.chars().count()
            ));
        }
        written(&line)?;
        Ok(Some(line))
    }
}

/// The decisions the changes name, by their numbers, locked: each of them
/// this person's, in this list, as it was read and free to change.
async fn named(
    tx: &mut Tx<'_>,
    c: &CleanUp<'_>,
    stream: Option<Uuid>,
    list: &str,
) -> Api<BTreeMap<i32, Entry>> {
    let mut numbers: Vec<i32> = Vec::new();
    for (number, _) in c.changes.iter().flat_map(|change| &change.entries) {
        if numbers.contains(number) {
            return refused(format!("Decision #{number} is in two places. Name it in one change."));
        }
        numbers.push(*number);
    }
    let (numbers, ids): (Vec<i32>, Vec<Uuid>) = sqlx::query_as::<_, (i32, Uuid)>(
        "SELECT number,decision_id FROM decision_numbers WHERE project_id=$1 AND number=ANY($2) ORDER BY number",
    )
    .bind(c.project)
    .bind(&numbers)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .unzip();
    let found: BTreeMap<_, _> = numbers.into_iter().zip(locked(tx, &ids).await?).collect();
    for change in c.changes {
        let text = change.body.is_some() || matches!(change.act, Act::Combine | Act::Preference);
        for (number, revision) in &change.entries {
            let why = match found.get(number) {
                Some(e) if e.owner == c.login => {
                    if !e.current || e.revision != *revision {
                        return Err(conflict(&format!(
                            "Decision #{number} changed since you read it. Nothing is written."
                        )));
                    } else if e.stream_id != stream {
                        format!("is not in the list you named, {list}.")
                    } else if e.distil.as_deref() == Some("waits") {
                        "is a long record that waits for its pass. It is not changed here.".into()
                    } else if e.long() && text {
                        "is a long record. It can be retired or moved, not reworded or combined.".into()
                    } else {
                        continue;
                    }
                }
                _ => "is not one of your person's.".into(),
            };
            return refused(format!("Decision #{number} {why}"));
        }
    }
    Ok(found)
}

/// One change as written, for its receipt.
struct Done {
    about: Entry,
    action: &'static str,
    /// What is in force for it now, or the one that was retired.
    entry: Uuid,
    others: Vec<Uuid>,
    detail: Value,
}

/// Write a clean-up. What the person said in the chat (`said`) is evidence
/// of everything it leaves in force. Returns what it did, for the planner.
pub(crate) async fn clean_up(app: &App, c: &CleanUp<'_>, said: &[Source]) -> Api<String> {
    if c.changes.is_empty() {
        return refused("Send the changes.".into());
    }
    let mut tx = app.db.begin().await?;
    crate::teammates::acting(&mut tx, c.login, Some(c.role)).await?;
    let (stream, list) = place(&mut tx, c.project, c.stream).await?;
    let found = named(&mut tx, c, stream, &list).await?;
    let before = held(&mut tx, c, stream).await?;
    let mut done = Vec::new();
    // What is in force in another list now: that list makes room for it.
    let mut elsewhere: Vec<Entry> = Vec::new();
    let mut says = String::new();
    for change in c.changes {
        let (act, body) = (change.act, change.line()?);
        if act == Act::Combine {
            let mut numbers: Vec<i32> = change.entries.iter().map(|(number, _)| *number).collect();
            numbers.sort();
            let all: Vec<Entry> = numbers.iter().rev().map(|number| found[number].clone()).collect();
            let (new, cards) = combine(&mut tx, &all, &body.unwrap_or_default()).await?;
            add_evidence(&mut tx, new, said).await?;
            let names: Vec<_> = numbers.iter().map(|number| format!("#{number}")).collect();
            says += &format!("- {} in place of {}\n", name(&mut tx, new).await?, names.join(", "));
            done.push(Done {
                about: all[0].clone(),
                action: act.receipt(),
                entry: new,
                others: all.iter().map(|e| e.id).collect(),
                detail: json!({"cards": cards}),
            });
            continue;
        }
        let (to, place) = match act {
            Act::Move => place(&mut tx, c.project, change.stream).await?,
            _ => (None, String::new()),
        };
        let edit = Edit {
            body,
            kind: (act == Act::Preference).then(|| "preference".into()),
            place: match act {
                Act::Move if to.is_some() => Some("stream".into()),
                Act::Preference if change.global => Some("global".into()),
                Act::Move | Act::Preference => Some("project".into()),
                _ => None,
            },
            stream: to,
            lift_mark: act == Act::LiftMark,
            ..Default::default()
        };
        for (number, _) in &change.entries {
            let e = &found[number];
            if act == Act::Retire {
                let cards = retire_by_hand(&mut tx, e).await?;
                says += &format!("- Decision #{number} retired\n");
                done.push(Done {
                    about: e.clone(),
                    action: act.receipt(),
                    entry: e.id,
                    others: Vec::new(),
                    detail: json!({"cards": cards}),
                });
                continue;
            }
            let mut detail = json!({"cards": links(&mut tx, e.id).await?});
            // Its own stream is no related one. Undo makes it that again.
            let related: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM decision_related WHERE decision_id=$1 AND stream_id=$2 AND removed_by IS NULL)",
            )
            .bind(e.id)
            .bind(to)
            .fetch_one(&mut *tx)
            .await?;
            let Some((now, _)) = apply(&mut tx, c.login, e, &edit).await? else {
                let why = if act == Act::Move { "is there already" } else { "has no mark" };
                return refused(format!("Decision #{number} {why}."));
            };
            add_evidence(&mut tx, now.id, said).await?;
            says += &match act {
                Act::Move => format!("- Decision #{number} moved to {place}"),
                Act::LiftMark => format!("- Decision #{number} applies again"),
                Act::Preference => format!("- Decision #{number} is a preference"),
                _ => format!("- Decision #{number} reworded"),
            };
            let new = now.id != e.id;
            if new && !now.preference() {
                says += &format!(", now {}", name(&mut tx, now.id).await?);
            }
            says += "\n";
            match act {
                Act::Move => {
                    detail["from"] = json!(e.stream_id);
                    detail["related"] = json!(related);
                    // Left out for the whole project.
                    if let Some(to) = to {
                        detail["stream"] = json!(to);
                    }
                }
                Act::LiftMark => detail["mark"] = json!(e.mark),
                _ => {}
            }
            done.push(Done {
                about: e.clone(),
                action: act.receipt(),
                entry: now.id,
                others: if new { vec![e.id] } else { Vec::new() },
                detail,
            });
            if matches!(act, Act::Move | Act::Preference) {
                elsewhere.push(now);
            }
        }
    }
    let after = held(&mut tx, c, stream).await?;
    let pass = Pass {
        conversation: sqlx::query_scalar("SELECT conversation_id FROM runs WHERE id=$1")
            .bind(c.run)
            .fetch_one(&mut *tx)
            .await?,
        clean_up: Some(Cleaned {
            id: Uuid::new_v4(),
            before,
            after,
        }),
        ..Default::default()
    };
    for d in done {
        show(&mut tx, &pass, &d.about, d.action, d.entry, &d.others, d.detail).await?;
    }
    tx.commit().await?;
    app.changed_in(What::project(c.project).on(About::Decisions));
    if let Some(preference) = elsewhere.iter().find(|e| e.preference()) {
        told(app, preference);
    }
    // It is written. Another list that is over the limit now makes room as
    // after a pass. Should that fail, the next pass on that list does it.
    let lists: Vec<List> = elsewhere.iter().map(List::of).collect();
    let keep: Vec<Uuid> = elsewhere.iter().map(|e| e.id).collect();
    let _ = worker::make_room(app, &pass, &lists, &keep).await;
    Ok(format!(
        "Cleaned up the decisions of {list}: {before} → {after}. In force now. The person sees each change under your reply, with Undo.\n{says}"
    ))
}

/// "Decision #N" of a new line.
async fn name(tx: &mut Tx<'_>, id: Uuid) -> sqlx::Result<String> {
    sqlx::query_scalar("SELECT 'Decision #'||number FROM decision_numbers WHERE decision_id=$1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await
}

/// Several decisions of one list, the newest first, become one line by the
/// person's hand. It has the evidence of all of them, every related stream,
/// the highest score, and a mark only where all of them have it. They read
/// "replaced by" it. Returns the line and the cards they were on.
async fn combine(tx: &mut Tx<'_>, entries: &[Entry], body: &str) -> Api<(Uuid, Vec<(Uuid, Uuid)>)> {
    let newest = &entries[0];
    let same = entries.iter().all(|e| e.mark == newest.mark);
    let sources = evidence_of(entries);
    let new = New {
        sources: &sources,
        impact: entries.iter().filter_map(|e| e.impact).reduce(f64::max),
        mark: newest.mark.as_deref().filter(|_| same),
        by_hand: true,
        ..New::like(newest, body)
    };
    let new = insert(tx, &new).await?;
    let ids: Vec<Uuid> = entries.iter().map(|e| e.id).collect();
    carry(tx, &ids, new, false).await?;
    let mut cards = Vec::new();
    for e in entries {
        unqueue(tx, e.id).await?;
        log_person(tx, e, "edited").await?;
        cards.extend(retire(tx, e, "edited", Some(new)).await?);
    }
    Ok((new, cards))
}
