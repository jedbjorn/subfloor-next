//! Approve for me: when a harness stops a command (its own reviewer, its
//! sandbox or a permission rule), the host puts it to the person as a
//! question on the run in Check in: what wants to run, Allow or Deny. The
//! harness decides what is risky; this host never classifies commands.
//! The question shares the run's question channel and its wait budget. An
//! unanswered one denies: the agent finishes what it can without the
//! command, the turn ends blocked with the question in Check in (no
//! expiry, work kept in the checkout), and Allow there starts a follow-up in
//! the same chat that runs it (`commands::decide`).
use super::Job;
use crate::{commands::Mode, questions};
use anyhow::Result;

pub(super) const ALLOW: &str = "Allow";

/// Whether this turn may put a stopped command to the person.
pub(super) fn offered(job: &Job) -> bool {
    job.commands == Mode::Approve && job.shell() && questions::enabled(job)
}

/// The command as one plain line, short enough for the question.
fn line(what: &str) -> String {
    let flat: String = what
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 400 {
        flat.chars().take(399).collect::<String>() + "…"
    } else {
        flat
    }
}

pub(super) fn fields(harness: &str, what: &str, why: Option<&str>) -> Vec<questions::Field> {
    let mut question = format!("{harness} wants to run: {}", line(what));
    // The harness's reason only when it reads as a plain, safe phrase.
    if let Some(why) = why
        .map(line)
        .filter(|w| !w.is_empty() && questions::safe(w, 160))
    {
        question += &format!(" ({why})");
    }
    vec![questions::Field {
        header: "Command".into(),
        question,
        options: vec![
            questions::Choice {
                label: ALLOW.into(),
                description: "Run it and continue.".into(),
            },
            questions::Choice {
                label: "Deny".into(),
                description: "Skip it. The agent continues without it.".into(),
            },
        ],
        multiple: false,
        custom: false,
        min: 1,
        max: 1,
    }]
}

/// Open the question. None when this turn cannot ask, or the command text
/// cannot be shown as a plain question (it then stays refused).
pub(super) async fn ask<'a>(
    job: &'a Job,
    session: &str,
    request: &str,
    harness: &str,
    what: &str,
    why: Option<&str>,
) -> Result<Option<questions::Pending<'a>>> {
    if !offered(job) || what.trim().is_empty() {
        return Ok(None);
    }
    questions::open(job, session, request, fields(harness, what, why), None).await
}

/// The person chose Allow. Skipped and expired questions deny.
pub(super) fn allowed(reply: &questions::Reply) -> bool {
    reply
        .answers
        .as_ref()
        .is_some_and(|a| a.len() == 1 && a[0].choices == [0] && a[0].text.is_empty())
}

#[test]
fn the_question_is_one_plain_choice_the_checks_accept() {
    let fields = fields(
        "Claude Code",
        "git push --force\norigin main",
        Some("Untrusted content"),
    );
    assert!(questions::valid(&fields));
    assert_eq!(
        fields[0].question,
        "Claude Code wants to run: git push --force origin main (Untrusted content)"
    );
    assert_eq!(fields[0].options[0].label, ALLOW);
    let long = "x".repeat(2000);
    assert!(questions::valid(&self::fields("Codex", &long, None)));
}
