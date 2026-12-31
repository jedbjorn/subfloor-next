//! A new chat picks up where the person's last chat with that agent stopped.
//!
//! - *On the way out* (`closing`): when the person presses New chat, or a
//!   quiet chat's prompt cache is about to expire, the last chat gets one
//!   hidden turn in its own session with one task: mark the current state
//!   with `sc position`, a position and its record numbers. The harness keeps nothing of that turn,
//!   it is no turn of the chat, and nothing waits on it for long.
//! - *On the way in* (`opening`): the new chat's first turn starts with that
//!   note, what each number it names is now, and live facts from the
//!   database (`look`), each with a way to open it.
//!
//! The note is a thread, not data. What is worth keeping goes into its
//! record when it is settled, so nothing an agent concluded crosses over.
mod api;
mod closing;
mod look;
mod opening;

use crate::marks::{Args, Mark};
use serde::{Deserialize, Serialize};

pub(crate) use api::routes;
pub(crate) use closing::{pass, recover};
pub(crate) use opening::{Late, Opening, late, start};

/// The answer to any tool call of a closing turn.
pub(crate) const REFUSED: &str =
    "No tools in this turn. Run sc position in the shell, and nothing else.";

/// The closing turn's one task.
const TASK: &str = "The person opened a new chat, which starts without this conversation. Do one thing: mark where the work stands right now, for the agent that picks it up, with one command in the shell:\nsc position save \"NOTE\" [--feature N] [--spec N] [--decision N] [--flag N] [--stream N] [--work N]\nThe note has at most 500 characters: one line on what was in hand and one on what comes next. Name the records in hand by number, each option as often as you need; work is a sprint, mini-sprint or quick fix. The app adds each record's title and status, so leave those out.\nPosition only: no findings, conclusions, advice, lessons or habits, and nothing to the person. If nothing is in hand, run sc position nothing. Run nothing else, then end with one word.";

/// The longest note kept, in characters. The task asks for 500.
const LONGEST: usize = 800;

/// Records looked up for one note at most.
const POINTERS: usize = 12;

/// The options that name a record, and what `project_records` calls it.
const RECORDS: [(&str, &str); 6] = [
    ("feature", "feature"),
    ("spec", "document"),
    ("decision", "decision"),
    ("flag", "flag"),
    ("stream", "stream"),
    ("work", "work"),
];

/// Where a chat stopped, as its agent marks it.
#[derive(Default, Serialize, Deserialize)]
struct Position {
    /// Empty when nothing was in hand; None while it is not marked.
    note: Option<String>,
    records: Vec<Pointer>,
}

/// A record in hand: its kind and number.
type Pointer = (String, i32);

impl Mark for Position {
    const WORD: &'static str = "position";
    const HELP: &'static str = "\
sc position save \"NOTE\" [--feature N] [--spec N] [--decision N] [--flag N] [--stream N] [--work N]
  Where the work stands, in up to 500 characters, and the records in hand. A second one replaces it.
sc position nothing
  Nothing was in hand.";

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        let mut records = Vec::new();
        for (option, kind) in RECORDS {
            while let Some(number) = args.count(option)? {
                records.push((kind.to_owned(), number));
            }
        }
        *self = match args.text("save or nothing")?.as_str() {
            "save" => {
                let note = args.text("the note")?;
                if note.chars().count() > LONGEST {
                    return Err("Keep the note to 500 characters.".into());
                }
                records.truncate(POINTERS);
                Self {
                    note: Some(note),
                    records,
                }
            }
            "nothing" if records.is_empty() => Self {
                note: Some(String::new()),
                records,
            },
            word => return Err(format!("sc position has no “{word}” like this.")),
        };
        Ok("Saved.".into())
    }

    fn missing(&self) -> Option<String> {
        let ask = "Mark where the work stands with sc position save, or sc position nothing.";
        self.note.is_none().then(|| ask.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_a_note_and_its_records() {
        let mut p = Position::default();
        let mut take = |words: &[&str]| {
            let mut args = Args::new(words.iter().map(|w| w.to_string()));
            let said = p.take(&mut args).and_then(|_| args.end());
            (said.is_ok(), p.note.clone(), p.records.clone())
        };
        let (ok, note, records) = take(&[
            "save",
            "Tax by region.\nNext: rounding.",
            "--work",
            "9",
            "--feature",
            "#4",
            "--feature",
            "5",
        ]);
        assert!(ok && note.as_deref() == Some("Tax by region.\nNext: rounding."));
        let expected = [("feature", 4), ("feature", 5), ("work", 9)];
        assert_eq!(
            records,
            expected.map(|(kind, number)| (kind.to_owned(), number))
        );
        let long = "é".repeat(LONGEST + 1);
        for bad in [
            &["save"][..],
            &["save", &long],
            &["save", "x", "--flag", "a"],
            &["nothing", "--flag", "1"],
        ] {
            assert!(!take(bad).0, "{bad:?}");
        }
        let (ok, note, records) = take(&["nothing"]);
        assert!(ok && note.as_deref() == Some("") && records.is_empty());
    }
}
