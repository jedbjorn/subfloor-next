//! A role offers to take the work to the role it belongs to: something new
//! or still to be decided to PLN, a clear fix to DEV, an audit or a diagnosis
//! to REV, the project's own upkeep to ADM.
//!
//! The role says so in one line and offers it with `sc handoff`. The host
//! saves the offer on the turn (`handoff_offers`); the chat shows it with one
//! button. That opens a new chat with an editable draft
//! (`web/src/roleHandoff.ts`). Nothing is sent and nothing starts: the earlier
//! chat stays private until the person sends the draft themselves.
//!
//! It is a nudge. A person who goes on in this chat has answered it, and the
//! next turn is told so.
use crate::{
    App,
    marks::{self, Acting, Args},
};
use sqlx::PgPool;
use uuid::Uuid;

/// The longest line, in characters.
const WHAT: usize = 200;
/// The longest notes, in bytes: they go into a draft a person reads.
const NOTES: usize = 8 * 1024;

#[derive(Debug)]
pub(crate) struct Offer {
    pub to: String,
    pub what: String,
    pub notes: String,
}

/// The project roles that hand work on, each to any other of them.
const ROLES: [&str; 4] = ["PLN", "DEV", "REV", "ADM"];

fn may(from: &str, to: &str) -> bool {
    from != to && ROLES.contains(&from) && ROLES.contains(&to)
}

/// What a role that hands work on reads once, at the start of a session.
pub(crate) fn guidance(role: &str) -> String {
    let rule = match role {
        "DEV" => {
            "Whose work it is. Is anything still to be decided? If not, as with a bug, a tweak or a UI change the request fully describes, it is yours: do it. If so, as with something new or a fix that means choosing new behavior, PLN writes a spec first: say so once, in one line, and offer it with sc handoff. The same when something small grows into that as you talk. If a bug's cause is unknown, find it first. If the person says to just do it, do it here and do not bring it up again."
        }
        "REV" => {
            "Whose work it is. You diagnose and audit. Leave implementation to DEV. At the person’s direction, subagents can read code or run tests. You remain responsible for the verdict. When the person wants something done about it, say once, in one line, who should take it, and offer it with sc handoff. Choose DEV for a bug whose fix is clear, PLN for anything new or with something still to be decided."
        }
        "PLN" => {
            "Whose work it is. You plan and you run mini-sprints and sprints. When the person wants something else done, say once, in one line, who should take it, and offer it with sc handoff: DEV for a clear fix or tweak that needs no spec, REV for an audit or a diagnosis, ADM for the project's setup and upkeep."
        }
        "ADM" => {
            "Whose work it is. You look after the project. When the person wants something else done, say once, in one line, who should take it, and offer it with sc handoff: DEV for a clear fix, PLN for anything new or still to be decided, REV for an audit or a diagnosis."
        }
        _ => return String::new(),
    };
    format!(
        "{rule} The command is sc handoff ROLE \"the work in one line\" --notes \"what they want, what you found and what is open\". The person gets a button that opens a new chat there with your notes as a draft they can edit.\n"
    )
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
                "Offer it again with sc handoff only when they want it done."
            };
            format!(
                "You offered to take this to {to} (“{what}”) and the person went on here. {next}\n"
            )
        }))
}

/// Save the one offer of a turn.
pub(crate) async fn save(db: &PgPool, run: Uuid, offer: &Offer) -> sqlx::Result<()> {
    let what = crate::labels::single_line(&offer.what);
    sqlx::query(
        "INSERT INTO handoff_offers(run_id,role,what,notes) VALUES($1,$2,$3,$4)
         ON CONFLICT (run_id) DO UPDATE SET role=excluded.role,what=excluded.what,notes=excluded.notes",
    )
    .bind(run)
    .bind(&offer.to)
    .bind(what)
    .bind(offer.notes.trim())
    .execute(db)
    .await?;
    Ok(())
}

/// `sc handoff`, in a turn a person reads.
pub(crate) struct Handoff {
    pub app: App,
    pub run: Uuid,
    pub role: String,
}

impl marks::Act for Handoff {
    fn word(&self) -> &'static str {
        "handoff"
    }

    fn help(&self) -> String {
        "sc handoff PLN|DEV|REV|ADM \"THE WORK IN ONE LINE\" [--notes \"WHAT THEY WANT, WHAT YOU FOUND, WHAT IS OPEN\"]
  Offer to take the work to another role. The person gets one button; nothing starts by itself. A second one replaces the first.".into()
    }

    fn act(&self, mut args: Args) -> Acting<'_> {
        Box::pin(async move {
            let offer = Offer::read(&mut args).map_err(|e| marks::unclear(e, "handoff"))?;
            if !may(&self.role, &offer.to) {
                return Err(format!(
                    "Not offered: “{}” is no other role of this project.",
                    offer.to
                ));
            }
            save(&self.app.db, self.run, &offer).await.map_err(|e| {
                eprintln!("Could not save the handoff offer of {}: {e}", self.run);
                "Not offered: the server could not save it. Try again."
            })?;
            Ok(format!(
                "The button here opens a new chat with {}.",
                offer.to
            ))
        })
    }
}

impl Offer {
    fn read(args: &mut Args) -> Result<Self, String> {
        let notes = args.option("notes")?.unwrap_or_default();
        let offer = Self {
            to: args.text("the role")?.to_ascii_uppercase(),
            what: args.text("the work in one line")?,
            notes,
        };
        args.end()?;
        crate::receipt::fits(&offer.what, WHAT, "the line")?;
        if offer.notes.len() > NOTES {
            return Err(format!(
                "Keep the notes to 8 KiB. They have {} bytes.",
                offer.notes.len()
            ));
        }
        Ok(offer)
    }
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
    fn one_command_makes_the_offer() {
        let read =
            |words: &[&str]| Offer::read(&mut Args::new(words.iter().map(|w| w.to_string())));
        let offer = read(&["pln", "Tax by region", "--notes", "Two\nrates."]).unwrap();
        assert_eq!(
            (offer.to.as_str(), offer.what.as_str(), offer.notes.as_str()),
            ("PLN", "Tax by region", "Two\nrates.")
        );
        assert!(read(&["PLN"]).is_err() && read(&["PLN", "a", "b"]).is_err());
        // Too long is refused with the limit, never cut.
        let long = "a".repeat(WHAT + 1);
        assert!(read(&["PLN", &long]).unwrap_err().contains("It has 201."));
        assert!(read(&["PLN", "Tax", "--notes", &"a".repeat(NOTES + 1)]).is_err());
    }
}
