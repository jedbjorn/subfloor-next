//! The daemon's own tools for a lead turn: the manual lookup
//! (`subfloor_docs`) and research (`research`, `research_result`). Which
//! tools a job gets, their definitions, limits, refusals and replies live
//! here and in `documentation` and `research::tool`; a harness only
//! carries the calls (Codex dynamic tools, Claude Code SDK MCP).
use super::{Job, Progress, documentation};
use crate::research::tool::{self, Pending, Reply, Turn};
use anyhow::{Result, ensure};
use serde_json::Value;

/// The answer to a call that is still open, or to one that never was.
pub(crate) const REFUSED: &str = "Duplicate or simultaneous tool request refused.";
/// Calls of one kind a turn may make, refused ones included.
const MAX_REQUESTS: usize = 32;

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
    docs_requests: usize,
    research_requests: usize,
}

impl LeadTools {
    /// Exactly the tools `job` is entitled to: the manual wherever
    /// `documentation::enabled`, research wherever `research::tool::offered`.
    pub(crate) fn new(job: &Job) -> Self {
        Self {
            docs: documentation::enabled(job),
            research: tool::offered(job).map(Turn::new),
            docs_requests: 0,
            research_requests: 0,
        }
    }

    pub(crate) fn any(&self) -> bool {
        self.docs || self.research.is_some()
    }

    /// The offered tools in a fixed order: the manual, then research.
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
        specs
    }

    pub(crate) fn names(&self) -> Vec<&'static str> {
        self.specs().into_iter().map(|s| s.name).collect()
    }

    /// Whether `tool` is one of the offered tools.
    pub(crate) fn handles(&self, tool: &str) -> bool {
        (self.docs && tool == documentation::NAME)
            || (self.research.is_some() && Turn::handles(&Value::from(tool)))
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
            return Ok(Answer::Ready(match result {
                Ok(text) => Reply { ok: true, text },
                Err(text) => Reply {
                    ok: false,
                    text: text.to_owned(),
                },
            }));
        }
        let turn = self
            .research
            .as_ref()
            .filter(|_| Turn::handles(&Value::from(name)));
        let Some(turn) = turn else {
            return Ok(Answer::Ready(Reply {
                ok: false,
                text: REFUSED.to_owned(),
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
            })
        } else {
            progress.note("Researching on the web");
            Answer::Pending(turn.call(name, call, args))
        })
    }
}

#[cfg(test)]
pub(super) mod tests;
