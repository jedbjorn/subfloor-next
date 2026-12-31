//! The daemon's own tools for a lead turn: the manual lookup
//! (`subfloor_docs`), research (`research`, `research_result`), the
//! project's records (`project_records`, `update_project_record`) and its
//! other machines (`run_on_machine`, `machine_output`, `test_box`) and
//! scoped subagents (`delegate_subagent`) or preset advice (`consult_helper`). Which
//! tools a job gets, their definitions, limits, refusals and replies live
//! here and in `documentation`, `research::tool`, `records`,
//! `environments::broker` and `helpers`; the owner's browser
//! (`operator_browser`) and questions to the person (`sf_question`) come
//! last. Each turn may have several calls open at once (`Open`).
//! A harness only carries the calls (Codex dynamic tools, Claude Code SDK MCP,
//! OpenCode's MCP server on the key proxy).
use super::{Job, Progress, documentation};
use crate::{
    environments::broker,
    helpers, marks, operator_browser, questions, records,
    research::tool::{self, Pending, Reply, Turn},
};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::task::{Context, Poll};

/// The answer to a repeated call, or to a tool that was never offered.
pub(crate) const REFUSED: &str = "Duplicate tool request refused.";
/// No limit on the work: a harness calling this often in one turn is broken.
/// Refused and replayed calls count.
const MAX_REQUESTS: usize = 2000;

/// One tool as every transport describes it.
pub(crate) struct Spec {
    pub name: &'static str,
    pub description: String,
    pub schema: Value,
}

pub(crate) enum Answer {
    Ready(Reply),
    /// A research call: poll it beside the harness's own events and drop it
    /// when the turn ends; a started run keeps going.
    Pending(Pending),
}

/// The open calls of a turn, each with what its transport needs to answer.
pub(crate) struct Open<T> {
    calls: Vec<(T, Pending)>,
    done: Vec<(T, Reply)>,
}

impl<T> Default for Open<T> {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            done: Vec::new(),
        }
    }
}

impl<T> Open<T> {
    pub(crate) fn push(&mut self, call: T, pending: Pending) {
        self.calls.push((call, pending));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.done.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.calls.clear();
        self.done.clear();
    }

    /// Drop the calls the harness no longer waits for.
    pub(crate) fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.calls.retain(|(call, _)| keep(call));
        self.done.retain(|(call, _)| keep(call));
    }

    pub(crate) fn any(&self, call: impl Fn(&T) -> bool) -> bool {
        self.calls.iter().any(|(open, _)| call(open))
            || self.done.iter().any(|(open, _)| call(open))
    }

    /// The next finished call. Never ready while none is open. Cancel safe.
    pub(crate) async fn next(&mut self) -> (T, Reply) {
        if let Some(done) = self.done.pop() {
            return done;
        }
        std::future::poll_fn(|cx| self.poll(cx)).await
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<(T, Reply)> {
        for i in 0..self.calls.len() {
            if let Poll::Ready(reply) = self.calls[i].1.as_mut().poll(cx) {
                return Poll::Ready((self.calls.swap_remove(i).0, reply));
            }
        }
        Poll::Pending
    }

    /// Wait for a host operation while the open calls go on: one of them can
    /// hold the run's lock that the operation needs.
    pub(crate) async fn alongside<O>(&mut self, operation: impl Future<Output = O>) -> O {
        tokio::pin!(operation);
        std::future::poll_fn(|cx| {
            if let Poll::Ready(outcome) = operation.as_mut().poll(cx) {
                return Poll::Ready(outcome);
            }
            while let Poll::Ready(done) = self.poll(cx) {
                self.done.push(done);
            }
            Poll::Pending
        })
        .await
    }
}

/// The tools one lead turn was offered and what it has used of them.
pub(crate) struct LeadTools {
    docs: bool,
    research: Option<Turn>,
    records: Option<records::Turn>,
    machines: Option<broker::Turn>,
    helpers: Option<helpers::Turn>,
    browser: Option<operator_browser::Turn>,
    /// A chat's closing turn: the tools stay listed and answer nothing.
    closing: bool,
    /// Where the last chat stopped, when it was still being written down.
    late: Option<crate::position::Late>,
    questions: Option<questions::Turn>,
    marks: Option<marks::Turn>,
    docs_requests: usize,
    requests: usize,
}

impl LeadTools {
    /// Exactly the tools `job` is entitled to: the manual wherever
    /// `documentation::enabled`, research wherever `research::tool::offered`,
    /// the project's records wherever `records::offered`, its other
    /// machines wherever `broker::offered`, another model's advice wherever
    /// `helpers::offered`.
    pub(crate) fn new(job: &Job) -> Self {
        Self {
            docs: documentation::enabled(job),
            research: tool::offered(job).map(Turn::new),
            records: records::offered(job).map(|(grant, write)| records::Turn::new(grant, write)),
            machines: broker::offered(job).map(broker::Turn::new),
            helpers: helpers::offered(job).map(|grant| helpers::Turn::new(job, grant)),
            browser: operator_browser::offered(job).map(operator_browser::Turn::new),
            closing: job.closing,
            late: records::offered(job)
                .filter(|(_, write)| *write)
                .map(|(grant, _)| grant.late()),
            questions: questions::offered(job).map(questions::Turn::new),
            marks: marks::Turn::of(job),
            docs_requests: 0,
            requests: 0,
        }
    }

    pub(crate) fn any(&self) -> bool {
        self.docs
            || self.research.is_some()
            || self.records.is_some()
            || self.machines.is_some()
            || self.helpers.is_some()
            || self.browser.is_some()
            || self.questions.is_some()
            || self.marks.is_some()
    }

    /// The offered tools in a fixed order: the manual, research, records,
    /// machines.
    pub(crate) fn specs(&self) -> Vec<Spec> {
        let mut specs = Vec::new();
        if self.docs {
            specs.push(Spec {
                name: documentation::NAME,
                description: documentation::description(),
                schema: documentation::schema(),
            });
        }
        if self.research.is_some() {
            specs.extend(tool::specs().into_iter().map(|s| Spec {
                name: s.name,
                description: s.description.to_owned(),
                schema: s.schema,
            }));
        }
        if let Some(records) = &self.records {
            specs.extend(records.specs().into_iter().map(|s| Spec {
                name: s.name,
                description: s.description,
                schema: s.schema,
            }));
        }
        if let Some(machines) = &self.machines {
            specs.extend(machines.specs().into_iter().map(|s| Spec {
                name: s.name,
                description: s.description.to_owned(),
                schema: s.schema,
            }));
        }
        if self.helpers.is_some() {
            specs.push(Spec {
                name: helpers::DELEGATE,
                description: format!("{} Queue a scoped assignment. Pass only the id to wait for the result. Check it yourself. Keep the lead model unless directed otherwise.", helpers::DIRECTION),
                schema: helpers::Turn::assignment(),
            });
        }
        if let Some(helpers) = self.helpers.as_ref().filter(|h| h.registers_presets()) {
            specs.push(Spec {
                name: helpers::TOOL,
                description: helpers.description(),
                schema: helpers.schema(),
            });
        }
        if self.browser.is_some() {
            specs.push(Spec {
                name: operator_browser::NAME,
                description: operator_browser::description().to_owned(),
                schema: operator_browser::schema(),
            });
        }
        if self.questions.is_some() {
            specs.push(Spec {
                name: questions::TOOL,
                description: questions::DESCRIPTION.to_owned(),
                schema: questions::schema(),
            });
        }
        if self.marks.is_some() {
            specs.push(Spec {
                name: marks::TOOL,
                description: marks::DESCRIPTION.to_owned(),
                schema: marks::schema(),
            });
        }
        specs
    }

    pub(crate) fn names(&self) -> Vec<&'static str> {
        self.specs().into_iter().map(|s| s.name).collect()
    }

    /// Whether `tool` is one of the offered tools.
    pub(crate) fn handles(&self, tool: &str) -> bool {
        (self.docs && tool == documentation::NAME)
            || (self.research.is_some() && Turn::handles(&Value::from(tool)))
            || self.records.as_ref().is_some_and(|r| r.handles(tool))
            || self.machines.as_ref().is_some_and(|m| m.handles(tool))
            || (self.helpers.is_some() && tool == helpers::DELEGATE)
            || (self.helpers.as_ref().is_some_and(|h| h.presets()) && tool == helpers::TOOL)
            || (self.browser.is_some() && tool == operator_browser::NAME)
            || (self.questions.is_some() && tool == questions::TOOL)
            || (self.marks.is_some() && tool == marks::TOOL)
    }

    /// Answer one call of an offered tool. `fresh` is false for a call id
    /// seen before in this turn, which gets its first answer again. Err once
    /// the harness has kept calling well past any use.
    pub(crate) fn call(
        &mut self,
        name: &str,
        call: &str,
        args: Value,
        fresh: bool,
        progress: &Progress,
    ) -> Result<Answer> {
        self.requests += 1;
        ensure!(self.requests <= MAX_REQUESTS, "Too many tool requests");
        if self.closing {
            return Ok(Answer::Ready(Reply {
                ok: false,
                text: crate::position::REFUSED.to_owned(),
                images: Vec::new(),
            }));
        }
        Ok(
            match (self.answer(name, call, args, fresh, progress), &self.late) {
                (Answer::Pending(answer), Some(late)) => Answer::Pending(late.after(answer)),
                (answer, _) => answer,
            },
        )
    }

    fn answer(
        &mut self,
        name: &str,
        call: &str,
        args: Value,
        fresh: bool,
        progress: &Progress,
    ) -> Answer {
        if name == documentation::NAME && self.docs {
            self.docs_requests += 1;
            let result = if !fresh {
                Err(REFUSED)
            } else {
                documentation::lookup(&args)
            };
            if let Ok(text) = &result {
                progress.note("Reading the Subfloor guides");
                // A server-written reply enters the agent's context too.
                progress.exposure(
                    documentation::NAME,
                    crate::vault::detect::Direction::Host,
                    "",
                    text,
                );
            }
            return Answer::Ready(Reply {
                ok: result.is_ok(),
                text: result.unwrap_or_else(str::to_owned),
                images: Vec::new(),
            });
        }
        if let Some(records) = self.records.as_ref().filter(|r| r.handles(name)) {
            if !fresh {
                return Answer::Ready(records.replay(call));
            }
            progress.note(if name == records::WRITE {
                "Updating project records"
            } else {
                "Reading project records"
            });
            return Answer::Pending(records.call(name, call, args));
        }
        if let Some(machines) = self.machines.as_ref().filter(|m| m.handles(name)) {
            if !fresh {
                return Answer::Ready(machines.replay(call));
            }
            progress.note(&machines.line(name, &args));
            return Answer::Pending(machines.call(name, call, args));
        }
        if let Some(helpers) = self
            .helpers
            .as_ref()
            .filter(|h| name == helpers::DELEGATE || (name == helpers::TOOL && h.presets()))
        {
            if !fresh {
                return Answer::Ready(helpers.replay(call));
            }
            progress.note("Coordinating subagents");
            return Answer::Pending(helpers.call(name, call, args, &progress.readings));
        }
        if let Some(browser) = (self.browser.as_ref()).filter(|_| name == operator_browser::NAME) {
            if !fresh {
                return Answer::Ready(browser.replay(call));
            }
            progress.note("Using your browser");
            return Answer::Pending(browser.call(call, args));
        }
        if let Some(questions) = self.questions.as_ref().filter(|_| name == questions::TOOL) {
            if !fresh {
                return Answer::Ready(questions.replay(call));
            }
            progress.note("Asking you a question");
            return Answer::Pending(questions.call(call, args));
        }
        if let Some(marks) = self.marks.as_ref().filter(|_| name == marks::TOOL) {
            if !fresh {
                return Answer::Ready(marks.replay(call));
            }
            progress.note("Marking the result");
            return Answer::Pending(marks.call(call, args));
        }
        let tool = Value::from(name);
        if let Some(turn) = self.research.as_ref().filter(|_| Turn::handles(&tool)) {
            if !fresh {
                return Answer::Ready(turn.replay(call));
            }
            progress.note("Researching on the web");
            return Answer::Pending(turn.call(name, call, args));
        }
        Answer::Ready(Reply {
            ok: false,
            text: REFUSED.to_owned(),
            images: Vec::new(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
