//! A lead's door to its project's own records. `project_records` lists,
//! searches and reads streams, roadmap features, specs and docs (frozen and
//! retired too), decisions in every status, flags, the shared records of
//! concluded deliveries and the skills this turn may load.
//! `update_project_record` opens, files and closes flags, moves and adds
//! features, saves documents, records decisions and measurements and
//! proposes project rules. A step of reviewed work writes measurements only.
//!
//! Scope is the run's project under its owner's membership, checked on every
//! call: numbers resolve inside that project only and every answer is
//! scrubbed of vault values. Chat text is never read, but for the person's
//! own sprints and quick fixes: what was asked and reported (`work`). Writes
//! carry the owner's authority through the app's own cores
//! (`planning::save_*_in`, `decisions`), so validation, numbering, revisions,
//! conflicts and the admin rule for decisions are the app's; each leaves a
//! receipt on the turn (`run_record_writes`). A harness only carries the calls (`lead_tools`).
mod read;
pub(crate) use read::{cut, page};
mod work;
mod write;

use crate::{
    App,
    research::tool::{Pending, Reply},
    runner::Job,
    vault::scrub,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

pub(crate) const READ: &str = "project_records";
pub(crate) const WRITE: &str = "update_project_record";
/// The most text one answer carries. Longer ones come in pages (`read`).
pub(crate) const MAX_TEXT: usize = 16 * 1024;

const DUPLICATE: &str = "Duplicate record request refused.";
const UNAVAILABLE: &str = "Project records are unavailable now. Continue without them.";
const SHORTENED: &str = "\n[Shortened to 16 KiB. Narrow the request or pass the next page.]";

/// Key numbers are a feature's evidence that stays (`evidence`).
macro_rules! measurement_guidance {
    () => {
        "Record a feature's key numbers (benchmarks, before and after, test results with figures) with update_project_record, action record_measurement: what was measured, before and after, the commit, the machine and how to repeat it. A few lines; no logs, full test output or pictures. "
    };
}

/// What every role knows about flags. Closing them is in PLN's own texts.
macro_rules! flag_guidance {
    () => {
        "A flag is a problem that outlives this task. Fix what is small and in scope instead, and look for an open flag that already covers the rest. The title says in plain words what goes wrong, never a code; the stream is where it belongs; next is who has to act. "
    };
}

/// Guidance where both tools are offered. One text for every kind of turn,
/// so a chat keeps its native session across Ask, Build, sprint and
/// reviewed work; a resumed turn gets no extra words. Every word is read on
/// every new session.
pub(crate) const GUIDANCE: &str = concat!(
    "Project records: look up what you need with project_records instead of asking the person to paste it. Keep the project's records current with update_project_record: finished work moves its card. ",
    flag_guidance!(),
    measurement_guidance!(),
    crate::decisions::decision_guidance!(),
    " In an Ask, change existing records only as the person asked; raise flags and submit decisions as you find them. In reviewed work the host records review findings and moves the card at the end.\n",
    crate::markdown_guidance!()
);
/// Guidance for the independent delivery roles, which read, and add only
/// measurements.
pub(crate) const READ_GUIDANCE: &str = concat!(
    "Look up project records with project_records instead of guessing.\n",
    measurement_guidance!(),
    "\n",
    crate::markdown_guidance!()
);

/// The harnesses with a lead tool transport (`runner::lead_tools`).
fn transport(provider: &str) -> bool {
    matches!(provider, "codex" | "claude" | "opencode")
}

/// Whose records a project turn reads and writes, and as which role. Set
/// where a project assignment's job is built; `offered` decides per turn.
#[derive(Clone)]
pub(crate) struct Grant {
    app: App,
    login: String,
    project: Uuid,
    run: Uuid,
    role: String,
    /// The feature the chat is working on, if any.
    feature: Option<Uuid>,
    /// A step of reviewed work, which writes measurements only.
    step: bool,
}

impl Grant {
    /// The chat run and project this grant serves, for exposure findings.
    pub(crate) fn scope(&self) -> crate::vault::detect::Scope {
        crate::vault::detect::Scope {
            project: Some(self.project),
            chat: None,
            run: Some(self.run),
        }
    }

    /// Whose records these are, for the live facts of a new chat.
    pub(crate) fn reader(&self) -> (&App, Uuid, &str) {
        (&self.app, self.project, &self.login)
    }

    /// Where the person's last chat stopped, if this run's chat still waits
    /// for that.
    pub(crate) fn late(&self) -> crate::position::Late {
        crate::position::Late::new(&self.app, self.run)
    }

    pub(crate) fn new(
        app: &App,
        login: &str,
        project: Uuid,
        run: Uuid,
        role: &str,
        feature: Option<Uuid>,
    ) -> Self {
        Self {
            app: app.clone(),
            login: login.to_owned(),
            project,
            run,
            role: role.to_owned(),
            feature,
            step: false,
        }
    }
}

/// The grant and whether this turn may change records: both tools in every
/// Ask, Build and Sprint turn, reading and measurements only for the
/// independent delivery roles (REV, PLN planning and conclusion), nothing
/// elsewhere.
/// A chat's turns all get the same tools, so a native session that keeps
/// its tool definitions (Codex) can resume across them.
pub(crate) fn offered(job: &Job) -> Option<(&Grant, bool)> {
    let grant = job.records.as_ref().filter(|_| transport(&job.provider))?;
    match job.kind.as_str() {
        "ask" | "build" | "sprint" => Some((grant, true)),
        "review" => Some((grant, false)),
        _ => None,
    }
}

/// The guidance for a project turn of `kind` on `provider`, matching
/// `offered` for the job `jobs` builds. The same text for every kind, so it
/// can sit in the session fingerprint: an older session hands off once.
pub(crate) fn guidance(kind: &str, provider: &str) -> &'static str {
    if transport(provider) && matches!(kind, "ask" | "build" | "sprint") {
        GUIDANCE
    } else {
        ""
    }
}

/// Some lines of one record list under their heading, and how many there are.
pub(crate) struct Brief {
    pub heading: String,
    pub rows: Vec<String>,
    pub total: i64,
}

impl Brief {
    /// Nothing when it is empty.
    pub(crate) fn text(&self) -> String {
        if self.rows.is_empty() {
            return String::new();
        }
        let mut out = self.heading.clone();
        if self.total > self.rows.len() as i64 {
            out += &format!(" ({} of {})", self.rows.len(), self.total);
        }
        out += ":\n";
        for row in &self.rows {
            out += &format!("- {row}\n");
        }
        out
    }
}

/// The start of one record list, as this person reads it (src/starters.rs).
pub(crate) async fn brief(
    g: &Grant,
    kind: &str,
    status: Option<&str>,
    limit: i64,
) -> sqlx::Result<Brief> {
    read::brief(g, kind, status, limit).await
}

/// The first `limit` lines of one record list, and how many there are.
pub(crate) async fn lines(
    g: &Grant,
    kind: &str,
    status: &str,
    limit: i64,
) -> sqlx::Result<(Vec<String>, i64)> {
    read::first(g, kind, Some(status), limit).await
}

/// These items of one kind as their list shows them now, and which of the
/// numbers this project does not have.
pub(crate) async fn numbered(g: &Grant, kind: &str, numbers: &[i32]) -> sqlx::Result<Vec<String>> {
    read::numbered(g, kind, numbers).await
}

/// What was delivered for one feature.
pub(crate) async fn delivered(g: &Grant, feature: Uuid) -> sqlx::Result<Brief> {
    read::delivered(g, feature).await
}

/// One feature, its linked records and its deliveries, as this person reads it.
pub(crate) async fn on_feature(g: &Grant, feature: Uuid) -> sqlx::Result<String> {
    read::on_feature(g, feature).await
}

/// One tool as every transport describes it. Free of run data, so a
/// resumed native session keeps the same definitions.
pub(crate) struct Spec {
    pub name: &'static str,
    pub description: String,
    pub schema: Value,
}

const STATUSES: [&str; 7] = [
    "brainstorm",
    "long_term",
    "near_term",
    "next",
    "in_progress",
    "shipped",
    "retired",
];

pub(crate) fn specs(write: bool) -> Vec<Spec> {
    let mut specs = vec![Spec {
        name: READ,
        description:
            "List, search and read this project's records: streams, roadmap features, specs and docs (frozen and retired too), decisions in every status, flags, measurements (a feature's key numbers), concluded delivery reports, project rules, this person's own work (sprints, mini-sprints and quick fixes: state, result and patch), and skills you can load. kind lists; kind with number (or name for a skill) reads one; query searches. Long answers come in pages."
                .into(),
        schema: json!({"type":"object","properties":{
            "kind":{"type":"string","enum":["stream","feature","document","decision","flag","measurement","report","rule","work","skill"]},
            "number":{"type":"integer","description":"Read this item in full."},
            "name":{"type":"string","description":"Skill name, with kind skill."},
            "query":{"type":"string","description":"Words to search for, at most 256 bytes."},
            "status":{"type":"string","description":"Filter: a roadmap status; active, later, proposed, superseded or obsolete for decisions; open, resolved, reported (fixed or duplicate, waiting for PLN) or unfiled (no stream) for flags; current, frozen, retired, spec or doc for documents; running or finished for work."},
            "page":{"type":"integer","description":"Page of a list or a long text, from 1."}
        },"additionalProperties":false}),
    }];
    if !write {
        specs.push(measurement_spec());
    } else {
        specs.push(Spec {
            name: WRITE,
            description:
                "Change this project's records with the authority of the person whose chat this is. Actions: open_flag (title, body, feature or stream, next, priority), add_to_flag (number; and what changes of note, title, feature, stream, next, priority), resolve_flag (number, note with the proof; duplicate_of for a duplicate; from a role other than PLN it reports the flag and PLN closes it), reopen_flag (number, note), move_feature (number, status), add_feature (title, status, stream, summary, criteria), edit_feature (number; and what changes of title, summary, criteria, stream, blockers), save_document (title, body, document_kind, feature; or number, revision and body to revise), record_decision (body with the decision and its reason, words, supersedes), record_measurement (title, body with the key numbers, commit, machine, repeat, feature, spec), propose_rule (body: one absolute rule for an admin to save, only when the person asks for one or an instruction file states one). feature defaults to this chat's feature. A decision is noted, waits for a tap or is kept as a hint, and the answer says which. Every change shows on this turn."
                    .into(),
            schema: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["open_flag","add_to_flag","resolve_flag","reopen_flag","move_feature","add_feature","edit_feature","save_document","record_decision","record_measurement","propose_rule"]},
                "number":{"type":"integer","description":"The flag, feature or document to change."},
                "title":{"type":"string"},
                "body":{"type":"string","description":"Flag details, the whole document in Markdown, or the decision with its reason."},
                "note":{"type":"string","description":"What to add to a flag, or the proof that it is settled."},
                "priority":{"type":"string","enum":["high","medium","low"],"description":"How urgent a flag is; medium when left out."},
                "next":{"type":"string","enum":["person","agent","outside"],"description":"Who has to act on a flag: the person, an agent (when left out), or something outside this project."},
                "duplicate_of":{"type":"integer","description":"Number of the flag that already covers this one."},
                "feature":{"type":"integer","description":"Number of the feature a flag or document concerns."},
                "status":{"type":"string","enum":STATUSES},
                "stream":{"type":"integer","description":"Stream number of a feature or a flag; 0 for none. A flag on a feature is in that feature's stream."},
                "blockers":{"type":"array","items":{"type":"integer"},"description":"Numbers of all features this one waits for. Replaces the list."},
                "summary":{"type":"string"},
                "criteria":{"type":"string","description":"Acceptance criteria."},
                "document_kind":{"type":"string","enum":["spec","doc"]},
                "revision":{"type":"integer","description":"The revision you read. Required to revise a document."},
                "words":{"type":"string","description":"The person's own words in this chat that settled the decision, copied exactly."},
                "supersedes":{"type":"integer","description":"Number of the active decision this replaces, or of the waiting one it rewords."},
                "commit":{"type":"string","description":"The commit a measurement was taken on."},
                "machine":{"type":"string","description":"The machine it was taken on."},
                "repeat":{"type":"string","description":"How to repeat a measurement."},
                "measured":{"type":"string","description":"The day it was measured, YYYY-MM-DD; today when left out."},
                "spec":{"type":"integer","description":"Number of the spec a measurement is about."}
            },"required":["action"],"additionalProperties":false}),
        });
    }
    specs
}

/// The writing tool as a step of reviewed work has it.
fn measurement_spec() -> Spec {
    Spec {
        name: WRITE,
        description:
            "Add a feature's key numbers to the project's records: action record_measurement (title, body with before and after, commit, machine, repeat, feature, spec). feature defaults to this work's feature. A step of reviewed work changes nothing else."
                .into(),
        schema: json!({"type":"object","properties":{
            "action":{"type":"string","enum":["record_measurement"]},
            "title":{"type":"string"},
            "body":{"type":"string","description":"The key numbers in short Markdown."},
            "commit":{"type":"string"},
            "machine":{"type":"string"},
            "repeat":{"type":"string","description":"How to repeat it."},
            "measured":{"type":"string","description":"The day it was measured, YYYY-MM-DD; today when left out."},
            "feature":{"type":"integer"},
            "spec":{"type":"integer"}
        },"required":["action"],"additionalProperties":false}),
    }
}

#[derive(Default)]
struct State {
    /// Each call's first answer, by call id.
    answers: HashMap<String, Reply>,
}

/// The tools of one lead turn and its replay answers.
pub(crate) struct Turn {
    grant: Grant,
    write: bool,
    state: Arc<Mutex<State>>,
}

impl Turn {
    pub(crate) fn new(grant: &Grant, write: bool) -> Self {
        Self {
            grant: Grant {
                step: !write,
                ..grant.clone()
            },
            write,
            state: Arc::default(),
        }
    }

    pub(crate) fn specs(&self) -> Vec<Spec> {
        specs(self.write)
    }

    /// Whether `tool` is one of the offered tools.
    pub(crate) fn handles(&self, tool: &str) -> bool {
        tool == READ || tool == WRITE
    }

    /// The answer to a repeated call id: its first answer, or a refusal
    /// while the first call is still open. A write is never repeated.
    pub(crate) fn replay(&self, call: &str) -> Reply {
        let state = self.state.lock().unwrap();
        state.answers.get(call).cloned().unwrap_or_else(|| Reply {
            ok: false,
            text: DUPLICATE.to_owned(),
            images: Vec::new(),
        })
    }

    /// Answer a fresh call. The future owns what it needs, so a transport
    /// can poll it beside the harness's own events.
    pub(crate) fn call(&self, tool: &str, call: &str, args: Value) -> Pending {
        let writing = tool == WRITE;
        let grant = self.grant.clone();
        let state = self.state.clone();
        let call = call.to_owned();
        Box::pin(async move {
            let result = if writing {
                write::run(&grant, args).await
            } else {
                read::run(&grant, args).await
            };
            let text = match &result {
                Ok(text) | Err(text) => text,
            };
            crate::vault::detect::seen(
                crate::vault::detect::At::new(
                    "project records",
                    crate::vault::detect::Direction::Host,
                )
                .scope(grant.scope()),
                text,
            );
            let reply = match result {
                Ok(text) => Reply {
                    ok: true,
                    text: bounded(&text),
                    images: Vec::new(),
                },
                Err(text) => Reply {
                    ok: false,
                    text: bounded(&text),
                    images: Vec::new(),
                },
            };
            state
                .lock()
                .unwrap()
                .answers
                .entry(call)
                .or_insert_with(|| reply.clone());
            reply
        })
    }
}

/// Vault values never leave in an answer, and no answer floods the context.
/// The pages of `read` already fit; this holds what redaction may add.
fn bounded(text: &str) -> String {
    let text = scrub::scrub(text);
    if text.len() <= MAX_TEXT {
        return text.into_owned();
    }
    let mut out = clip(&text, MAX_TEXT - SHORTENED.len()).to_owned();
    out.push_str(SHORTENED);
    out
}

fn clip(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max)]
}

/// The lead-facing sentence for a refused call.
pub(crate) fn refusal(e: &crate::ApiError) -> String {
    if e.0 == axum::http::StatusCode::NOT_FOUND {
        "Not found in this project, or project access was removed.".to_owned()
    } else if e.0 == axum::http::StatusCode::CONFLICT {
        format!(
            "{} Read it again with project_records, then retry.",
            e.1.trim_end()
        )
    } else if e.0.is_client_error() {
        e.1.clone()
    } else {
        UNAVAILABLE.to_owned()
    }
}

/// A positive item number from the model: 12, "12" or "#12".
fn number(value: Option<&Value>) -> Result<Option<i32>, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let n = value.as_i64().or_else(|| {
        value
            .as_str()
            .and_then(|s| s.trim().trim_start_matches('#').parse().ok())
    });
    match n {
        Some(n) if (1..=i64::from(i32::MAX)).contains(&n) => Ok(Some(n as i32)),
        _ => Err("Use a positive item number, such as 12.".to_owned()),
    }
}

#[cfg(test)]
mod tests;
