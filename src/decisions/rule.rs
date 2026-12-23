//! When a submitted decision is noted without asking, asked about or kept as
//! a hint. Everything asks at first. The model's score only sorts; what this
//! person did with earlier ones like it is what earns silence.

/// Jev calls it likely from here up. Below, it always asks. Set on 48 cards the
/// owner marked: at 0.7 three of sixteen were one-off orders, from 0.85 none.
const LIKELY: f64 = 0.85;
/// Jev calls it unlikely below this. Between 0.2 and 0.3 some were wanted.
const UNLIKELY: f64 = 0.2;
/// Scores this close count as equally sure.
const NEAR: f64 = 0.05;
/// Accepted in a row before one is noted by itself.
const ADD: usize = 8;
/// The same for replacing a decision, counted on replacements alone.
const REPLACE: usize = 12;
/// Unlikely ones turned down in a row before the next is only a hint.
const QUIET: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Note,
    Ask,
    Hint,
}

/// How an earlier submission of this person in this project ended. One noted
/// without asking and left alone is not here: silence is not approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// They accepted it as it was, or only changed how it is filed.
    Kept,
    /// They wanted other words, or another admin accepted it.
    Other,
    /// They turned it down or undid it.
    Unwanted,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Past {
    /// How sure Jev was that all of it was right.
    pub score: f64,
    /// How sure Jev was that it was a lasting decision at all.
    pub lasting: f64,
    /// It replaced a decision on record, one or several.
    pub replaces: bool,
    pub end: End,
}

/// How sure Jev was of a whole submission: that it is a lasting decision, that
/// it is what they said, and of every decision on record that it is replaced
/// or left standing. The least sure of those counts, so one shaky replacement
/// among several makes all of it ask.
pub(super) fn sure(lasting: f64, faithful: f64, relations: &[f64]) -> f64 {
    lasting * faithful * relations.iter().copied().fold(1.0, f64::min)
}

/// `past` is newest ending first, scored by the same model.
pub(super) fn outcome(score: f64, lasting: f64, replaces: bool, past: &[Past]) -> Outcome {
    if lasting < UNLIKELY {
        let last: Vec<_> = past
            .iter()
            .filter(|p| p.lasting < UNLIKELY)
            .take(QUIET)
            .collect();
        if last.len() == QUIET && last.iter().all(|p| p.end == End::Unwanted) {
            return Outcome::Hint;
        }
    }
    let needed = if replaces { REPLACE } else { ADD };
    if score >= LIKELY && kept(score, replaces, past) >= needed {
        Outcome::Note
    } else {
        Outcome::Ask
    }
}

/// How many of the same kind they accepted unchanged that Jev was no surer
/// of, since the last one that was not and that Jev was as sure of or surer.
fn kept(score: f64, replaces: bool, past: &[Past]) -> usize {
    past.iter()
        .filter(|p| p.replaces == replaces)
        .take_while(|p| p.end == End::Kept || p.score < score - NEAR)
        .filter(|p| p.end == End::Kept && p.score <= score + NEAR)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(score: f64, end: End) -> Past {
        Past {
            score,
            lasting: score,
            replaces: false,
            end,
        }
    }
    fn add(score: f64, past: &[Past]) -> Outcome {
        outcome(score, score, false, past)
    }

    #[test]
    fn starts_by_asking_and_earns_silence() {
        for score in [0.0, 0.1, 0.5, 0.99, 1.0] {
            assert_eq!(add(score, &[]), Outcome::Ask, "{score}");
        }
        let kept = vec![past(0.9, End::Kept); ADD];
        assert_eq!(add(0.9, &kept[1..]), Outcome::Ask);
        assert_eq!(add(0.9, &kept), Outcome::Note);
        assert_eq!(add(1.0, &kept), Outcome::Note);
        // Accepting sure ones says nothing about one Jev is less sure of.
        assert_eq!(add(0.8, &kept), Outcome::Ask);
        assert_eq!(add(0.1, &kept), Outcome::Ask);
        assert_eq!(add(0.84, &vec![past(0.84, End::Kept); 30]), Outcome::Ask);
        assert_eq!(
            add(0.25, &vec![past(0.15, End::Unwanted); 30]),
            Outcome::Ask
        );
        // Not even a record of accepting unsure ones silences an unsure one.
        assert_eq!(add(0.6, &vec![past(0.6, End::Kept); 30]), Outcome::Ask);
    }

    #[test]
    fn one_undo_starts_the_count_again() {
        let mut all = vec![past(0.9, End::Unwanted)];
        all.extend(vec![past(0.9, End::Kept); 40]);
        assert_eq!(add(0.9, &all), Outcome::Ask);
        // Also for one a little surer, and for every one less sure.
        assert_eq!(add(0.94, &all), Outcome::Ask);
        assert_eq!(add(0.86, &all), Outcome::Ask);
        // Clearly surer ones are judged on their own record.
        assert_eq!(add(0.99, &all), Outcome::Note);
        // Other words count like an undo.
        all[0].end = End::Other;
        assert_eq!(add(0.9, &all), Outcome::Ask);
        // Eight more accepted earn it back.
        let mut again = vec![past(0.9, End::Kept); ADD];
        again.extend(all);
        assert_eq!(add(0.9, &again), Outcome::Note);
        assert_eq!(add(0.9, &again[1..]), Outcome::Ask);
    }

    #[test]
    fn a_replacement_needs_more_and_its_own_record() {
        let replace = |past: &[Past]| outcome(0.95, 0.95, true, past);
        assert_eq!(replace(&vec![past(0.9, End::Kept); 40]), Outcome::Ask);
        let one = Past {
            replaces: true,
            ..past(0.9, End::Kept)
        };
        assert_eq!(replace(&[one; ADD]), Outcome::Ask);
        assert_eq!(replace(&vec![one; REPLACE]), Outcome::Note);
        const { assert!(REPLACE > ADD) }
    }

    #[test]
    fn one_shaky_replacement_among_several_makes_it_ask() {
        assert_eq!(sure(0.9, 1.0, &[]), 0.9);
        assert_eq!(sure(1.0, 0.9, &[0.95, 0.9, 1.0]), 0.81);
        let one = Past {
            replaces: true,
            ..past(0.9, End::Kept)
        };
        let earned = vec![one; REPLACE];
        let several =
            |relations: &[f64], past: &[Past]| outcome(sure(1.0, 1.0, relations), 1.0, true, past);
        assert_eq!(several(&[0.95, 0.93], &earned), Outcome::Note);
        assert_eq!(several(&[0.95, 0.93], &earned[1..]), Outcome::Ask);
        assert_eq!(several(&[0.95, 0.55], &earned), Outcome::Ask);
        assert_eq!(
            several(&[0.95, 0.93], &[past(0.9, End::Kept); 40]),
            Outcome::Ask
        );
    }

    #[test]
    fn unlikely_ones_go_quiet_only_after_being_turned_down() {
        let down = vec![past(0.15, End::Unwanted); QUIET];
        assert_eq!(add(0.1, &down[1..]), Outcome::Ask);
        assert_eq!(add(0.1, &down), Outcome::Hint);
        // Turning down likely ones silences nothing.
        assert_eq!(add(0.1, &vec![past(0.9, End::Unwanted); 20]), Outcome::Ask);
        // One accepted after all opens the question again.
        let mut mixed = vec![past(0.15, End::Kept)];
        mixed.extend(down);
        assert_eq!(add(0.1, &mixed), Outcome::Ask);
    }
}
