//! The daemon's lead tools (`lead_tools`) in an ordinary OpenCode run: one
//! MCP server named `subfloor` in the generated config, carrying exactly the
//! tools the job is entitled to, or no server at all. OpenCode reaches it as
//! it reaches the provider, through the forwarder and the key proxy: the
//! proxy's lead route (`proxy::LEAD_PATH`), opened by an `sfl_` lease for
//! this run only and revoked when the run ends.
//!
//! The route answers the handshake from the fixed tool list itself, so
//! OpenCode can connect while the session opens. Each `tools/call` is handed
//! to the run, which answers it beside the ACP stream exactly as the Claude
//! Code transport does (`lead_tools`): one open research call at a time, a
//! repeated JSON-RPC id answered from the first call, limits and refusals
//! from the shared code. The prompt is withheld until OpenCode has read the
//! tool list through the lease; a call before the prompt, or to a tool this
//! run does not offer, stops the run.
//!
//! Observed with OpenCode 2.6.3: a config server's tools are named
//! `<server>_<tool>`, permissions use those names, `tools/call` carries
//! `_meta: {"ai.opencode/sessionID", "progressToken"}` and no call id, and a
//! call past `timeout.execution` is cancelled with `notifications/cancelled`.
use super::super::{
    Job, Progress,
    lead_tools::{self, Answer, LeadTools},
};
use crate::{
    auth::LOCAL,
    research::{
        mcp::{self, Call, Message},
        tool::{Pending, Reply},
    },
    vault::proxy::{self, ToolServer},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

/// The server's name in the config, and the prefix of its tools' names.
pub(super) const SERVER: &str = "subfloor";
/// Where the lead token lives inside the sandbox; the config names it.
pub(super) const TOKEN_ENV: &str = "SF_TOOLS_TOKEN";
/// Per-call limit: longer than the longest answer, `research_result`
/// waiting its full 240 seconds.
const TIMEOUT_MS: u64 = 300_000;
/// Lease lifetime beyond the turn timeout.
const MARGIN: Duration = Duration::from_secs(60);
/// Only a broken harness gets here.
const MAX_MESSAGES: usize = 10_000;
/// A Subfloor tool call this run was not offered.
pub(super) const UNOFFERED: &str = "OpenCode called a Subfloor tool this chat does not offer.";
/// OpenCode did not read the server's tool list before the prompt.
pub(super) const UNCONNECTED: &str = "OpenCode did not connect the Subfloor tools.";
/// The generated config did not hold the requested tools, or a tool ran
/// before the prompt.
pub(super) const POSTURE: &str = "OpenCode did not confirm the requested tool permissions.";
const REFUSED_LEASE: &str =
    "The vault key proxy refused this run. Restart Subfloor to use OpenCode";

/// OpenCode opens a session without waiting for its servers, so on a busy
/// computer the tool list is read some moments later. Give it those.
pub(super) async fn connected(lease: &proxy::Lease) -> bool {
    const PATIENCE: Duration = Duration::from_secs(20);
    let until = tokio::time::Instant::now() + PATIENCE;
    while !lease.listed() && tokio::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    lease.listed()
}

/// OpenCode's name for the server's `tool`.
pub(super) fn tool_name(tool: &str) -> String {
    format!("{SERVER}_{tool}")
}

enum Request {
    /// A `tools/call` and where its answer goes.
    Call(Call, oneshot::Sender<Value>),
    /// `notifications/cancelled` for this JSON-RPC id.
    Cancel(Value),
}

/// What the key proxy's lead route answers through.
struct Server {
    tools: Value,
    calls: mpsc::Sender<Request>,
}

impl ToolServer for Server {
    fn answer(&self, message: Value) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + '_>> {
        Box::pin(async move {
            if message["method"] == "notifications/cancelled" && message.get("id").is_none() {
                let id = message["params"]["requestId"].clone();
                let _ = self.calls.send(Request::Cancel(id)).await;
                return None;
            }
            match mcp::parse(message, SERVER, || self.tools.clone(), |_| true) {
                Message::Answer(answer) => answer,
                Message::Call(call) => {
                    let id = call.id.clone();
                    let refused = || mcp::tool_result(id.clone(), lead_tools::REFUSED, true);
                    let (tx, rx) = oneshot::channel();
                    if self.calls.send(Request::Call(call, tx)).await.is_err() {
                        return Some(refused());
                    }
                    // Dropped unanswered when the call is cancelled or the
                    // turn ends.
                    Some(rx.await.unwrap_or_else(|_| refused()))
                }
            }
        })
    }
}

/// The open call: its JSON-RPC id, where the answer goes, and the answer.
struct Open {
    rpc: Value,
    reply: oneshot::Sender<Value>,
    pending: Pending,
}

/// The lead tools of one OpenCode run.
pub(super) struct Daemon {
    tools: LeadTools,
    names: Vec<String>,
    /// Held while the lease is: the route reaches it through a weak link.
    server: Option<Arc<Server>>,
    lease: Option<proxy::Lease>,
    calls: Option<mpsc::Receiver<Request>>,
    seen: HashSet<String>,
    messages: usize,
    open: Option<Open>,
}

impl Daemon {
    pub(super) fn new(job: &Job) -> Self {
        let tools = LeadTools::new(job);
        let names = tools.names().into_iter().map(tool_name).collect();
        Self {
            tools,
            names,
            server: None,
            lease: None,
            calls: None,
            seen: HashSet::new(),
            messages: 0,
            open: None,
        }
    }

    /// Whether the run gets the server.
    pub(super) fn offered(&self) -> bool {
        self.tools.any()
    }

    /// Mint this run's lead lease, owner runs only. Nothing when the job is
    /// entitled to no tool.
    pub(super) fn open(&mut self, timeout: Duration) -> Result<()> {
        if !self.offered() {
            return Ok(());
        }
        let tools = self.listing();
        let (calls, received) = mpsc::channel(8);
        let server = Arc::new(Server { tools, calls });
        let weak = Arc::downgrade(&server);
        let lease = proxy::lead_lease(LOCAL, weak, timeout + MARGIN).context(REFUSED_LEASE)?;
        self.server = Some(server);
        self.lease = Some(lease);
        self.calls = Some(received);
        Ok(())
    }

    /// The server's tool list, as `tools/list` returns it.
    fn listing(&self) -> Value {
        self.tools
            .specs()
            .into_iter()
            .map(|s| json!({"name":s.name,"description":s.description,"inputSchema":s.schema}))
            .collect()
    }

    /// The lead token for the sandbox's environment.
    pub(super) fn token(&self) -> Option<&str> {
        self.lease.as_ref().map(|l| l.token().expose())
    }

    /// Add the server to an ordinary run's config: allow exactly the offered
    /// tools, no MCP server but this one, Code Mode off. A run offered no
    /// tool keeps its config unchanged.
    pub(super) fn configure(&self, cfg: &mut Value) {
        if !self.offered() {
            return;
        }
        let rule = |action: &str, resource: &str, effect: &str| json!({"action":action,"resource":resource,"effect":effect});
        if let Some(permissions) = cfg["permissions"].as_array_mut() {
            permissions.extend(self.names.iter().map(|n| rule(n, "*", "allow")));
            permissions.push(rule("execute", "*", "deny"));
        }
        if let Some(policies) = cfg["policies"].as_array_mut() {
            policies.extend([
                rule("mcp.use", "*", "deny"),
                rule("mcp.use", SERVER, "allow"),
            ]);
        }
        cfg["mcp"] = json!({"servers": {SERVER: {
            "type": "remote",
            "url": format!("http://{}{}", proxy::AUTHORITY, proxy::LEAD_PATH),
            "headers": {"Authorization": format!("Bearer {{env:{TOKEN_ENV}}}")},
            "codemode": false,
            "timeout": {"execution": TIMEOUT_MS},
        }}});
    }

    /// The config read back holds the ordinary run's posture `base` plus
    /// exactly the offered tools and their one server, or is `base` itself.
    pub(super) fn confirm(&self, written: &Value, base: &Value) -> bool {
        let mut expected = base.clone();
        self.configure(&mut expected);
        if *written != expected {
            return false;
        }
        if !self.offered() {
            return written.get("mcp").is_none();
        }
        let open = |cfg: &Value| -> HashSet<(String, String)> {
            cfg["permissions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["effect"] != "deny")
                .filter_map(|r| Some((r["action"].as_str()?.into(), r["effect"].as_str()?.into())))
                .collect()
        };
        let mut allowed = open(base);
        allowed.extend(self.names.iter().map(|n| (n.clone(), "allow".to_owned())));
        let servers = &written["mcp"]["servers"];
        let server = &servers[SERVER];
        open(written) == allowed
            && servers.as_object().is_some_and(|s| s.len() == 1)
            && server["type"] == "remote"
            && server["codemode"] == false
            && server["url"] == format!("http://{}{}", proxy::AUTHORITY, proxy::LEAD_PATH)
    }

    /// Before the prompt: OpenCode read the tool list through this run's
    /// lease, and called nothing yet.
    pub(super) async fn ready(&mut self) -> Result<()> {
        let listed = match &self.lease {
            Some(lease) => connected(lease).await,
            None => false,
        };
        self.settle(listed)
    }

    fn settle(&mut self, listed: bool) -> Result<()> {
        let Some(calls) = &mut self.calls else {
            return Ok(());
        };
        ensure!(listed, UNCONNECTED);
        while let Ok(request) = calls.try_recv() {
            ensure!(matches!(request, Request::Cancel(_)), POSTURE);
        }
        Ok(())
    }

    /// A tool call in the ACP stream must be an offered Subfloor tool if it
    /// names one.
    pub(super) fn screen(&self, frame: &Value) -> Result<()> {
        let update = &frame["params"]["update"];
        if frame["method"] == "session/update" && update["sessionUpdate"] == "tool_call" {
            let name = update["name"].as_str().unwrap_or_default();
            ensure!(
                !name.starts_with(&tool_name("")) || self.names.iter().any(|n| n == name),
                UNOFFERED
            );
        }
        Ok(())
    }

    /// The prompt ended; OpenCode waits for no tool answer. A started
    /// research run keeps going.
    pub(super) fn abandon(&mut self) {
        self.open = None;
    }

    /// Answer the next call, finish the open one, or drop it when OpenCode
    /// cancelled it. Pending forever without a server. Cancel safe: every
    /// step after a wake is synchronous.
    pub(super) async fn serve(&mut self, progress: &Progress) -> Result<()> {
        let Some(calls) = &mut self.calls else {
            return std::future::pending().await;
        };
        enum Event {
            Done(Reply),
            Gone,
            Request(Option<Request>),
        }
        let event = match &mut self.open {
            // A cancellation or a refusal goes before the open answer.
            Some(open) => tokio::select! {
                biased;
                request = calls.recv() => Event::Request(request),
                () = open.reply.closed() => Event::Gone,
                reply = &mut open.pending => Event::Done(reply),
            },
            None => Event::Request(calls.recv().await),
        };
        match event {
            Event::Done(reply) => {
                let open = self.open.take().expect("an open call");
                let _ = open
                    .reply
                    .send(mcp::tool_result(open.rpc, &reply.text, !reply.ok));
            }
            Event::Gone => self.open = None,
            Event::Request(None) => return std::future::pending().await,
            Event::Request(Some(Request::Cancel(id))) => {
                if self.open.as_ref().is_some_and(|o| o.rpc == id) {
                    self.open = None;
                }
            }
            Event::Request(Some(Request::Call(call, reply))) => {
                self.messages += 1;
                ensure!(
                    self.messages <= MAX_MESSAGES,
                    "Too many OpenCode tool requests"
                );
                ensure!(self.tools.handles(&call.name), UNOFFERED);
                // OpenCode names no call; its JSON-RPC ids are unique within
                // the process, so a repeated id is a replay.
                let key = format!("rpc:{}", call.id);
                let fresh = self.seen.insert(key.clone());
                let busy = self.open.is_some();
                match self
                    .tools
                    .call(&call.name, &key, call.arguments, fresh, busy, progress)?
                {
                    Answer::Ready(r) => {
                        let _ = reply.send(mcp::tool_result(call.id, &r.text, !r.ok));
                    }
                    Answer::Pending(pending) => {
                        self.open = Some(Open {
                            rpc: call.id,
                            reply,
                            pending,
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
