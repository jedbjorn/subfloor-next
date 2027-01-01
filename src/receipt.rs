//! One write of an agent, one answer. It comes in the same call and is final:
//! what was saved, with its number or name, or why not and what to change.
//! Nothing is dropped, cut or changed without a word about it, and no agent
//! is ever told to check what it wrote.
//!
//! An answer that did not reach the agent (`Answers`: a command it stopped
//! waiting for, a turn that ended first) comes with its next command, or as a
//! note at the next start of its work (`later`, `due`).
use crate::vault::scrub;
use serde_json::Value;
use sqlx::{PgExecutor, PgPool};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Added to the answer when `masked` took something out.
pub(crate) const MASKED: &str = "A secret in it was left out.";

/// Refuse a text that is too long, instead of cutting it.
pub(crate) fn fits(text: &str, most: usize, what: &str) -> Result<(), String> {
    match text.chars().count() {
        n if n > most => Err(format!("Keep {what} to {most} characters. It has {n}.")),
        _ => Ok(()),
    }
}

/// The text with every secret masked, and whether there was one.
pub(crate) fn masked(text: String) -> (String, bool) {
    let clean = scrub::scrub_owned(text.clone());
    let masked = clean != text;
    (clean, masked)
}

/// Two parts of one answer.
pub(crate) fn and(said: String, more: &str) -> String {
    match (said.is_empty(), more.is_empty()) {
        (_, true) => said,
        (true, _) => more.to_owned(),
        _ => format!("{said} {more}"),
    }
}

/// What was not taken, each with its reason.
pub(crate) fn refused(all: &[(String, String)]) -> String {
    const SHOWN: usize = 10;
    let mut lines: Vec<_> = (all.iter().take(SHOWN))
        .map(|(name, why)| format!("{} ({why})", scrub::scrub(name)))
        .collect();
    if all.len() > SHOWN {
        lines.push(format!("and {} more", all.len() - SHOWN));
    }
    lines.join(", ")
}

/// Tell the agent this when its work goes on: `role` in the chat of `run`,
/// or whoever is next there.
pub(crate) async fn later<'e>(db: impl PgExecutor<'e>, run: Uuid, role: Option<&str>, note: &str) {
    let saved = sqlx::query(
        "INSERT INTO agent_notes(conversation_id,role,note)
         SELECT coalesce(r.conversation_id,p.conversation_id),nullif($2,''),$3
         FROM runs r LEFT JOIN runs p ON p.id=r.parent_run
         WHERE r.id=$1 AND coalesce(r.conversation_id,p.conversation_id) IS NOT NULL",
    )
    .bind(run)
    .bind(role)
    .bind(scrub::scrub_owned(note.replace('\0', "")))
    .execute(db)
    .await;
    if let Err(e) = saved {
        eprintln!("Could not keep a note for the next turn after {run}: {e}");
    }
}

/// What waits for this seat, told now and once. `again`: this turn starts
/// over and its agent has no session that heard it.
pub(crate) async fn due(db: &PgPool, run: Uuid, role: &str, again: bool) -> Vec<String> {
    let notes = sqlx::query_as::<_, (String,)>(
        "WITH told AS (
            UPDATE agent_notes n SET run_id=$1 FROM runs r
            WHERE r.id=$1 AND n.conversation_id=r.conversation_id AND (n.role IS NULL OR n.role=$2)
              AND unheard(n.run_id,$1,$3 AND r.delivery IS NULL)
            RETURNING n.note,n.created_at
        ), old AS (
            DELETE FROM agent_notes n USING runs r
            WHERE r.id=$1 AND n.conversation_id=r.conversation_id AND n.run_id<>$1 AND NOT unheard(n.run_id,$1,false))
         SELECT note FROM told ORDER BY created_at",
    )
    .bind(run)
    .bind(role)
    .bind(again)
    .fetch_all(db)
    .await;
    match notes {
        Ok(notes) => notes.into_iter().map(|n| n.0).collect(),
        Err(e) => {
            eprintln!("Could not read the notes for {run}: {e}");
            Vec::new()
        }
    }
}

/// The answers of one turn's commands, until the agent has them.
#[derive(Clone, Default)]
pub(crate) struct Answers(Arc<Mutex<Ledger>>);

#[derive(Default)]
struct Ledger {
    given: Vec<Given>,
    /// How often a turn stopped reading: each invocation has its own queue.
    closed: u32,
    running: Vec<JoinHandle<()>>,
}

struct Given {
    key: Uuid,
    /// The command, and what it did.
    line: String,
    /// When its reply was put where the command reads it. None: not yet.
    sent: Option<Instant>,
}

/// A command reads its answer at once. One that lies longer has no reader.
const READ: Duration = Duration::from_secs(2);

fn file(dir: &Path, key: Uuid) -> std::path::PathBuf {
    dir.join(format!("{key}.reply"))
}

impl Answers {
    /// A command that is answered from its own task.
    pub(crate) fn running(&self, task: JoinHandle<()>) {
        let mut all = self.0.lock().expect("a turn's answers");
        all.running.retain(|task| !task.is_finished());
        all.running.push(task);
    }

    /// `command` did this. Its reply is not sent yet.
    pub(crate) fn given(&self, key: Uuid, command: &str, said: &str) {
        let short = crate::questions::clip(command, 80);
        self.0.lock().expect("a turn's answers").given.push(Given {
            key,
            line: format!("“{short}”: {said}"),
            sent: None,
        });
    }

    /// Which queue the turn reads now.
    pub(crate) fn queue(&self) -> u32 {
        self.0.lock().expect("a turn's answers").closed
    }

    /// Its reply is in `queue`. In one that closed meanwhile nobody reads it.
    pub(crate) fn sent(&self, key: Uuid, queue: u32) {
        let mut all = self.0.lock().expect("a turn's answers");
        if queue != all.closed {
            return;
        }
        if let Some(one) = all.given.iter_mut().find(|g| g.key == key) {
            one.sent = Some(Instant::now());
        }
    }

    /// Answers nobody took, for the reply to the turn's next command.
    pub(crate) fn unread(&self, dir: &Path) -> Vec<String> {
        let mut lost = Vec::new();
        let mut all = self.0.lock().expect("a turn's answers");
        all.given.retain(|one| {
            if one.sent.is_none_or(|at| at.elapsed() < READ) {
                return true;
            }
            if std::fs::remove_file(file(dir, one.key)).is_ok() {
                lost.push(one.line.clone());
            }
            false
        });
        lost
    }

    /// This invocation no longer reads. What it took is forgotten here. The
    /// rest counts as not sent: the next one reads elsewhere.
    pub(crate) fn close(&self, dir: &Path) {
        let mut all = self.0.lock().expect("a turn's answers");
        all.closed += 1;
        all.given.retain_mut(|one| {
            let read = one.sent.take().is_some() && !file(dir, one.key).exists();
            !read
        });
    }

    /// The turn is over: wait for what it started, and leave what it did not
    /// hear for the next start of this seat.
    pub(crate) async fn leave(&self, db: &PgPool, run: Uuid, role: &str) {
        let running = std::mem::take(&mut self.0.lock().expect("a turn's answers").running);
        for task in running {
            let _ = task.await;
        }
        let lost = std::mem::take(&mut self.0.lock().expect("a turn's answers").given);
        let lines: Vec<_> = (lost.into_iter())
            .filter(|one| !one.line.ends_with(crate::marks::ENDED))
            .map(|one| one.line)
            .collect();
        if !lines.is_empty() {
            let note = format!("Answers you did not get last time:\n{}", lines.join("\n"));
            later(db, run, Some(role), &note).await;
        }
    }
}

/// What a request of the job client did, in a line. None: it only read.
pub(crate) fn plain(request: &Value, reply: &Value) -> Option<(String, String)> {
    let action = request["action"].as_str()?;
    let command = match action {
        "start" | "kill" => format!("sc job {action}"),
        "question" => "sf-question".into(),
        "test_files_add" | "test_files_remove" => action.replace("test_files_", "sc test-files "),
        "box_put" | "box_save" | "box_release" | "box_extend" => action.replace("box_", "sc box "),
        "release_start" | "release_continue" | "release_stop" => {
            action.replace("release_", "sc release ")
        }
        _ => return None,
    };
    let text = |name: &str| reply[name].as_str().map(str::to_owned);
    let said = (text("error").or_else(|| text("text")))
        .or_else(|| Some(format!("{} · {}", text("version")?, text("line")?)))
        .or_else(|| {
            Some(format!(
                "job #{} is {}",
                reply["id"].as_i64()?,
                text("state")?
            ))
        })
        .unwrap_or_else(|| reply.to_string());
    Some((command, said))
}

#[cfg(test)]
mod tests;
