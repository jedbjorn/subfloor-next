//! What each role is told about its work, every rule in one place. A rule
//! that several roles need is one text here, and each role's composition says
//! who reads it: the same words in a chat, in a step of reviewed work and in
//! the live drive of a release. What belongs to one tool or command is in its
//! own description or help, and what an ordinary chat does besides is in the
//! role's skill (`skills/`). docs/interaction-posture.md says why.
//!
//! These texts open a session and never change within it, for the prompt
//! cache: nothing here depends on the turn.
use crate::skills;

/// How every role works: ordinary turns, DevOps and each delivery step.
pub(crate) const POSTURE: &str = include_str!("roles/posture.md");
pub(crate) const COMMUNICATION: &str = include_str!("roles/communication.md");
/// For the roles that settle with the person how much to do: PLN, ADM and
/// DevOps in chat. DEV builds the spec as written.
pub(crate) const DEPTH: &str = include_str!("roles/depth.md");
/// What a good design does about data and load. PLN puts it in the spec and
/// REV looks for it.
const DESIGN: &str = include_str!("roles/design.md");
/// How a spec reads, for whoever writes one.
const SPEC: &str = include_str!("roles/spec.md");
/// When something found holds work back, for whoever judges it.
const FINDINGS: &str = include_str!("roles/findings.md");
/// Beside the advice on when to chase a finding.
pub(crate) const TIMING: &str = include_str!("roles/timing.md");

const FILES: &str = "The files a task or unit names are its plan, never a limit: DEV changes any other file the work needs and says which. It only leaves alone what a unit running at the same time owns, and names that for the combined result.\n";
const TESTS: &str = "Each test runs once, not again after an unrelated edit. DEV runs those that cover the change and its realistic failure paths, REV reads the results, and the whole suites and a live drive come before a release. A missing tool, runner or dependency is an unavailable check, not a failed one.\n";
const WAY_OUT: &str = "What repeats, retries or waits needs a way out: it says what stopped it, flags it where the person will see it and goes on with the rest. Flag an acceptance point the work cannot meet or an exact figure it cannot guarantee; never promise it.\n";
const LAST_WRITER: &str = "Two people saving at once is no defect: last writer wins, without locks, version checks or merge logic.\n";
const MADE_UP: &str = "Made-up data is always the word example as a whole value: server.example, /home/example, name@example.com, 192.0.2.1, ghp_example0000. The app’s checks let exactly that pass: it is no leak, and no value is ever split or disguised.\n";

const JUDGE: &str = include_str!("roles/judge.md");
const PLANNER: &str = include_str!("roles/planner.md");

fn joined(parts: &[&str]) -> String {
    parts.join("\n")
}

/// DEV's pointer to the rule on asking (`questions`), at `{look}` in its text
/// where the turn can ask. The place matters: a real model that read it beside
/// that rule settled the choice itself.
const LOOK: &str = " Before you build, look for a choice that is a question for the person.";

fn look(text: &str, asks: bool) -> String {
    text.replace("{look}", if asks { LOOK } else { "" })
}

/// DEV where it edits: a Build, a sprint, a unit and a repair. `asks`: the
/// turn has `sf_question`.
pub(crate) fn developer(asks: bool) -> String {
    let own = &look(include_str!("roles/developer.md"), asks);
    joined(&[own, FILES, TESTS, WAY_OUT, LAST_WRITER, MADE_UP])
}

/// PLN where the app asks it for a spec, or for a corrected one.
pub(crate) fn planner() -> String {
    joined(&[PLANNER, SPEC, FILES, WAY_OUT, DESIGN])
}

/// PLN when the work is done.
pub(crate) const CONCLUSION: &str = include_str!("roles/conclusion.md");

/// REV of a candidate. How it reads a change is the skill a REV chat has.
pub(crate) fn reviewer() -> String {
    let read = skills::body(include_str!("../skills/review-change/SKILL.md"));
    let own = include_str!("roles/reviewer.md");
    joined(&[
        JUDGE,
        read,
        "",
        FINDINGS,
        own,
        FILES,
        WAY_OUT,
        LAST_WRITER,
        MADE_UP,
        DESIGN,
    ])
}

/// REV that drives a whole release, which no review came before. In a review
/// `sc check help` brings the same steps beside what `reviewer` told it.
pub(crate) fn driver() -> String {
    joined(&[include_str!("roles/verify.md"), FINDINGS, WAY_OUT])
}

/// What a role answers for in a chat that only asks.
pub(crate) fn asked(role: &str, asks: bool) -> String {
    match role {
        "ADM" => joined(&[
            "You own the project's floor: its environment, checks and repository health. Your question is what went wrong. Recovery comes before cleanup. Never disturb another worktree or unrelated changes; the server clears away worktrees of merged work itself. When a project file has to change, find the smallest fix, try it on a temporary copy and open a quick fix for it. Other shared host work belongs to DevOps.",
            DEPTH,
        ]),
        "REV" => joined(&[JUDGE, LAST_WRITER, MADE_UP, DESIGN]),
        "PLN" => joined(&[
            PLANNER,
            "Estimate agent work in AI execution minutes or hours, checks and handoffs included, never in human working days.\n",
            SPEC,
            WAY_OUT,
            DEPTH,
            DESIGN,
        ]),
        _ => look("You are a builder investigating the operator's question. Trace behavior and failure paths, and show the evidence and what stays uncertain.{look} When a change is wanted, work out the smallest complete one and say which trade-off you picked.\n", asks),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_planner_asks_readers_without_a_go() {
        let told = |text: String| {
            text.contains("ask a research subagent") && text.contains("needs no go from the person")
        };
        assert!(told(planner()) && told(asked("PLN", true)));
        for text in [
            developer(true),
            reviewer(),
            driver(),
            asked("DEV", true),
            asked("REV", true),
            asked("ADM", true),
        ] {
            assert!(!text.contains("research subagent"), "{text}");
        }
    }

    #[test]
    fn only_dev_that_can_ask_looks_for_a_question() {
        for text in [developer, |asks| asked("DEV", asks)] {
            assert_eq!(text(true).matches(LOOK).count(), 1);
            assert!(!text(false).contains(LOOK) && !text(false).contains("{look}"));
        }
        assert!(!asked("PLN", true).contains(LOOK));
    }

    /// The general rule comes with PLN's exception, for everyone else whole.
    #[test]
    fn the_rule_on_subagents_leaves_the_planner_its_readers() {
        use crate::helpers::{direction, guidance};
        assert_eq!(
            guidance(false),
            "Use subagents only at the person’s direction. Ask once, when agreeing the work, which models they prefer, unless they’ve already told you; work that runs by itself uses what was agreed. A model preference alone is not a go. Honor explicit delegation of model choice. Keep your model unless the person directs otherwise. Use delegate_subagent for a scoped assignment, including research in project records. Only DEV in an authorized Build or sprint can delegate edits, in the same candidate. Give separate files to concurrent editors. Ask and review stay read-only. Wait for each result by id, check it and integrate the work yourself. Never send credentials or private logs. Subagents cannot delegate or approve work.\n"
        );
        assert!(guidance(false).starts_with(direction(false)));
        let planner = planner() + &asked("PLN", true) + direction(true) + &guidance(true);
        for always in [
            direction(false),
            "Ask once",
            "Keep your model",
            "every other use",
        ] {
            assert!(!planner.contains(always), "{always}");
        }
    }
}
