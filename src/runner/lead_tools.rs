//! The daemon's own tools for a lead turn: the manual lookup
//! (`subfloor_docs`), research (`research`, `research_result`), the
//! project's records (`project_records`, `update_project_record`) and its
//! other machines (`run_on_machine`, `machine_output`, `test_box`). Which
//! tools a job gets, their definitions, limits, refusals and replies live
//! here and in `documentation`, `research::tool`, `records` and
//! `environments::broker`; the owner's browser (`operator_browser`) comes
//! last. A harness only carries the calls (Codex dynamic tools, Claude Code SDK MCP,
//! OpenCode's MCP server on the key proxy).
use super::{Job, Progress, documentation};
use crate::{
    environments::broker,
    operator_browser, records,
    research::tool::{self, Pending, Reply, Turn},
};
use anyhow::{Result, ensure};
use serde_json::Value;

/// The answer to a call that is still open, or to one that never was.
pub(crate) const REFUSED: &str = "Duplicate or simultaneous tool request refused.";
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

/// The tools one lead turn was offered and what it has used of them.
pub(crate) struct LeadTools {
    docs: bool,
    research: Option<Turn>,
    records: Option<records::Turn>,
    machines: Option<broker::Turn>,
    browser: Option<operator_browser::Turn>,
    docs_requests: usize,
    research_requests: usize,
    records_requests: usize,
}

impl LeadTools {
    /// Exactly the tools `job` is entitled to: the manual wherever
    /// `documentation::enabled`, research wherever `research::tool::offered`,
    /// the project's records wherever `records::offered`, its other
    /// machines wherever `broker::offered`.
    pub(crate) fn new(job: &Job) -> Self {
        Self {
            docs: documentation::enabled(job),
            research: tool::offered(job).map(Turn::new),
            records: records::offered(job).map(|(grant, write)| records::Turn::new(grant, write)),
            machines: broker::offered(job).map(|(grant, boxes)| broker::Turn::new(grant, boxes)),
            browser: operator_browser::offered(job).map(operator_browser::Turn::new),
            docs_requests: 0,
            research_requests: 0,
            records_requests: 0,
        }
    }

    pub(crate) fn any(&self) -> bool {
        self.docs
            || self.research.is_some()
            || self.records.is_some()
            || self.machines.is_some()
            || self.browser.is_some()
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
        if self.browser.is_some() {
            specs.push(Spec {
                name: operator_browser::NAME,
                description: operator_browser::description().to_owned(),
                schema: operator_browser::schema(),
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
            || (self.browser.is_some() && tool == operator_browser::NAME)
    }

    /// Answer one call of an offered tool. `fresh` is false for a call id
    /// seen before in this turn; `busy` while another call is still open.
    /// Err once the harness has kept calling well past the limits.
    pub(crate) fn call(
        &mut self,
        name: &str,
        call: &str,
        args: Value,
        fresh: bool,
        busy: bool,
        progress: &Progress,
    ) -> Result<Answer> {
        if name == documentation::NAME && self.docs {
            self.docs_requests += 1;
            ensure!(
                self.docs_requests <= MAX_REQUESTS,
                "Too many guide requests"
            );
            let result = if !fresh || busy {
                Err(REFUSED)
            } else if self.docs_requests > documentation::LIMIT {
                Err(documentation::LIMITED)
            } else {
                documentation::lookup(&args)
            };
            if result.is_ok() {
                progress.note("Reading the Subfloor guides");
            }
            if let Ok(text) = &result {
                // A server-written reply enters the agent's context too.
                progress.exposure(
                    documentation::NAME,
                    crate::vault::detect::Direction::Host,
                    "",
                    text,
                );
            }
            return Ok(Answer::Ready(match result {
                Ok(text) => Reply {
                    ok: true,
                    text,
                    images: Vec::new(),
                },
                Err(text) => Reply {
                    ok: false,
                    text: text.to_owned(),
                    images: Vec::new(),
                },
            }));
        }
        if let Some(records) = self.records.as_ref().filter(|r| r.handles(name)) {
            self.records_requests += 1;
            ensure!(
                self.records_requests <= MAX_REQUESTS,
                "Too many project record requests"
            );
            // A replayed call gets its first answer; one tool call at a time.
            return Ok(if !fresh {
                Answer::Ready(records.replay(call))
            } else if busy {
                Answer::Ready(Reply {
                    ok: false,
                    text: REFUSED.to_owned(),
                    images: Vec::new(),
                })
            } else {
                progress.note(if name == records::WRITE {
                    "Updating project records"
                } else {
                    "Reading project records"
                });
                Answer::Pending(records.call(name, call, args))
            });
        }
        // As many commands as the work needs, one call at a time.
        if let Some(machines) = self.machines.as_ref().filter(|m| m.handles(name)) {
            return Ok(if !fresh {
                Answer::Ready(machines.replay(call))
            } else if busy {
                Answer::Ready(Reply {
                    ok: false,
                    text: REFUSED.to_owned(),
                    images: Vec::new(),
                })
            } else {
                progress.note(&machines.line(name, &args));
                Answer::Pending(machines.call(name, call, args))
            });
        }
        if let Some(browser) = self
            .browser
            .as_ref()
            .filter(|_| name == operator_browser::NAME)
        {
            return Ok(if !fresh {
                Answer::Ready(browser.replay(call))
            } else if busy {
                Answer::Ready(Reply {
                    ok: false,
                    text: REFUSED.to_owned(),
                    images: Vec::new(),
                })
            } else {
                progress.note("Using your browser");
                Answer::Pending(browser.call(call, args))
            });
        }
        let turn = self
            .research
            .as_ref()
            .filter(|_| Turn::handles(&Value::from(name)));
        let Some(turn) = turn else {
            return Ok(Answer::Ready(Reply {
                ok: false,
                text: REFUSED.to_owned(),
                images: Vec::new(),
            }));
        };
        self.research_requests += 1;
        ensure!(
            self.research_requests <= MAX_REQUESTS,
            "Too many research tool requests"
        );
        // A replayed call gets its first answer; one tool call at a time.
        Ok(if !fresh {
            Answer::Ready(turn.replay(call))
        } else if busy {
            Answer::Ready(Reply {
                ok: false,
                text: REFUSED.to_owned(),
                images: Vec::new(),
            })
        } else {
            progress.note("Researching on the web");
            Answer::Pending(turn.call(name, call, args))
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
