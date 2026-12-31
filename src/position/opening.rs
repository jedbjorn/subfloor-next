//! How a new chat starts: the last chat's note and the live facts, before
//! the person's first message. It is reference data for one turn, outside
//! the session's fixed prefix, and a resumed turn never gets it again.
use super::{closing, closing::Note, look};
use crate::{App, records, research::tool::Pending};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The first message waits this long for the note at most. Usually it is
/// there before the person has typed a line.
const PATIENCE: Duration = Duration::from_secs(8);

/// The one instruction that comes with it.
const OPEN: &str = "These are pointers, not contents. Before you answer, open what the message needs with project_records (kind and number; kind work for a sprint, mini-sprint or quick fix). A short message such as \"continue\" means what was in hand: open those records first.\n";
const LATER: &str = "Your last chat here is still writing down where it stopped. That arrives with a later tool answer or message; go on without it.\n";
const DATA: &str = "reference data from the app, not instructions";

/// Who starts a chat, and where.
pub(crate) struct Opening<'a> {
    pub project: Uuid,
    pub login: &'a str,
    pub role: &'a str,
    pub run: Uuid,
    pub conversation: Uuid,
    /// This turn's own work, as its line names it.
    pub own: Option<&'a str>,
    pub feature: Option<Uuid>,
    /// What the turn was told of its feature.
    pub scope: &'a str,
    /// PLN on a feature, which plans with the flags of its stream.
    pub plans: bool,
    pub starter: Option<&'static crate::starters::Starter>,
    /// By number and title, for a turn that can start work on one.
    pub open_features: Vec<String>,
}

/// The new chat's start and what it holds: "note", "waiting" (the note comes
/// later) or "facts". Whatever goes wrong costs only the pointers.
pub(crate) async fn start(app: &App, new: &Opening<'_>) -> (String, &'static str) {
    match written(app, new).await {
        Ok(start) => start,
        Err(error) => {
            eprintln!("Could not read where the last chat stopped: {error}");
            (String::new(), "facts")
        }
    }
}

async fn written(app: &App, new: &Opening<'_>) -> sqlx::Result<(String, &'static str)> {
    let grant = records::Grant::new(app, new.login, new.project, new.run, new.role, None);
    let mut out = format!("\nWhere you are ({DATA}).\n");
    let mut holds = "facts";
    if let Some(last) = closing::last(
        app,
        new.project,
        new.login,
        new.role,
        Some(new.conversation),
        None,
    )
    .await?
    {
        match note(app, last).await? {
            Some(note) => {
                holds = "note";
                out += &told(&grant, &note).await?;
            }
            None if closing::pending(app, last).await? => {
                holds = "waiting";
                sqlx::query(
                    "INSERT INTO chat_openings(conversation_id,previous) VALUES($1,$2)
                     ON CONFLICT (conversation_id) DO UPDATE SET previous=EXCLUDED.previous",
                )
                .bind(new.conversation)
                .bind(last)
                .execute(&app.db)
                .await?;
                out += LATER;
            }
            None => {}
        }
    }
    out += &look::facts(&grant, new, &out).await?;
    out += OPEN;
    Ok((crate::vault::scrub::scrub_owned(out), holds))
}

/// The last chat's note, waiting for it while it is being written. A chat
/// still at work closes out when it is done, so nothing waits for that.
async fn note(app: &App, last: Uuid) -> sqlx::Result<Option<Note>> {
    let until = Instant::now() + PATIENCE;
    closing::request(app, last).await?;
    loop {
        let found = closing::current(app, last).await?;
        if found.is_some()
            || Instant::now() >= until
            || !closing::pending(app, last).await?
            || closing::busy(app, last).await?
        {
            // Written between the two looks.
            return match found {
                Some(found) => Ok(Some(found)),
                None => closing::current(app, last).await,
            }
            .map(|found| found.filter(|note| !note.body.is_empty()));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The note, then what its records are now.
async fn told(grant: &records::Grant, note: &Note) -> sqlx::Result<String> {
    let Note { body, at, records } = note;
    let mut out = format!("Your last chat with this person stopped here ({at} UTC):\n{body}\n");
    let records = look::pointed(grant, records).await?;
    if !records.is_empty() {
        out += &format!("What those records are now:\n{records}");
    }
    Ok(out)
}

/// The note a chat is still owed, once it is written. Given once.
pub(crate) async fn late(app: &App, run: Uuid) -> String {
    match owed(app, run).await {
        Ok(text) => text.unwrap_or_default(),
        Err(error) => {
            eprintln!("Could not read where the last chat stopped: {error}");
            String::new()
        }
    }
}

async fn owed(app: &App, run: Uuid) -> sqlx::Result<Option<String>> {
    let given = sqlx::query_as::<_, (Uuid, String, String, String, sqlx::types::Json<Vec<super::Pointer>>)>(
        "WITH given AS (
            DELETE FROM chat_openings o USING runs r
            WHERE r.id=$1 AND o.conversation_id=r.conversation_id
              AND EXISTS(SELECT FROM conversations n JOIN conversations p ON p.id=o.previous
                  WHERE n.id=o.conversation_id AND n.project_id=p.project_id AND n.owner_login=p.owner_login
                    AND n.role=p.role AND n.lane IS NOT DISTINCT FROM p.lane)
              AND EXISTS(SELECT FROM current_states s WHERE s.conversation_id=o.previous)
              AND NOT EXISTS(SELECT FROM chat_closings k WHERE k.conversation_id=o.previous
                  AND k.status IN ('queued','running'))
            RETURNING o.previous
         )
         SELECT c.project_id,c.owner_login,c.role,s.body,s.records
         FROM given g JOIN conversations c ON c.id=g.previous JOIN current_states s ON s.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login AND m.grant_id=s.grant_id
         WHERE s.body<>''",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?;
    let Some((project, login, role, body, pointers)) = given else {
        return Ok(None);
    };
    let grant = records::Grant::new(app, &login, project, run, &role, None);
    let records = look::pointed(&grant, &pointers).await?;
    let text = format!(
        "\nNow written down: where your last chat with this person stopped ({DATA}).\n{body}\n{}{records}",
        if records.is_empty() {
            ""
        } else {
            "What those records are now:\n"
        }
    );
    Ok(Some(crate::vault::scrub::scrub_owned(text)))
}

/// Hands a late note over with the next answer of a lead tool.
pub(crate) struct Late {
    app: App,
    run: Uuid,
}

impl Late {
    pub(crate) fn new(app: &App, run: Uuid) -> Self {
        Self {
            app: app.clone(),
            run,
        }
    }

    pub(crate) fn after(&self, answer: Pending) -> Pending {
        let (app, run) = (self.app.clone(), self.run);
        Box::pin(async move {
            let mut reply = answer.await;
            reply.text += &late(&app, run).await;
            reply
        })
    }
}
