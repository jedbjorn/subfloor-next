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
    lead_tools::{self, Answer, LeadTools, Open},
};
use super::{outside, sandbox::PROXY};
use crate::{
    research::{
        mcp::{self, Call, Message},
        tool::Reply,
    },
    vault::proxy::{self, ToolServer},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

/// The server's name in the config, and the prefix of its tools' names.
pub(super) const SERVER: &str = "subfloor";
/// Where the lead token lives inside the sandbox; the config names it.
pub(super) const TOKEN_ENV: &str = "SF_TOOLS_TOKEN";
/// Per-call limit: longer than the longest answer, `research_result`
/// waiting its full 240 seconds.
const TIMEOUT_MS: u64 = 300_000;
/// Only a broken harness gets here.
const MAX_MESSAGES: usize = 10_000;
/// A Subfloor tool call this run was not offered.
pub(super) const UNOFFERED: &str = "OpenCode called a Subfloor tool this chat does not offer.";
/// OpenCode did not read the server's tool list before the prompt.
pub(super) const UNCONNECTED: &str = "OpenCode did not connect the Subfloor tools.";
/// The generated config did not hold the requested tools, or a tool ran
/// before the prompt.
pub(super) const POSTURE: &str =
    "OpenCode did not accept its tool permissions, so nothing was sent.";
const REFUSED_LEASE: &str = "OpenCode cannot reach the vault. Restart Subfloor";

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

/// The lead tools of one OpenCode run.
pub(super) struct Daemon {
    tools: LeadTools,
    names: Vec<String>,
    /// The turn may ask to write outside its checkout; the prompt loop
    /// answers those calls (`outside`).
    outside: bool,
    folders: VecDeque<outside::Call>,
    /// Held while the lease is: the route reaches it through a weak link.
    server: Option<Arc<Server>>,
    lease: Option<proxy::Lease>,
    calls: Option<mpsc::Receiver<Request>>,
    seen: HashSet<String>,
    messages: usize,
    /// The open calls: JSON-RPC ID and where the answer goes.
    open: Open<(Value, oneshot::Sender<Value>)>,
}

impl Daemon {
    pub(super) fn new(job: &Job) -> Self {
        let tools = LeadTools::new(job);
        let outside = outside::offered(job);
        let names = tools
            .names()
            .into_iter()
            .chain(outside.then_some(outside::TOOL))
            .map(tool_name)
            .collect();
        Self {
            tools,
            names,
            outside,
            folders: VecDeque::new(),
            server: None,
            lease: None,
            calls: None,
            seen: HashSet::new(),
            messages: 0,
            open: Open::default(),
        }
    }

    /// Whether the run gets the server.
    pub(super) fn offered(&self) -> bool {
        self.tools.any() || self.outside
    }

    /// The next request for a folder outside the checkout.
    pub(super) fn folder(&mut self) -> Option<outside::Call> {
        self.folders.pop_front()
    }

    /// Mint this run's lead lease. Nothing when the job is
    /// entitled to no tool.
    pub(super) fn open(&mut self, login: &str, limit: Option<Duration>) -> Result<()> {
        if !self.offered() {
            return Ok(());
        }
        let tools = self.listing();
        let (calls, received) = mpsc::channel(8);
        let server = Arc::new(Server { tools, calls });
        let weak = Arc::downgrade(&server);
        let lease = proxy::lead_lease(login, weak, crate::runner::lease_time(limit))
            .context(REFUSED_LEASE)?;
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
            .chain(self.outside.then(outside::listing))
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
            "url": format!("{PROXY}{}", proxy::LEAD_PATH),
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
            && server["url"] == format!("{PROXY}{}", proxy::LEAD_PATH)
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
        if update["sessionUpdate"] == "tool_call" {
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
        self.open.clear();
        self.folders.clear();
    }

    /// MCP may arrive before the first ACP frame. A pending call can
    /// hold the same run row the host needs to record that frame.
    pub(super) async fn alongside<T>(&mut self, work: impl Future<Output = T>) -> T {
        self.open.alongside(work).await
    }

    /// Answer the next call, finish an open one, or drop those OpenCode
    /// cancelled. Pending forever without a server. Cancel safe: every step
    /// after a wake is synchronous.
    pub(super) async fn serve(&mut self, progress: &Progress) -> Result<()> {
        let Some(calls) = &mut self.calls else {
            return std::future::pending().await;
        };
        enum Event {
            Done((Value, oneshot::Sender<Value>), Reply),
            Request(Option<Request>),
        }
        // A cancellation or a refusal goes before an open answer.
        let event = tokio::select! {
            biased;
            request = calls.recv() => Event::Request(request),
            (call, reply) = self.open.next(), if !self.open.is_empty() => Event::Done(call, reply),
        };
        self.open.retain(|(_, reply)| !reply.is_closed());
        match event {
            Event::Done((rpc, to), reply) => {
                let _ = to.send(mcp::reply_result(rpc, &reply));
            }
            Event::Request(None) => return std::future::pending().await,
            Event::Request(Some(Request::Cancel(id))) => self.open.retain(|(rpc, _)| *rpc != id),
            Event::Request(Some(Request::Call(call, reply))) => {
                self.messages += 1;
                ensure!(
                    self.messages <= MAX_MESSAGES,
                    "Too many OpenCode tool requests"
                );
                if self.outside && call.name == outside::TOOL {
                    self.folders.push_back(outside::Call {
                        id: call.id,
                        arguments: call.arguments,
                        answer: reply,
                    });
                    return Ok(());
                }
                ensure!(self.tools.handles(&call.name), UNOFFERED);
                // OpenCode names no call; its JSON-RPC ids are unique within
                // the process, so a repeated id is a replay.
                let key = format!("rpc:{}", call.id);
                let fresh = self.seen.insert(key.clone());
                match self
                    .tools
                    .call(&call.name, &key, call.arguments, fresh, progress)?
                {
                    Answer::Ready(r) => {
                        let _ = reply.send(mcp::reply_result(call.id, &r));
                    }
                    Answer::Pending(pending) => self.open.push((call.id, reply), pending),
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
