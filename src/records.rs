//! A lead's door to its project's own records. `project_records` lists,
//! searches and reads streams, roadmap features, specs and docs (frozen and
//! retired too), decisions in every status, flags, the shared records of
//! concluded deliveries and the skills this turn may load.
//! `update_project_record` opens, files and closes flags, moves and adds
//! features, saves documents, records the person's decisions and preferences
//! and proposes project rules.
//!
//! Scope is the run's project under its owner's membership, checked on every
//! call: numbers resolve inside that project only and every answer is
//! scrubbed of vault values. Chat text is never read, but for the person's
//! own sprints and quick fixes: what was asked and reported (`work`), and for
//! their planner what they said behind their own decisions (`clean_up`). The
//! context of a stream comes in one call, once per chat (`context`). Writes
//! carry the owner's authority through the app's own cores
//! (`planning::save_*_in`, `decisions`), so validation, numbering, revisions
//! and conflicts are the app's; each leaves a
//! receipt on the turn (`run_record_writes`). A harness only carries the calls (`lead_tools`).
mod benchmarks;
mod clean_up;
pub(crate) mod context;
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
const UNSAVED: &str = "Not saved: the app could not save it now. Try once more.";
const SHORTENED: &str = "\n[Shortened to 16 KiB. Narrow the request or pass the next page.]";

/// What every role knows about flags. Closing them is in PLN's own texts.
macro_rules! flag_guidance {
    () => {
        "A flag is a problem that outlives this task. Fix what is small and in scope instead, and look for an open flag that already covers the rest. The title says in plain words what goes wrong, never a code; the stream is where it belongs; next is who has to act. "
    };
}

/// How any role gets oriented in a stream.
macro_rules! context_guidance {
    () => {
        "Once per chat, kind context gives you a stream's decisions, features and flags in short lines: when you start a spec or work in a stream, or are unsure what the posture there is. "
    };
}

/// Guidance where both tools are offered. One text for every kind of turn,
/// so a chat keeps its native session across Ask, Build, sprint and
/// reviewed work; a resumed turn gets no extra words. Every word is read on
/// every new session.
pub(crate) const GUIDANCE: &str = concat!(
    "Project records: look up what you need with project_records instead of asking the person to paste it. ",
    context_guidance!(),
    "Keep the project's records current with update_project_record: a card is shipped once its whole spec is built, never for a part of it. Where the project publishes releases here, the release ships it. ",
    flag_guidance!(),
    crate::decisions::decision_guidance!(),
    " In an Ask, keep the flags, decisions and preferences of your own work current; change other existing records only as the person asked. In reviewed work the host records review findings and moves the card at the end.\n",
    crate::markdown_guidance!()
);
/// Guidance for the independent delivery roles, which only read.
pub(crate) const READ_GUIDANCE: &str = concat!(
    "Look up project records with project_records instead of guessing. ",
    context_guidance!(),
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
    /// A step of reviewed work, which only reads.
    step: bool,
    /// A subagent or a release's live drive: no part of the chat's thread.
    alone: bool,
    /// The harness session this turn goes on in, and this start of it.
    session: Option<Uuid>,
    launch: Uuid,
    /// What this turn is told about benchmarks, and what its checks left.
    pub(crate) bench: crate::benchmarks::Bench,
}

impl Grant {
    /// A delegated assignment can read the lead's authorized records.
    /// It never receives the write tool or the lead's benchmark workspace.
    pub(crate) fn read_only(&self) -> Self {
        Self {
            step: true,
            alone: true,
            bench: Default::default(),
            ..self.clone()
        }
    }

    pub(crate) fn delegated(&self) -> bool {
        self.step
    }
    /// The chat run and project this grant serves, for exposure findings.
    pub(crate) fn scope(&self) -> crate::vault::detect::Scope {
        crate::vault::detect::Scope {
            project: Some(self.project),
            chat: None,
            run: Some(self.run),
        }
    }

    pub(crate) fn run(&self) -> Uuid {
        self.run
    }

    /// The role of the chat this turn belongs to.
    pub(crate) fn role(&self) -> &str {
        &self.role
    }

    /// A planner in a chat turn of its person: it reads what they said behind
    /// their decisions, and writes a clean-up of a list with them.
    fn plans_in_chat(&self) -> bool {
        self.role == "PLN" && !self.step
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
            alone: false,
            session: None,
            launch: Uuid::new_v4(),
            bench: Default::default(),
        }
    }
}

/// The grant and whether this turn is offered the writing tool: both tools
/// in every Ask, Build and Sprint turn, reading only for the independent
/// delivery roles (REV, PLN planning and conclusion), nothing elsewhere.
/// A chat's turns all get the same tools, so a native session that keeps
/// its tool definitions (Codex) can resume across them.
pub(crate) fn offered(job: &Job) -> Option<(Grant, bool)> {
    let grant = job.records.as_ref().filter(|_| transport(&job.provider))?;
    let write = match job.kind.as_str() {
        "ask" | "build" | "sprint" => !grant.step,
        "review" => false,
        _ => return None,
    };
    let grant = Grant {
        session: job.session,
        launch: Uuid::new_v4(),
        ..grant.clone()
    };
    Some((grant, write))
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

pub(crate) fn specs(write: bool, planner: bool) -> Vec<Spec> {
    let mut specs = vec![Spec {
        name: READ,
        description:
            "List, search and read this project's records: streams, roadmap features, specs and docs (frozen and retired too), decisions in every status, flags, concluded delivery reports, benchmarks (current results of what was tested or measured), project rules, this person's own work (sprints, mini-sprints and quick fixes: state, result and patch), and skills you can load. kind context, once per chat: a stream's decisions, features and open flags in short lines, for the stream with that number or of this chat's card. kind lists; kind with number (or name for a skill) reads one; query searches. Long answers come in pages."
                .into(),
        schema: json!({"type":"object","properties":{
            "kind":{"type":"string","enum":["context","stream","feature","document","decision","flag","report","rule","work","skill","benchmark"]},
            "number":{"type":"integer","description":"Read this item in full."},
            "name":{"type":"string","description":"Skill name, with kind skill."},
            "query":{"type":"string","description":"Words to search for, at most 256 bytes."},
            "status":{"type":"string","description":"Filter: a roadmap status; active, later, superseded or obsolete for decisions; open, resolved, reported (fixed or duplicate, waiting for PLN) or unfiled (no stream) for flags; current, frozen, retired, spec or doc for documents; running or finished for work."},
            "page":{"type":"integer","description":"Page of a list or a long text, from 1."}
        },"additionalProperties":false}),
    }];
    if planner {
        specs[0].schema["properties"]["kind"]["enum"]
            .as_array_mut()
            .expect("record kinds")
            .push(json!("clean_up"));
        specs[0].description.push_str(
            " For decision clean-up, read kind skill, name decisions-maintenance first. Then kind clean_up reads the person's list and what they said.",
        );
    } else {
        specs[0].description.push_str(
            " PLN handles decision clean-up and reads kind skill, name decisions-maintenance for the procedure.",
        );
    }
    if write {
        specs.push(Spec {
            name: WRITE,
            description:
                "Change this project's records with the authority of the person whose chat this is. Actions: open_flag (title, body, feature or stream, next, priority), add_to_flag (number; and what changes of note, title, feature, stream, next, priority), resolve_flag (number, note with the proof; duplicate_of for a duplicate; from a role other than PLN it reports the flag and PLN closes it), reopen_flag (number, note), move_feature (number, status), add_feature (title, status, stream, summary, criteria), edit_feature (number; and what changes of title, summary, criteria, stream, blockers), save_document (title, body, document_kind, feature; or number, revision and body to revise; redlines attaches this chat's redline pictures to a spec), record_decision (body: what the person settled, in one line; project true when it is about the whole project, not only the area of this chat's feature), record_preference (body; global true when it holds in all their projects), propose_rule (body: one absolute rule for a project admin to save, only when the person asks for one or an instruction file states one). For flags and documents feature defaults to this chat's feature. Every change shows on this turn."
                    .into(),
            schema: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["open_flag","add_to_flag","resolve_flag","reopen_flag","move_feature","add_feature","edit_feature","save_document","record_decision","record_preference","propose_rule"]},
                "number":{"type":"integer","description":"The flag, feature or document to change."},
                "title":{"type":"string"},
                "body":{"type":"string","description":"Flag details, the whole document in Markdown, or one decision or preference as one line of at most 280 characters."},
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
                "redlines":{"type":"array","items":{"type":"string"},"description":"File names, as in your files folder, of redline pictures that belong with this spec."},
                "revision":{"type":"integer","description":"The revision you read, when you revise a document or a card."},
                "project":{"type":"boolean","description":"With record_decision: it is about the whole project."},
                "global":{"type":"boolean","description":"With record_preference: it holds in all their projects."}
            },"required":["action"],"additionalProperties":false}),
        });
        if planner {
            let tool = specs.last_mut().expect("record write tool");
            tool.description.push_str(
                " clean_up_decisions: read the decisions-maintenance skill with project_records and use the person's confirmed clean-up list.",
            );
            let fields = &mut tool.schema["properties"];
            fields["action"]["enum"]
                .as_array_mut()
                .expect("record actions")
                .push(json!("clean_up_decisions"));
            fields["changes"] = clean_up::schema();
        }
    }
    specs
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
    pub(crate) fn new(grant: Grant, write: bool) -> Self {
        Self {
            grant: Grant {
                step: !write,
                ..grant
            },
            write,
            state: Arc::default(),
        }
    }

    pub(crate) fn specs(&self) -> Vec<Spec> {
        specs(self.write, self.grant.plans_in_chat())
    }

    /// Whether `tool` is one of the offered tools.
    pub(crate) fn handles(&self, tool: &str) -> bool {
        tool == READ || (self.write && tool == WRITE)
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
        eprintln!("Could not save a project record: {}", e.1);
        UNSAVED.to_owned()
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
