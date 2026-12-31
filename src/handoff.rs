//! A role offers to take the work to the role it belongs to: something new
//! or still to be decided to PLN, a clear fix to DEV, an audit or a diagnosis
//! to REV, the project's own upkeep to ADM.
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

pub(crate) const FENCE: &str = "subfloor-handoff";
/// The line the guidance shows as its example.
const EXAMPLE: &str = "The work in one line.";
/// The longest line, in characters.
const WHAT: usize = 200;
/// The longest notes, in bytes: they go into a draft a person reads.
const NOTES: usize = 8 * 1024;

#[derive(Deserialize)]
pub(crate) struct Offer {
    pub to: String,
    #[serde(default)]
    pub what: String,
    #[serde(default)]
    pub notes: String,
}

/// The project roles that hand work on, each to any other of them.
const ROLES: [&str; 4] = ["PLN", "DEV", "REV", "ADM"];

fn may(from: &str, to: &str) -> bool {
    from != to && ROLES.contains(&from) && ROLES.contains(&to)
}

/// What a role that hands work on reads once, at the start of a session.
pub(crate) fn guidance(role: &str) -> String {
    let (to, rule) = match role {
        "DEV" => (
            "PLN",
            "Whose work it is. Is anything still to be decided? If not, as with a bug, a tweak or a UI change the request fully describes, it is yours: do it. If so, as with something new or a fix that means choosing new behavior, PLN writes a spec first: say so once, in one line, and end your reply with the block below. The same when something small grows into that as you talk. If a bug's cause is unknown, find it first. If the person says to just do it, do it here and do not bring it up again.",
        ),
        "REV" => (
            "PLN",
            "Whose work it is. You diagnose and audit. Leave implementation to DEV. At the person’s direction, subagents can read code or run tests. You remain responsible for the verdict. When the person wants something done about it, say once, in one line, who should take it and end your reply with the block below. Choose DEV for a bug whose fix is clear, PLN for anything new or with something still to be decided.",
        ),
        "PLN" => (
            "DEV",
            "Whose work it is. You plan and you run mini-sprints and sprints. When the person wants something else done, say once, in one line, who should take it and end your reply with the block below: DEV for a clear fix or tweak that needs no spec, REV for an audit or a diagnosis, ADM for the project's setup and upkeep.",
        ),
        "ADM" => (
            "PLN",
            "Whose work it is. You look after the project. When the person wants something else done, say once, in one line, who should take it and end your reply with the block below: DEV for a clear fix, PLN for anything new or still to be decided, REV for an audit or a diagnosis.",
        ),
        _ => return String::new(),
    };
    format!(
        "{rule}\n```{FENCE}\n{{\"to\":\"{to}\",\"what\":\"{EXAMPLE}\",\"notes\":\"What they want, what you found and what is open.\"}}\n```\nThe person gets a button that opens a new chat there with your notes as a draft they can edit.\n"
    )
}

fn read(json: &str) -> Block<Offer> {
    match blocks::json::<Offer>(json) {
        Some(offer) if offer.what == EXAMPLE => Block::Example,
        mut parsed => {
            // Without its line, the notes say what the work is.
            if let Some(offer) = parsed.as_mut().filter(|o| o.what.trim().is_empty()) {
                let first = offer.notes.trim().lines().next().unwrap_or_default();
                offer.what = first.to_owned();
            }
            Block::Read(parsed)
        }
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
pub(crate) async fn lines(
    db: &PgPool,
    runs: &[Uuid],
) -> sqlx::Result<std::collections::HashMap<Uuid, Vec<String>>> {
    let rows = sqlx::query_as::<_, (Uuid, Vec<String>)>(
        "SELECT t.id, array_agg(o.what) FROM runs t JOIN conversations here ON here.id=t.conversation_id
         JOIN conversations c ON c.project_id=here.project_id AND c.owner_login=here.owner_login AND c.id<>here.id
         JOIN runs r ON r.conversation_id=c.id JOIN handoff_offers o ON o.run_id=r.id WHERE t.id=ANY($1) GROUP BY t.id",
    )
    .bind(runs)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The person read the offer and went on here: that is their answer. Only
/// DEV can do the work itself; elsewhere it stays open for when they want it
/// done.
pub(crate) async fn now(app: &App, run: Uuid) -> sqlx::Result<String> {
    Ok(made(&app.db, run)
        .await?
        .map_or_else(String::new, |(from, to, what)| {
            let next = if from == "DEV" {
                "Help them here and do not raise it again unless they ask."
            } else {
                "Offer it again, with the block, only when they want it done."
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
/// person is there to read it (`accept`), save the offer. What a block that
/// makes no offer says stays in the reply.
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
    let what = offer.what.trim();
    let notes = offer.notes.trim();
    let stays = |why: &str| {
        let said = if notes.starts_with(what) {
            notes.to_owned()
        } else {
            format!("{what}\n{notes}")
        };
        match said.trim() {
            "" => text.clone(),
            said => format!("{text}\n\n{}", blocks::kept(why, said))
                .trim()
                .to_owned(),
        }
    };
    if !may(&role, &offer.to) || what.is_empty() {
        return stays("No button for this one: it names no other role of this project.");
    }
    if let Err(error) = save(&app.db, run, &offer).await {
        eprintln!("Could not save the handoff offer of {run}: {error}");
        return stays("No button for this one: the server could not save it.");
    }
    // A reply that was only the block still answers in the chat.
    if text.is_empty() {
        return format!("This is one for {}.", offer.to);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_hands_on_to_whom() {
        for from in ROLES {
            assert!(!may(from, from) && !may(from, "OPS") && !may("OPS", from));
            assert!(ROLES.iter().all(|to| *to == from || may(from, to)));
            assert!(!guidance(from).is_empty());
        }
        assert!(guidance("OPS").is_empty());
    }

    #[test]
    fn the_block_leaves_the_reply() {
        let answer = "This needs a spec.\n\n```subfloor-handoff\n{\"to\":\"pln\",\"what\":\"Tax by region\"}\n```";
        let (text, offers) = blocks::take(answer, FENCE, read);
        assert_eq!(text, "This needs a spec.");
        assert_eq!(offers[0].as_ref().unwrap().what, "Tax by region");
        for role in ROLES {
            let (text, offers) = blocks::take(&guidance(role), FENCE, read);
            assert!(offers.is_empty() && text.contains(EXAMPLE));
        }
        let (text, offers) = blocks::take("```subfloor-handoff\nPLN\n```", FENCE, read);
        assert!(matches!(offers.as_slice(), [None]) && text.contains("PLN"));
        // Without its line the notes say what the work is.
        let notes =
            "```subfloor-handoff\n{\"to\":\"PLN\",\"notes\":\"Tax by region\nTwo rates.\"}\n```";
        let (_, offers) = blocks::take(notes, FENCE, read);
        assert_eq!(offers[0].as_ref().unwrap().what, "Tax by region");
    }

    #[test]
    fn notes_are_cut_between_characters() {
        assert_eq!(cut("åå", 3), "å");
    }
}
