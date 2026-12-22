//! The daemon's lead tools (`lead_tools`) in an ordinary Claude Code run:
//! one SDK MCP server (`sdk`) named `subfloor`, carrying exactly the tools
//! the job is entitled to, or no server at all. The host answers the
//! server's messages and the permission requests for its tools itself, as
//! Codex answers its dynamic tools; every other permission path is
//! unchanged.
use super::{
    super::{
        Job, Progress,
        lead_tools::{Answer, LeadTools},
        process::Interactive,
    },
    POSTURE, sdk,
};
use crate::{
    environments::broker,
    research::{
        mcp::{self, Message},
        tool::Pending,
    },
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) const SERVER: &str = "subfloor";
/// A Subfloor tool call or permission request this run was not offered.
pub(super) const UNOFFERED: &str = "Claude Code called a Subfloor tool this chat does not offer.";
/// `initialize` with the server was refused.
pub(super) const UNCONNECTED: &str = "Claude Code did not connect the Subfloor tools.";
/// Model turns for a one-shot DevOps turn that has tools: room for every
/// call the limits allow and the answer.
pub(super) const TOOL_TURNS: &str = "40";
const MAX_MESSAGES: usize = 256;

/// The open call: its control request id, JSON-RPC id and pending answer.
type Open = (Value, Value, Pending);

pub(super) struct Daemon {
    tools: LeadTools,
    names: Vec<String>,
    seen: HashSet<String>,
    messages: usize,
    open: Option<Open>,
}

impl Daemon {
    pub(super) fn new(job: &Job) -> Self {
        let tools = LeadTools::new(job);
        let names = tools
            .names()
            .into_iter()
            .map(|t| sdk::tool_name(SERVER, t))
            .collect();
        Self {
            tools,
            names,
            seen: HashSet::new(),
            messages: 0,
            open: None,
        }
    }

    /// Whether the run gets the server.
    pub(super) fn offered(&self) -> bool {
        self.tools.any()
    }

    /// The CLI's names for the offered tools.
    pub(super) fn names(&self) -> &[String] {
        &self.names
    }

    /// `init`'s `mcp_servers` for this run.
    pub(super) fn servers(&self) -> Value {
        if self.offered() {
            sdk::listed(SERVER)
        } else {
            json!([])
        }
    }

    /// `--settings` for this run: allow rules for the daemon tools, so no
    /// permission mode asks the user or refuses them.
    /// `allow` adds built-in tools that run without asking (Full access).
    pub(super) fn settings(&self, allow: &[&str]) -> String {
        let mut settings = json!({"disableAllHooks":true,"autoMemoryEnabled":false});
        let mut rules: Vec<String> = allow.iter().map(|t| (*t).to_owned()).collect();
        if self.offered() {
            rules.extend(self.names.iter().cloned());
        }
        if !rules.is_empty() {
            settings["permissions"] = json!({ "allow": rules });
        }
        settings.to_string()
    }

    /// The control request id of the open call, if any.
    pub(super) fn open_id(&self) -> Option<&Value> {
        self.open.as_ref().map(|(id, _, _)| id)
    }

    pub(super) fn busy(&self) -> bool {
        self.open.is_some()
    }

    /// The CLI cancelled the open call; a started research run keeps going.
    pub(super) fn cancel(&mut self, id: &Value) {
        if self.open_id() == Some(id) {
            self.open = None;
        }
    }

    /// The interrupted message ended; the CLI waits for no tool answer.
    pub(super) fn abandon(&mut self) {
        self.open = None;
    }

    /// Wait for the open call, then the control response that answers it.
    pub(super) async fn finished(&mut self) -> Value {
        let (_, _, pending) = self.open.as_mut().expect("an open call");
        let reply = pending.await;
        let (id, rpc, _) = self.open.take().expect("an open call");
        sdk::mcp_reply(&id, Some(mcp::tool_result(rpc, &reply.text, !reply.ok)))
    }

    fn list(&self) -> Value {
        self.tools
            .specs()
            .into_iter()
            .map(|s| json!({"name":s.name,"description":s.description,"inputSchema":s.schema}))
            .collect()
    }

    /// Answer a control request that belongs to the daemon tools: any
    /// `mcp_message`, and permission requests for MCP tools. False for
    /// everything else. `confirmed` once `init` showed the posture; no tool
    /// runs before.
    pub(super) async fn control(
        &mut self,
        session: &mut Interactive,
        event: &Value,
        confirmed: bool,
        progress: &Progress,
    ) -> Result<bool> {
        let id = &event["request_id"];
        let request = &event["request"];
        match request["subtype"].as_str() {
            Some("mcp_message") => {
                ensure!(
                    self.offered() && request["server_name"] == SERVER,
                    UNOFFERED
                );
                self.messages += 1;
                ensure!(
                    self.messages <= MAX_MESSAGES,
                    "Too many Claude tool requests"
                );
                let tools = || self.list();
                let call = match mcp::parse(request["message"].clone(), SERVER, tools, |_| true) {
                    Message::Answer(answer) => {
                        session.send(&sdk::mcp_reply(id, answer)).await?;
                        return Ok(true);
                    }
                    Message::Call(call) => call,
                };
                // A machine takes as many commands as the work needs.
                if broker::named(&call.name) {
                    self.messages -= 1;
                }
                ensure!(confirmed, POSTURE);
                ensure!(self.tools.handles(&call.name), UNOFFERED);
                // The CLI names its tool use; a forged or missing one falls
                // back to the JSON-RPC id, unique within this process.
                let key = call.meta["claudecode/toolUseId"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
                    .map_or_else(|| format!("rpc:{}", call.id), str::to_owned);
                let fresh = self.seen.insert(key.clone());
                let busy = self.busy();
                match self
                    .tools
                    .call(&call.name, &key, call.arguments, fresh, busy, progress)?
                {
                    Answer::Ready(reply) => {
                        let result = mcp::tool_result(call.id, &reply.text, !reply.ok);
                        session.send(&sdk::mcp_reply(id, Some(result))).await?;
                    }
                    Answer::Pending(pending) => self.open = Some((id.clone(), call.id, pending)),
                }
                Ok(true)
            }
            Some("can_use_tool")
                if request["tool_name"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("mcp__")) =>
            {
                ensure!(confirmed, POSTURE);
                let tool = request["tool_name"].as_str().unwrap_or_default();
                let server = &request["mcp_server"]["name"];
                ensure!(
                    self.names.iter().any(|n| n == tool) && (server.is_null() || server == SERVER),
                    UNOFFERED
                );
                let allow = json!({"behavior":"allow","updatedInput":request["input"]});
                session.send(&sdk::respond(id, allow)).await?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// `init`'s `tools` show exactly the offered daemon tools among the
    /// MCP tools.
    pub(super) fn listed(&self, event: &Value) -> bool {
        let mut mcp: Vec<&str> = event["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|t| t.starts_with("mcp__"))
            .collect();
        mcp.sort_unstable();
        let mut names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        names.sort_unstable();
        event["mcp_servers"] == self.servers() && mcp == names
    }
}

/// The handshake before the first message: only the server's own
/// `initialize` and `tools/list` can be answered.
pub(super) struct Early<'a> {
    pub daemon: &'a mut Daemon,
    pub progress: &'a Progress,
}

impl sdk::Controls for Early<'_> {
    async fn control(&mut self, session: &mut Interactive, event: &Value) -> Result<()> {
        if !self
            .daemon
            .control(session, event, false, self.progress)
            .await?
        {
            session
                .send(&sdk::unsupported(&event["request_id"]))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
