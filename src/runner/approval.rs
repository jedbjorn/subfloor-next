//! Approve for me: when a harness stops a command (its own reviewer, its
//! sandbox or a permission rule), the host puts it to the person as a
//! question on the run in Check in: what wants to run, Allow or Deny. The
//! harness decides what is risky; this host never classifies commands.
//! The question uses the run's question channel. An
//! unanswered one denies: the agent finishes what it can without the
//! command, the turn ends blocked with the question in Check in (no
//! expiry, work kept in the checkout), and Allow there starts a follow-up in
//! the same chat that runs it (`commands::decide`).
use super::Job;
use crate::{
    commands::{self, Mode},
    held,
};
use anyhow::Result;

pub(super) const ALLOW: &str = "Allow";
/// The third choice: allow it, and never ask this person for it again here.
const ALWAYS: &str = "Always allow in this project";
/// What Codex sends when it asks to write without saying where.
const ANY_FILES: &str = "change files";

/// Whether this turn may put a stopped command to the person.
pub(super) fn offered(job: &Job) -> bool {
    job.commands == Mode::Approve && job.shell() && held::enabled(job)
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

/// The command as it may be allowed for good: only one the question shows
/// whole and unchanged, and that holds no secret.
fn standing(what: &str) -> Option<String> {
    let what = what.trim();
    (what == line(what) && what != ANY_FILES && !crate::vault::scrub::contains_secret(what))
        .then(|| what.to_owned())
}

pub(super) fn fields(harness: &str, what: &str, why: Option<&str>) -> Vec<held::Field> {
    let mut question = format!("{harness} wants to run: {}", line(what));
    // The harness's reason only when it reads as a plain, safe phrase.
    if let Some(why) = why
        .map(line)
        .filter(|w| !w.is_empty() && held::safe(w, 160))
    {
        question += &format!(" ({why})");
    }
    let command = standing(what);
    let mut options = vec![
        held::Choice {
            label: ALLOW.into(),
            description: "Run it and continue.".into(),
        },
        held::Choice {
            label: "Deny".into(),
            description: "Skip it. The agent continues without it.".into(),
        },
    ];
    if command.is_some() {
        options.push(held::Choice {
            label: ALWAYS.into(),
            description: "Run it now and whenever your agents need it here.".into(),
        });
    }
    vec![held::Field {
        header: held::COMMAND.into(),
        question,
        options,
        multiple: false,
        custom: false,
        min: 1,
        max: 1,
        command,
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
) -> Result<Option<held::Pending<'a>>> {
    if !offered(job) || what.trim().is_empty() {
        return Ok(None);
    }
    let fields = fields(harness, what, why);
    let command = fields[0].command.clone();
    let inbox = job.inbox.as_ref();
    let standing = match (&command, inbox) {
        (Some(command), Some(inbox)) => {
            commands::always_allowed(&inbox.app.db, inbox.run, command).await?
        }
        _ => false,
    };
    if let Some(allowed) = commands::allowed_later(job, what)
        .await?
        .or(standing.then_some(true))
    {
        let allow = held::Answer {
            choices: vec![usize::from(!allowed)],
            text: String::new(),
        };
        return Ok(Some(Box::pin(std::future::ready(Ok(
            held::Reply::standing(vec![allow]),
        )))));
    }
    let Some(pending) = held::open(job, session, request, fields, what).await? else {
        return Ok(None);
    };
    Ok(Some(Box::pin(async move {
        let reply = pending.await?;
        if chosen(&reply, 2)
            && let (Some(command), Some(inbox)) = (&command, inbox)
        {
            commands::allow_always(&inbox.app.db, inbox.run, command).await?;
        }
        Ok(reply)
    })))
}

fn chosen(reply: &held::Reply, choice: usize) -> bool {
    reply
        .answers
        .as_ref()
        .is_some_and(|a| a.len() == 1 && a[0].choices == [choice] && a[0].text.is_empty())
}

/// The person chose Allow, now or for good. Skipped and expired questions deny.
pub(super) fn allowed(reply: &held::Reply) -> bool {
    chosen(reply, 0) || chosen(reply, 2)
}

#[test]
fn the_question_is_one_plain_choice_the_checks_accept() {
    let fields = fields(
        "Claude Code",
        "git push --force\norigin main",
        Some("Untrusted content"),
    );
    assert!(held::valid(&fields));
    assert_eq!(
        fields[0].question,
        "Claude Code wants to run: git push --force origin main (Untrusted content)"
    );
    assert_eq!(fields[0].options[0].label, ALLOW);
    // Shown on one line, it is not the command that would run: ask each time.
    assert!(fields[0].command.is_none() && fields[0].options.len() == 2);
    let plain = self::fields("Codex", "cargo publish", None);
    assert_eq!(plain[0].command.as_deref(), Some("cargo publish"));
    assert_eq!(plain[0].options[2].label, ALWAYS);
    assert!(held::valid(&plain));
    assert!(self::fields("Codex", ANY_FILES, None)[0].command.is_none());
    let long = "x".repeat(2000);
    assert!(held::valid(&self::fields("Codex", &long, None)));
}
