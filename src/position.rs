//! A new chat picks up where the person's last chat with that role stopped.
//!
//! - *On the way out* (`closing`): when the person presses New chat, or a
//!   quiet chat's prompt cache is about to expire, the last chat gets one
//!   hidden turn in its own session with one task: write the current state,
//!   a position with record numbers. The harness keeps nothing of that turn,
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

pub(crate) use api::routes;
pub(crate) use closing::{pass, recover};
pub(crate) use opening::{Late, Opening, late, start};

/// Marks a closing turn's job (`runner::Job::closing`): the chat's own
/// session and tools, so it reads the prompt cache, but every tool call is
/// refused, the host is read-only and the harness saves nothing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Closing {
    /// The chat's turns are offered the question tool, so it stays listed.
    pub questions: bool,
}

/// The answer to any tool call of a closing turn.
pub(crate) const REFUSED: &str = "No tools in this turn. Answer with the note alone.";

/// The closing turn's one task.
const TASK: &str = "The person opened a new chat, which starts without this conversation. Do one thing: write where the work stands right now, for the agent that picks it up. At most 500 characters.\nWrite pointers: the records in hand by kind and number (Feature #12, Spec #4, Flag #31, Decision #7, Sprint #9 unit 2), one line on what was in hand and one on what comes next. The app adds each record's title and status, so leave those out.\nPosition only: no findings, conclusions, advice, lessons or habits, and nothing to the person. Use no tools. If nothing is in hand, answer: Nothing.";

/// The longest note kept, in characters. The task asks for 500.
const LONGEST: usize = 800;

/// The note as it is stored. Empty when nothing was in hand.
fn note(answer: &str) -> String {
    let text: String = answer
        .trim()
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    if text
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("nothing")
    {
        return String::new();
    }
    if text.chars().count() <= LONGEST {
        return text;
    }
    const MARK: &str = " [shortened]";
    text.chars()
        .take(LONGEST - MARK.len())
        .chain(MARK.chars())
        .collect()
}

/// A record a note names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pointer {
    /// As `project_records` calls it.
    kind: &'static str,
    number: i32,
}

/// Records looked up for one note at most.
const POINTERS: usize = 12;

/// The records a note names, in its order: "Feature #4", "Flags #9 and #12",
/// "Quick fix #7".
fn pointers(note: &str) -> Vec<Pointer> {
    let mut found: Vec<Pointer> = Vec::new();
    let (mut kind, mut before) = (None, "");
    for word in note.split(|c: char| c.is_whitespace() || matches!(c, ',' | '/' | '(' | ')')) {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '#');
        if word.is_empty() || matches!(word, "and" | "to") {
            continue;
        }
        match word.strip_prefix('#').and_then(|n| n.parse().ok()) {
            Some(number) => {
                if let Some(kind) = kind {
                    let pointer = Pointer { kind, number };
                    if !found.contains(&pointer) {
                        found.push(pointer);
                    }
                }
            }
            None => kind = named(before, word),
        }
        before = word;
    }
    found.truncate(POINTERS);
    found
}

fn named(before: &str, word: &str) -> Option<&'static str> {
    let word = word.to_lowercase();
    Some(match word.strip_suffix('s').unwrap_or(&word) {
        "feature" => "feature",
        "spec" | "doc" | "document" => "document",
        "decision" => "decision",
        "flag" => "flag",
        "stream" => "stream",
        "sprint" | "mini-sprint" => "work",
        "fix" | "fixe" if before.eq_ignore_ascii_case("quick") => "work",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_kept_short_and_nothing_is_nothing() {
        for empty in ["Nothing", "nothing.", " Nothing. \n"] {
            assert_eq!(note(empty), "");
        }
        assert_eq!(
            note("  Feature #4\nNext: Flag #9 \u{7}"),
            "Feature #4\nNext: Flag #9 "
        );
        let long = note(&"é".repeat(2000));
        assert!(long.chars().count() == LONGEST && long.ends_with("[shortened]"));
    }

    #[test]
    fn a_note_points_at_its_records() {
        let of = |text: &str| -> Vec<(&str, i32)> {
            pointers(text).iter().map(|p| (p.kind, p.number)).collect()
        };
        assert_eq!(
            of(
                "In hand: Feature #4 (Spec #12), Sprint #7 unit 2. Next: Flags #9, #11 and #9; Decision #3."
            ),
            [
                ("feature", 4),
                ("document", 12),
                ("work", 7),
                ("flag", 9),
                ("flag", 11),
                ("decision", 3)
            ]
        );
        assert_eq!(
            of("**Quick fix #5** then Doc #2/#3"),
            [("work", 5), ("document", 2), ("document", 3)]
        );
        // A number of something else, and a kind without one.
        assert!(
            of("PR #45 has 3 failing tests, fix #3 of the feature waits, at 500 characters")
                .is_empty()
        );
        assert_eq!(
            of(&(1..40).map(|n| format!("Flag #{n} ")).collect::<String>()).len(),
            POINTERS
        );
    }
}
