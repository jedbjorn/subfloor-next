//! DEV or REV offers to take the work to the role it belongs to. Each role
//! judges one thing: is anything still to be decided? A bug, a tweak or a UI
//! change the request fully describes is DEV's. Something new, or a fix that
//! means choosing new behaviour, needs a spec first and goes to PLN. REV
//! hands on what it diagnosed: a clear fix to DEV, the rest to PLN.
//!
//! The role says so in one line and may end its reply with one
//! `subfloor-handoff` block. The host takes the block out and saves it on the
//! turn (`handoff_offers`); the chat shows it with one button. That opens a
//! new chat with an editable draft (`web/src/roleHandoff.ts`). Nothing is
//! sent and nothing starts: the earlier chat stays private until the person
//! sends the draft themselves.
//!
//! It is a nudge. A person who goes on in this chat has answered it, and the
//! next turn is told so.
use crate::{App, blocks, blocks::Block};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

const FENCE: &str = "subfloor-handoff";
/// The line the guidance shows as its example.
const EXAMPLE: &str = "The work in one line.";
/// The longest line, in characters.
const WHAT: usize = 200;
/// The longest notes, in bytes: they go into a draft a person reads.
const NOTES: usize = 8 * 1024;

#[derive(Deserialize)]
pub(crate) struct Offer {
    pub to: String,
    pub what: String,
    #[serde(default)]
    pub notes: String,
}

/// The roles a role may hand work to.
fn receivers(role: &str) -> &'static [&'static str] {
    match role {
        "DEV" => &["PLN"],
        "REV" => &["PLN", "DEV"],
        _ => &[],
    }
}

/// What a role that hands work on reads once, at the start of a session.
pub(crate) fn guidance(role: &str) -> String {
    let rule = match role {
        "DEV" => {
            "Whose work it is. Is anything still to be decided? If not, as with a bug, a tweak or a UI change the request fully describes, it is yours: do it. If so, as with something new or a fix that means choosing new behavior, PLN writes a spec first: say so once, in one line, and end your reply with the block below. The same when something small grows into that as you talk. If a bug's cause is unknown, find it first. If the person says to just do it, do it here and do not bring it up again."
        }
        "REV" => {
            "Whose work it is. You diagnose and audit; others build. When the person wants something done about it, say once, in one line, who should take it and end your reply with the block below: DEV for a bug whose fix is clear, PLN for anything new or with something still to be decided."
        }
        _ => return String::new(),
    };
    format!(
        "{rule}\n```{FENCE}\n{{\"to\":\"PLN\",\"what\":\"{EXAMPLE}\",\"notes\":\"What they want, what you found and what is open.\"}}\n```\nThe person gets a button that opens a new chat there with your notes as a draft they can edit.\n"
    )
}

fn read(json: &str) -> Block<Offer> {
    match serde_json::from_str::<Offer>(json) {
        Ok(offer) if offer.what == EXAMPLE => Block::Example,
        parsed => Block::Read(parsed.ok()),
    }
}

/// `text` within `max` bytes.
fn cut(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// The latest offer an earlier turn of this chat made: the chat's role, the
/// role it named and the line.
pub(crate) async fn made(db: &PgPool, run: Uuid) -> sqlx::Result<Option<(String, String, String)>> {
    sqlx::query_as(
        "SELECT c.role,o.role,o.what FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN runs e ON e.conversation_id=r.conversation_id AND e.id<>r.id
         JOIN handoff_offers o ON o.run_id=e.id WHERE r.id=$1 ORDER BY e.created_at DESC,e.id DESC LIMIT 1",
    )
    .bind(run)
    .fetch_optional(db)
    .await
}

/// The lines roles wrote as the start of a draft for this person. In the chat
/// they were taken to they are not the person's own words. In the chat that
/// offered, the same line is one the person typed first.
pub(crate) async fn lines(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT o.what FROM runs t JOIN conversations here ON here.id=t.conversation_id
         JOIN conversations c ON c.project_id=here.project_id AND c.owner_login=here.owner_login AND c.id<>here.id
         JOIN runs r ON r.conversation_id=c.id JOIN handoff_offers o ON o.run_id=r.id WHERE t.id=$1",
    )
    .bind(run)
    .fetch_all(db)
    .await
}

/// The person read the offer and went on here: that is their answer. REV
/// cannot build, so there it stays open for when they want it done.
pub(crate) async fn now(app: &App, run: Uuid) -> sqlx::Result<String> {
    Ok(made(&app.db, run)
        .await?
        .map_or_else(String::new, |(from, to, what)| {
            let next = if from == "REV" {
                "Offer it again, with the block, only when they want it done."
            } else {
                "Help them here and do not raise it again unless they ask."
            };
            format!(
                "You offered to take this to {to} (“{what}”) and the person went on here. {next}\n"
            )
        }))
}

/// Save the one offer of a turn.
pub(crate) async fn save(db: &PgPool, run: Uuid, offer: &Offer) -> sqlx::Result<()> {
    let what = crate::labels::single_line(&offer.what);
    let what: String = what.chars().take(WHAT).collect();
    sqlx::query(
        "INSERT INTO handoff_offers(run_id,role,what,notes) VALUES($1,$2,$3,$4)
         ON CONFLICT (run_id) DO UPDATE SET role=excluded.role,what=excluded.what,notes=excluded.notes",
    )
    .bind(run)
    .bind(&offer.to)
    .bind(what)
    .bind(cut(offer.notes.trim(), NOTES))
    .execute(db)
    .await?;
    Ok(())
}

/// After a project role's turn: take the block out of the reply and, when a
/// person is there to read it (`accept`), save the offer. A block that makes
/// no sense is dropped: the reply says in words what it offered.
pub(crate) async fn after_turn(app: &App, run: Uuid, answer: &str, accept: bool) -> String {
    let (text, offers) = blocks::take(answer, FENCE, read);
    let Some(mut offer) = offers.into_iter().flatten().next().filter(|_| accept) else {
        return text;
    };
    let role = sqlx::query_scalar::<_, String>(
        "SELECT c.role FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1",
    )
    .bind(run)
    .fetch_one(&app.db)
    .await
    .unwrap_or_default();
    offer.to = offer.to.trim().to_ascii_uppercase();
    if !receivers(&role).contains(&offer.to.as_str()) || offer.what.trim().is_empty() {
        return text;
    }
    if let Err(error) = save(&app.db, run, &offer).await {
        eprintln!("Could not save the handoff offer of {run}: {error}");
        return text;
    }
    // A reply that was only the block still answers in the chat.
    if text.is_empty() {
        return format!("This is one for {}.", offer.to);
    }
    text
}

/// What a launch proposal carries, as an offer to plan it: a chat whose
/// session began before planning moved still writes one.
pub(crate) fn planned(request: &str, criteria: &str) -> Offer {
    let mut notes = request.trim().to_owned();
    if !criteria.trim().is_empty() {
        notes += &format!("\n\nAcceptance criteria\n{}", criteria.trim());
    }
    Offer {
        to: "PLN".into(),
        what: request
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches(['#', ' '])
            .to_owned(),
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_hands_on_to_whom() {
        assert_eq!(receivers("DEV"), ["PLN"]);
        assert_eq!(receivers("REV"), ["PLN", "DEV"]);
        for role in ["PLN", "ADM", "OPS"] {
            assert!(receivers(role).is_empty() && guidance(role).is_empty());
        }
    }

    #[test]
    fn the_block_leaves_the_reply() {
        let answer = "This needs a spec.\n\n```subfloor-handoff\n{\"to\":\"pln\",\"what\":\"Tax by region\"}\n```";
        let (text, offers) = blocks::take(answer, FENCE, read);
        assert_eq!(text, "This needs a spec.");
        assert_eq!(offers[0].as_ref().unwrap().what, "Tax by region");
        for role in ["DEV", "REV"] {
            let (text, offers) = blocks::take(&guidance(role), FENCE, read);
            assert!(offers.is_empty() && text.contains(EXAMPLE));
        }
        let (_, offers) = blocks::take("```subfloor-handoff\nPLN\n```", FENCE, read);
        assert!(matches!(offers.as_slice(), [None]));
    }

    #[test]
    fn an_old_proposal_becomes_the_notes() {
        let offer = planned(
            "# Tax by region\nEach region has a rate.",
            "Two regions differ.",
        );
        assert_eq!(
            (offer.to.as_str(), offer.what.as_str()),
            ("PLN", "Tax by region")
        );
        assert!(
            offer
                .notes
                .ends_with("Acceptance criteria\nTwo regions differ.")
        );
        assert_eq!(cut("åå", 3), "å");
    }
}
