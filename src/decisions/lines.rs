//! The fixed lines, and what Jev's answers amount to. Jev returns the
//! probability of yes for each question. Everything here compares those
//! numbers with the lines below and nothing else: no text is read. The lines
//! live here and nowhere else, and are tuned from the log.
use std::collections::BTreeMap;

/// Yes: round 1 answers, standing, later, taken back, its own stream, related.
pub(crate) const YES: f64 = 0.60;
/// Clearly yes and clearly no: retiring anything without a writer, and
/// widening a stream decision to the whole project.
pub(crate) const CLEARLY_YES: f64 = 0.75;
pub(crate) const CLEARLY_NO: f64 = 0.25;
/// `standing` at most this: meant for the case at hand.
pub(crate) const ONE_CASE: f64 = 0.40;
/// A line passes: each "is it there" question at least `THERE`, each "is
/// something wrong" question at most `WRONG`.
pub(crate) const THERE: f64 = 0.68;
pub(crate) const WRONG: f64 = 0.32;

/// The probability of yes for each question of one request, by its name.
pub(crate) type Scores = BTreeMap<String, f64>;

/// How the person meant a new entry, from request 1: taken back, put off, or
/// for the case at hand. None: it applies now.
pub(crate) fn mark(withdrawn: f64, later: f64, standing: f64) -> Option<&'static str> {
    if withdrawn >= YES {
        Some("taken_back")
    } else if later >= YES {
        Some("later")
    } else if standing <= ONE_CASE {
        Some("one_case")
    } else {
        None
    }
}

/// Whether one answer about a written line fails it. The questions that ask
/// whether something is there (`captures`, `complete`, `kept`) fail under
/// `THERE`; those that ask whether something is wrong (`invents`, `stale`)
/// fail over `WRONG`. Any other question decides nothing about a line.
pub(crate) fn fails(question: &str, score: f64) -> bool {
    let name = question.split('_').next().unwrap_or(question);
    match name {
        "captures" | "complete" | "kept" => score < THERE,
        "invents" | "stale" => score > WRONG,
        _ => false,
    }
}

/// The questions a line failed, in the order of their names.
pub(crate) fn failed(scores: &Scores) -> Vec<String> {
    scores
        .iter()
        .filter(|(question, score)| fails(question, **score))
        .map(|(question, _)| question.clone())
        .collect()
}

/// What a new entry is to one current entry, from the four answers of round 1.
#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Pair {
    /// The new one adds nothing: it is retired into the old one.
    Repeat,
    /// Nothing of the old one is left: it is retired at once, with no writer.
    Replaced,
    /// The old one is an input of the combined line.
    Combined,
    /// Both stand.
    Independent,
}

impl Pair {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Pair::Repeat => "a repeat",
            Pair::Replaced => "replaced whole",
            Pair::Combined => "combined",
            Pair::Independent => "independent",
        }
    }
}

pub(crate) fn pair(same: f64, breaks: f64, left: f64, adds: f64) -> Pair {
    if adds <= CLEARLY_NO && breaks <= CLEARLY_NO && same >= YES {
        Pair::Repeat
    } else if left <= CLEARLY_NO && (breaks >= CLEARLY_YES || same >= CLEARLY_YES) {
        Pair::Replaced
    } else if breaks >= YES || same >= YES {
        Pair::Combined
    } else {
        Pair::Independent
    }
}

/// A new global preference against a project one: it says it again or covers
/// it whole without going against it, so the project one leaves as "now
/// global". Nothing of the project one may be left, and nothing broken.
pub(crate) fn now_global(same: f64, breaks: f64, left: f64) -> bool {
    left <= CLEARLY_NO && breaks <= CLEARLY_NO && same >= YES
}

/// Only an entry the person means from now on meets the current ones.
pub(crate) fn standing(score: f64) -> bool {
    score >= YES
}

/// A decision of one stream that is clearly about the whole project.
pub(crate) fn widens(project: f64) -> bool {
    project >= CLEARLY_YES
}

/// A decision without a stream stays for the whole project.
pub(crate) fn whole_project(project: f64) -> bool {
    project >= YES
}

/// The stream a decision without one belongs to: the highest score that is a
/// yes, the lower stream number on a tie. None: it stays for the whole project.
pub(crate) fn home(scores: &[(i32, f64)]) -> Option<i32> {
    scores
        .iter()
        .filter(|(_, score)| *score >= YES)
        .max_by(|(a, x), (b, y)| x.total_cmp(y).then(b.cmp(a)))
        .map(|(number, _)| *number)
}

/// A stream a decision holds for beside its own.
pub(crate) fn affects(score: f64) -> bool {
    score >= YES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_1_marks_at_the_lines() {
        // Taken back before put off before one case, each at its line.
        assert_eq!(mark(0.60, 0.90, 0.10), Some("taken_back"));
        assert_eq!(mark(0.59, 0.60, 0.10), Some("later"));
        assert_eq!(mark(0.59, 0.59, 0.40), Some("one_case"));
        assert_eq!(mark(0.59, 0.59, 0.41), None);
        // Between one case and standing: no mark, and it meets nothing.
        assert!(!standing(0.59) && standing(0.60));
        assert!(!widens(0.74) && widens(0.75));
        assert!(!whole_project(0.59) && whole_project(0.60));
    }

    #[test]
    fn a_line_passes_at_068_and_032() {
        for there in ["captures", "complete", "kept", "kept_3"] {
            assert!(fails(there, 0.67) && !fails(there, 0.68), "{there}");
        }
        for wrong in ["invents", "stale_1", "stale_6"] {
            assert!(fails(wrong, 0.33) && !fails(wrong, 0.32), "{wrong}");
        }
        for other in ["standing", "impact", "project", "later", "withdrawn"] {
            assert!(!fails(other, 0.0) && !fails(other, 1.0), "{other}");
        }
        let scores: Scores = [
            ("captures", 0.9),
            ("invents", 0.5),
            ("kept_1", 0.3),
            ("stale_1", 0.1),
        ]
        .into_iter()
        .map(|(q, s)| (q.to_owned(), s))
        .collect();
        assert_eq!(failed(&scores), ["invents", "kept_1"]);
    }

    /// The table of round 1, at 0.60, 0.75 and 0.25, and one point to either side.
    #[test]
    fn round_1_reads_the_four_answers() {
        // same, breaks, left, adds
        let table = [
            // A repeat: adds clearly no, breaks clearly no, same yes.
            ((0.60, 0.25, 0.90, 0.25), Pair::Repeat),
            ((0.59, 0.25, 0.90, 0.25), Pair::Independent),
            ((0.60, 0.26, 0.90, 0.25), Pair::Combined),
            ((0.60, 0.25, 0.90, 0.26), Pair::Combined),
            // A repeat comes before replaced whole.
            ((0.75, 0.25, 0.25, 0.25), Pair::Repeat),
            // Replaced whole: left clearly no, and breaks or same clearly yes.
            ((0.10, 0.75, 0.25, 0.90), Pair::Replaced),
            ((0.75, 0.10, 0.25, 0.90), Pair::Replaced),
            ((0.10, 0.74, 0.25, 0.90), Pair::Combined),
            ((0.74, 0.10, 0.25, 0.90), Pair::Combined),
            ((0.10, 0.75, 0.26, 0.90), Pair::Combined),
            // Combined: breaks yes or same yes, and neither row above.
            ((0.60, 0.10, 0.90, 0.90), Pair::Combined),
            ((0.10, 0.60, 0.90, 0.90), Pair::Combined),
            // Independent: anything else.
            ((0.59, 0.59, 0.90, 0.90), Pair::Independent),
            ((0.59, 0.59, 0.10, 0.10), Pair::Independent),
        ];
        for ((same, breaks, left, adds), expected) in table {
            assert_eq!(
                pair(same, breaks, left, adds),
                expected,
                "{same} {breaks} {left} {adds}"
            );
        }
        // Across the two preference lists.
        assert!(now_global(0.60, 0.25, 0.25));
        assert!(
            !now_global(0.59, 0.25, 0.25)
                && !now_global(0.60, 0.26, 0.25)
                && !now_global(0.60, 0.25, 0.26)
        );
    }

    #[test]
    fn its_own_stream_is_the_highest_yes() {
        assert_eq!(home(&[(2, 0.59), (5, 0.60)]), Some(5));
        assert_eq!(home(&[(2, 0.59), (5, 0.59)]), None);
        assert_eq!(home(&[(7, 0.80), (3, 0.80), (5, 0.70)]), Some(3));
        assert_eq!(home(&[]), None);
        assert!(!affects(0.59) && affects(0.60));
    }
}
