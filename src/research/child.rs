//! The host side of one research child, shared with the harness adapter:
//! which web the agent may use and what the host observed it doing.
//!
//! Native: the harness's own web tools. The host counts their events and
//! stops the run past the budget; a harness that asks permission for each
//! web call (Claude Code) is denied past the budget instead, so it can
//! still write its report. Sandboxed harnesses reach the web only through
//! the run's egress lease, revoked when the run ends. Client: only the
//! daemon's `web_search` and `web_fetch`, answered through `web::call` with
//! the client's key, which also enforces the budget. In both the agent gives
//! its sources with the daemon's `source` tool, one at a time.
//!
//! A release audit runs the same closed way with another set of tools, its
//! `Desk`, and no web at all.
use super::{
    egress::{Hit, Lease},
    report::{self, Listed, Seen},
    web::{self, Limits},
};
use crate::vault::scrub;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

/// Stopped: the agent went past the run's search or page budget.
#[derive(Debug)]
pub(crate) struct Budget;

impl std::fmt::Display for Budget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The research run went past its search budget.")
    }
}
impl std::error::Error for Budget {}

/// The harness did not confirm the research posture. The prompt was withheld
/// or the run was stopped.
#[derive(Debug)]
pub(crate) struct Posture;

impl std::fmt::Display for Posture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The harness did not confirm the research settings. Prompt withheld.")
    }
}
impl std::error::Error for Posture {}

/// One observed tool use, for the audit. Never a page body or a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Call {
    pub tool: String,
    pub target: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
}

#[derive(Default)]
struct Observed {
    searches: u32,
    opens: u32,
    /// Permission requests refused for the budget.
    over: u32,
    /// Calls at a desk.
    asked: u64,
    calls: Vec<Call>,
    seen: Vec<Seen>,
    /// What the agent gave as its sources.
    listed: Vec<Listed>,
}

/// The host's answer to one native web permission request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Allowed; the index of its audit entry, if recorded.
    Allow(Option<usize>),
    /// Refused with this fixed sentence for the model.
    Deny(&'static str),
}

/// The egress lease while the run lasts, then its audit.
#[derive(Default)]
enum Egress {
    #[default]
    None,
    Open(Lease),
    Closed(Vec<Hit>, u64),
}

/// Counts, audit and observed URLs at the end of a run.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub searches: u32,
    pub fetches: u32,
    pub text_bytes: usize,
    pub calls: Vec<Call>,
    pub seen: Vec<Seen>,
    pub listed: Vec<Listed>,
    /// Egress destinations (host, port, bytes) and total bytes, when the
    /// run had a lease.
    pub egress: Vec<Hit>,
    pub egress_bytes: u64,
}

/// Tools of the daemon that are not about the web: all a child of this kind
/// has.
pub(crate) trait Desk: Send + Sync {
    /// Name, description and input schema of each.
    fn tools(&self) -> Value;
    fn call<'a>(
        &'a self,
        tool: &'a str,
        args: &'a Value,
    ) -> Pin<Box<dyn Future<Output = web::ToolResult> + Send + 'a>>;
}

enum Tools {
    Native,
    Web(Box<web::Run>),
    Desk(Arc<dyn Desk>),
}

pub(crate) struct Child {
    tools: Tools,
    limits: Limits,
    observed: Mutex<Observed>,
    egress: Mutex<Egress>,
}

/// The tool that lists one source of the report.
pub(crate) const SOURCE: &str = "source";
const SOURCE_DESCRIPTION: &str = "List one source of your report under the number you cite it with. The host adds the list below your report. The same number again replaces it.";

const MAX_TARGET: usize = 512;
const MAX_SEEN: usize = 2000;
const MAX_CALLS: usize = 2000;
/// Model turns beyond the calls: thinking and the report, or closing words.
const SPARE_TURNS: u64 = 20;
/// Tool calls at a desk.
const DESK_TURNS: u64 = 200;
const DESK_OVER: &str = "That was the last call of this session. End it now.";
/// Budget refusals after which a harness that keeps asking is stopped.
const MAX_OVER: u32 = 10;

fn clip(s: &str) -> String {
    let s = s.trim();
    let mut end = s.len().min(MAX_TARGET);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    scrub::scrub_owned(s[..end].replace(char::is_control, " "))
}

impl Child {
    /// The model turns the run may take. A desk allows more turns than tool
    /// calls, so the model can end after the last call instead of hitting its
    /// turn limit first.
    pub(crate) fn turns(&self) -> u64 {
        if matches!(self.tools, Tools::Desk(_)) {
            return DESK_TURNS + SPARE_TURNS;
        }
        u64::from(self.limits.searches) + u64::from(self.limits.fetches) + SPARE_TURNS
    }

    /// Native mode: the harness's own web tools, counted by the host.
    pub(crate) fn native(limits: Limits) -> Self {
        Self::with(Tools::Native, limits)
    }

    /// Client mode: only the daemon's tools, through `run`.
    pub(crate) fn client(run: web::Run, limits: Limits) -> Self {
        Self::with(Tools::Web(Box::new(run)), limits)
    }

    /// Only the tools of this desk, and no web.
    pub(crate) fn desk(desk: Arc<dyn Desk>) -> Self {
        Self::with(Tools::Desk(desk), Limits::default())
    }

    fn with(tools: Tools, limits: Limits) -> Self {
        Self {
            tools,
            limits,
            observed: Mutex::default(),
            egress: Mutex::default(),
        }
    }

    /// Give the run its egress lease (native mode in a research sandbox).
    pub(crate) fn with_egress(self, lease: Lease) -> Self {
        *self.egress.lock().expect("research egress") = Egress::Open(lease);
        self
    }

    /// The lease token while the run lasts.
    pub(crate) fn egress_token(&self) -> Option<Zeroizing<String>> {
        match &*self.egress.lock().expect("research egress") {
            Egress::Open(lease) => Some(Zeroizing::new(lease.token().to_owned())),
            _ => None,
        }
    }

    /// Revoke the lease (closing its tunnels) and keep its audit.
    pub(crate) fn close_egress(&self) {
        let mut egress = self.egress.lock().expect("research egress");
        if let Egress::Open(lease) = &*egress {
            let closed = Egress::Closed(lease.audit(), lease.bytes());
            *egress = closed;
        }
    }

    /// The daemon tools this run offers.
    pub(crate) fn tools(&self) -> Value {
        let mut tools = match &self.tools {
            Tools::Web(_) => web::tools(),
            Tools::Native => json!([]),
            Tools::Desk(desk) => return desk.tools(),
        };
        tools.as_array_mut().expect("tools").push(
            json!({"name":SOURCE,"description":SOURCE_DESCRIPTION,"inputSchema":{
                "type":"object","properties":{
                    "number":{"type":"integer","minimum":1,"maximum":999},
                    "url":{"type":"string","description":"The page's full address."},
                    "title":{"type":"string","description":"Title, publisher and date."}
                },"required":["number","url","title"],"additionalProperties":false}}),
        );
        tools
    }

    /// List one source.
    fn source(&self, args: &Value) -> Result<String, String> {
        let bad = "Give number, url (http or https) and title.";
        let n = args["number"].as_u64().filter(|n| (1..=999).contains(n));
        let url = args["url"]
            .as_str()
            .and_then(|u| reqwest::Url::parse(u.trim()).ok());
        let url = url.filter(|u| matches!(u.scheme(), "http" | "https"));
        let (Some(n), Some(url), Some(title)) = (n, url, args["title"].as_str()) else {
            return Err(bad.into());
        };
        crate::receipt::fits(title.trim(), MAX_TARGET, "the title")?;
        let listed = Listed {
            n: n as u32,
            title: clip(title),
            url,
        };
        let key = report::normal(listed.url.as_str());
        let known = (self.summary().seen.iter()).any(|p| report::normal(&p.url) == key);
        let mut s = self.state();
        s.listed.retain(|l| l.n != listed.n);
        if s.listed.len() >= report::MAX_SOURCES {
            return Err("That is one source too many. Keep the ones you cite.".into());
        }
        s.listed.push(listed);
        Ok(if known {
            format!("Listed as [{n}].")
        } else {
            format!("Listed as [{n}], marked as not seen in this run.")
        })
    }

    /// Answer one MCP message for the daemon tools.
    pub(crate) async fn mcp(&self, message: Value) -> Option<Value> {
        super::mcp::handle(self, message).await
    }

    /// One native web permission request: a search (`read` false) for
    /// `target` as its query, or a page read with `target` as its URL. A
    /// request holding a vault value or past the budget is refused with a
    /// fixed sentence; an allowed one is counted. Err once the harness has
    /// kept asking well past its budget.
    /// `extra` is the rest of the request (for example WebFetch's prompt),
    /// checked for vault values too.
    pub(crate) fn permit(
        &self,
        tool: &str,
        target: &str,
        read: bool,
        extra: &str,
    ) -> Result<Verdict, Budget> {
        self.permit_with(tool, target, read, extra, scrub::contains_secret)
    }

    fn permit_with(
        &self,
        tool: &str,
        target: &str,
        read: bool,
        extra: &str,
        secret: impl Fn(&str) -> bool,
    ) -> Result<Verdict, Budget> {
        let mut s = self.state();
        let withheld = secret(target) || secret(extra);
        let (verdict, status) = if withheld {
            (Verdict::Deny(web::SECRET), "secret")
        } else if (read && s.opens >= self.limits.fetches)
            || (!read && s.searches >= self.limits.searches)
        {
            s.over += 1;
            (Verdict::Deny(web::BUDGET), "budget")
        } else {
            if read {
                s.opens += 1;
            } else {
                s.searches += 1;
            }
            (Verdict::Allow(None), "ok")
        };
        if s.over > MAX_OVER {
            return Err(Budget);
        }
        let verdict = match verdict {
            Verdict::Allow(_) if s.calls.len() < MAX_CALLS => Verdict::Allow(Some(s.calls.len())),
            v => v,
        };
        if s.calls.len() < MAX_CALLS {
            s.calls.push(Call {
                tool: tool.to_owned(),
                target: if withheld {
                    web::WITHHELD.to_owned()
                } else {
                    clip(target)
                },
                status: status.to_owned(),
                results: None,
                bytes: None,
            });
        }
        Ok(verdict)
    }

    /// A native web request refused before it was counted (for example a
    /// URL that is not on the public internet): audited with `status`.
    pub(crate) fn refuse(&self, tool: &str, target: &str, status: &str) {
        let mut s = self.state();
        if s.calls.len() < MAX_CALLS {
            let target = if scrub::contains_secret(target) {
                web::WITHHELD.to_owned()
            } else {
                clip(target)
            };
            s.calls.push(Call {
                tool: tool.to_owned(),
                target,
                status: status.to_owned(),
                results: None,
                bytes: None,
            });
        }
    }

    /// A native web call the harness made without a permission request,
    /// seen only in its stream once its result arrived: counted, audited
    /// as `unasked` and its results recorded like an allowed call's. A
    /// vault value in it stops the run as a posture failure (the call has
    /// already gone out); so does going past the budget.
    pub(crate) fn unasked(
        &self,
        tool: &str,
        target: &str,
        read: bool,
        extra: &str,
        results: &[(String, String)],
    ) -> anyhow::Result<()> {
        self.unasked_with(tool, target, read, extra, results, scrub::contains_secret)
    }

    fn unasked_with(
        &self,
        tool: &str,
        target: &str,
        read: bool,
        extra: &str,
        results: &[(String, String)],
        secret: impl Fn(&str) -> bool,
    ) -> anyhow::Result<()> {
        let mut s = self.state();
        let withheld = secret(target) || secret(extra);
        if read {
            s.opens += 1;
        } else {
            s.searches += 1;
        }
        if s.calls.len() < MAX_CALLS {
            s.calls.push(Call {
                tool: tool.to_owned(),
                target: if withheld {
                    web::WITHHELD.to_owned()
                } else {
                    clip(target)
                },
                status: if withheld { "secret" } else { "unasked" }.to_owned(),
                results: (!read && !withheld).then_some(results.len()),
                bytes: None,
            });
        }
        if withheld {
            return Err(Posture.into());
        }
        for (title, url) in results {
            if s.seen.len() >= MAX_SEEN {
                break;
            }
            s.seen.push(Seen {
                url: clip(url),
                title: clip(title),
                read,
            });
        }
        if s.searches > self.limits.searches || s.opens > self.limits.fetches {
            return Err(Budget.into());
        }
        Ok(())
    }

    /// What an allowed native call returned: search results (title, URL)
    /// or the page that was read.
    pub(crate) fn returned(&self, call: Option<usize>, results: &[(String, String)], read: bool) {
        let mut s = self.state();
        if !read && let Some(c) = call.and_then(|i| s.calls.get_mut(i)) {
            c.results = Some(results.len());
        }
        for (title, url) in results {
            if s.seen.len() >= MAX_SEEN {
                break;
            }
            s.seen.push(Seen {
                url: clip(url),
                title: clip(title),
                read,
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn native_with(limits: Limits) -> Self {
        Self::with(Tools::Native, limits)
    }

    /// Its tools are a desk's: what it reads and says is nobody else's.
    pub(crate) fn at_desk(&self) -> bool {
        matches!(self.tools, Tools::Desk(_))
    }

    pub(crate) fn native_mode(&self) -> bool {
        matches!(self.tools, Tools::Native)
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Observed> {
        self.observed.lock().expect("research observations")
    }

    /// The daemon tools as Codex `dynamicTools`.
    pub(crate) fn dynamic_tools(&self) -> Vec<Value> {
        self.tools()
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                json!({"name": t["name"], "type": "function", "deferLoading": false,
                    "description": t["description"], "inputSchema": t["inputSchema"]})
            })
            .collect()
    }

    /// Whether `tool` is one of the daemon tools this run offers.
    pub(crate) fn offers(&self, tool: &str) -> bool {
        self.names().iter().any(|name| name == tool)
    }

    /// The names of the daemon tools this run offers, as the daemon says them.
    pub(crate) fn names(&self) -> Vec<String> {
        self.tools()
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(String::from))
            .collect()
    }

    /// Answer one daemon tool call.
    pub(crate) async fn call(&self, tool: &str, args: &Value) -> web::ToolResult {
        if let Tools::Desk(desk) = &self.tools {
            let last = {
                let mut s = self.state();
                s.asked += 1;
                s.asked > DESK_TURNS
            };
            if last {
                return web::ToolResult {
                    text: DESK_OVER.to_owned(),
                    is_error: true,
                    images: Vec::new(),
                };
            }
            return desk.call(tool, args).await;
        }
        if tool == SOURCE {
            let done = self.source(args);
            return web::ToolResult {
                is_error: done.is_err(),
                text: done.unwrap_or_else(|why| why),
                images: Vec::new(),
            };
        }
        match &self.tools {
            Tools::Web(run) => web::call(run, tool, args).await,
            _ => web::ToolResult {
                text: web::UNKNOWN_TOOL.to_owned(),
                is_error: true,
                images: Vec::new(),
            },
        }
    }

    /// One completed native web item: a search with its results, or an
    /// opened page. Err once the run is past its budget.
    pub(crate) fn observe(
        &self,
        tool: &str,
        target: &str,
        results: &[(String, String)],
        read: bool,
    ) -> Result<(), Budget> {
        let mut s = self.state();
        if read {
            s.opens += 1;
        } else {
            s.searches += 1;
        }
        s.calls.push(Call {
            tool: tool.to_owned(),
            target: clip(target),
            status: "ok".to_owned(),
            results: (!read).then_some(results.len()),
            bytes: None,
        });
        for (title, url) in results {
            if s.seen.len() >= MAX_SEEN {
                break;
            }
            s.seen.push(Seen {
                url: clip(url),
                title: clip(title),
                read,
            });
        }
        if s.searches > self.limits.searches || s.opens > self.limits.fetches {
            return Err(Budget);
        }
        Ok(())
    }

    /// A Codex `webSearch` item, as `item/completed` reports it.
    pub(crate) fn web_search_item(&self, item: &Value) -> Result<(), Budget> {
        let action = &item["action"];
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let results: Vec<(String, String)> = item["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let url = r["url"].as_str()?;
                Some((text(&r["title"]), url.to_owned()))
            })
            .collect();
        match action["type"].as_str() {
            Some("openPage") => {
                let url = text(&action["url"]);
                let mut pages = results;
                if pages.is_empty() && !url.is_empty() {
                    pages.push((String::new(), url.clone()));
                }
                self.observe("open_page", &url, &pages, true)
            }
            Some("search") => {
                let query = action["query"]
                    .as_str()
                    .or_else(|| item["query"].as_str())
                    .unwrap_or_default();
                self.observe("search", query, &results, false)
            }
            // Anything else the server does counts against the search budget.
            _ => self.observe("web", &text(&item["query"]), &results, false),
        }
    }

    /// Counts, audit and observed URLs so far.
    pub(crate) fn summary(&self) -> Summary {
        if let Tools::Web(run) = &self.tools {
            let (searches, fetches, text_bytes) = run.counts();
            let calls: Vec<Call> = run
                .calls()
                .into_iter()
                .map(|c| Call {
                    tool: c.tool.to_owned(),
                    target: c.target,
                    status: c.status.to_owned(),
                    results: None,
                    bytes: Some(c.bytes),
                })
                .collect();
            let mut seen: Vec<Seen> = run
                .hits()
                .into_iter()
                .map(|(title, url)| Seen {
                    url,
                    title,
                    read: false,
                })
                .collect();
            for c in &calls {
                if c.tool == web::WEB_FETCH && matches!(c.status.as_str(), "ok" | "cut" | "cached")
                {
                    seen.push(Seen {
                        url: c.target.clone(),
                        title: String::new(),
                        read: true,
                    });
                }
            }
            seen.truncate(MAX_SEEN);
            return Summary {
                searches,
                fetches,
                text_bytes,
                calls,
                seen,
                listed: self.state().listed.clone(),
                ..Summary::default()
            };
        }
        let (egress, egress_bytes) = match &*self.egress.lock().expect("research egress") {
            Egress::None => (Vec::new(), 0),
            Egress::Open(lease) => (lease.audit(), lease.bytes()),
            Egress::Closed(hits, bytes) => (hits.clone(), *bytes),
        };
        let s = self.state();
        Summary {
            searches: s.searches,
            fetches: s.opens,
            text_bytes: 0,
            calls: s.calls.clone(),
            seen: s.seen.clone(),
            listed: s.listed.clone(),
            egress,
            egress_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(action: Value, results: Value) -> Value {
        json!({"type":"webSearch","id":"exec-1","query":"q","action":action,"results":results})
    }

    #[test]
    fn native_items_are_counted_and_audited() {
        let child = Child::native(Limits::default());
        let search = item(
            json!({"type":"search","query":"latest rust release","queries":null}),
            json!([{"type":"text_result","domain":"blog.rust-lang.org","ref_id":"turn0search0",
                "snippet":"…","title":"The Rust Release Announcements","url":"https://blog.rust-lang.org/releases/"}]),
        );
        child.web_search_item(&search).unwrap();
        let open = item(
            json!({"type":"openPage","url":"https://www.rust-lang.org/learn"}),
            json!([{"type":"text_result","title":"Learn Rust","url":"https://www.rust-lang.org/learn","snippet":"Total lines: 104"}]),
        );
        child.web_search_item(&open).unwrap();
        let s = child.summary();
        assert_eq!((s.searches, s.fetches), (1, 1));
        assert_eq!(s.calls[0].tool, "search");
        assert_eq!(s.calls[0].target, "latest rust release");
        assert_eq!(s.calls[0].results, Some(1));
        assert_eq!(s.calls[1].tool, "open_page");
        assert_eq!(
            s.seen,
            [
                Seen {
                    url: "https://blog.rust-lang.org/releases/".into(),
                    title: "The Rust Release Announcements".into(),
                    read: false
                },
                Seen {
                    url: "https://www.rust-lang.org/learn".into(),
                    title: "Learn Rust".into(),
                    read: true
                },
            ]
        );
        let tools = child.dynamic_tools();
        assert!(tools.len() == 1 && tools[0]["name"] == SOURCE);
        assert!(child.offers(SOURCE) && !child.offers("web_search"));
    }

    #[tokio::test]
    async fn a_source_is_listed_under_its_number() {
        let child = Child::native(Limits::default());
        child
            .observe(
                "open_page",
                "https://a.example/x",
                &[(String::new(), "https://a.example/x".into())],
                true,
            )
            .unwrap();
        let give = async |n: Value, url: &str, title: &str| {
            let args = json!({"number":n,"url":url,"title":title});
            let done = child.call(SOURCE, &args).await;
            (!done.is_error, done.text)
        };
        let known = give(json!(1), "https://www.a.example/x/", "A").await;
        assert_eq!(known, (true, "Listed as [1].".into()));
        let (listed, said) = give(json!(2), "https://b.example/", "B").await;
        assert!(listed && said.contains("not seen"), "{said}");
        // The same number again replaces it, so a repeated call adds nothing.
        assert!(give(json!(2), "https://c.example/", "C").await.0);
        for (n, url) in [
            (json!(0), "https://a.example/"),
            (json!("x"), "https://a.example/"),
            (json!(3), "javascript:alert(1)"),
        ] {
            assert!(!give(n, url, "Bad").await.0);
        }
        let listed = child.summary().listed;
        let titles: Vec<_> = listed.iter().map(|l| (l.n, l.title.as_str())).collect();
        assert_eq!(titles, [(1, "A"), (2, "C")]);
    }

    #[test]
    fn native_budget_stops_past_the_limit() {
        let child = Child::native_with(Limits {
            searches: 2,
            fetches: 1,
            ..Limits::default()
        });
        let search = item(json!({"type":"search","query":"q"}), json!([]));
        child.web_search_item(&search).unwrap();
        child.web_search_item(&search).unwrap();
        assert!(child.web_search_item(&search).is_err());
        let child = Child::native_with(Limits {
            searches: 2,
            fetches: 1,
            ..Limits::default()
        });
        let open = item(
            json!({"type":"openPage","url":"https://a.example/"}),
            json!([]),
        );
        child.web_search_item(&open).unwrap();
        assert!(child.web_search_item(&open).is_err());
        // Unknown server actions count as searches.
        let child = Child::native_with(Limits {
            searches: 0,
            ..Limits::default()
        });
        assert!(
            child
                .web_search_item(&item(json!({"type":"find"}), json!([])))
                .is_err()
        );
    }

    #[test]
    fn permission_requests_are_counted_and_refused_past_the_budget() {
        let child = Child::native_with(Limits {
            searches: 2,
            fetches: 1,
            ..Limits::default()
        });
        let secret = |s: &str| s.contains("sk-vault-value");
        let ask = |tool, target, read| child.permit_with(tool, target, read, "", secret).unwrap();
        assert_eq!(
            ask("WebSearch", "rust release", false),
            Verdict::Allow(Some(0))
        );
        assert_eq!(
            ask("WebSearch", "find sk-vault-value-1", false),
            Verdict::Deny(web::SECRET)
        );
        assert_eq!(
            ask("WebSearch", "rust 1.100", false),
            Verdict::Allow(Some(2))
        );
        assert_eq!(ask("WebSearch", "third", false), Verdict::Deny(web::BUDGET));
        assert_eq!(
            ask("WebFetch", "https://blog.rust-lang.org/", true),
            Verdict::Allow(Some(4))
        );
        assert_eq!(
            ask("WebFetch", "https://a.example/", true),
            Verdict::Deny(web::BUDGET)
        );
        child.returned(
            Some(0),
            &[("Rust".into(), "https://blog.rust-lang.org/".into())],
            false,
        );
        child.returned(
            Some(4),
            &[(String::new(), "https://blog.rust-lang.org/".into())],
            true,
        );
        let s = child.summary();
        assert_eq!((s.searches, s.fetches), (2, 1));
        let statuses: Vec<_> = s.calls.iter().map(|c| c.status.as_str()).collect();
        assert_eq!(statuses, ["ok", "secret", "ok", "budget", "ok", "budget"]);
        assert_eq!(s.calls[1].target, web::WITHHELD);
        assert_eq!(s.calls[0].results, Some(1));
        assert_eq!(s.seen.len(), 2);
        assert!(s.seen[1].read && !s.seen[0].read);
        assert!(s.egress.is_empty() && s.egress_bytes == 0);
        // A harness that keeps asking past its budget is stopped.
        for _ in 0..8 {
            ask("WebFetch", "https://a.example/", true);
        }
        assert!(
            child
                .permit_with("WebFetch", "https://a.example/", true, "", secret)
                .is_err()
        );
        // A vault value elsewhere in the request is refused too.
        let fresh = Child::native(Limits::default());
        let verdict = fresh
            .permit_with(
                "WebFetch",
                "https://a.example/",
                true,
                "sk-vault-value-2",
                secret,
            )
            .unwrap();
        assert_eq!(verdict, Verdict::Deny(web::SECRET));
    }

    #[test]
    fn unasked_calls_are_counted_audited_and_stopped() {
        let child = Child::native_with(Limits {
            searches: 1,
            fetches: 2,
            ..Limits::default()
        });
        let secret = |s: &str| s.contains("sk-vault-value");
        let page = [(String::new(), "https://www.postgresql.org/".to_owned())];
        child
            .unasked_with(
                "WebFetch",
                "https://www.postgresql.org/",
                true,
                "",
                &page,
                secret,
            )
            .unwrap();
        // An asked call and an unasked one share the budget.
        assert_eq!(
            child
                .permit_with("WebFetch", "https://a.example/", true, "", secret)
                .unwrap(),
            Verdict::Allow(Some(1))
        );
        let hits = [("Rust".to_owned(), "https://www.rust-lang.org/".to_owned())];
        child
            .unasked_with("WebSearch", "rust", false, "", &hits, secret)
            .unwrap();
        let s = child.summary();
        assert_eq!((s.searches, s.fetches), (1, 2));
        let calls: Vec<_> = s
            .calls
            .iter()
            .map(|c| (c.tool.as_str(), c.status.as_str(), c.results))
            .collect();
        assert_eq!(
            calls,
            [
                ("WebFetch", "unasked", None),
                ("WebFetch", "ok", None),
                ("WebSearch", "unasked", Some(1))
            ]
        );
        assert!(s.seen[0].read && s.seen[0].url == "https://www.postgresql.org/");
        assert!(!s.seen[1].read && s.seen[1].title == "Rust");
        // Past the budget the run stops.
        let over = child
            .unasked_with("WebFetch", "https://b.example/", true, "", &[], secret)
            .unwrap_err();
        assert!(over.is::<Budget>());
        // A vault value stops it as a posture failure, withheld from the audit.
        let fresh = Child::native(Limits::default());
        let leak = fresh
            .unasked_with(
                "WebFetch",
                "https://a.example/?k=sk-vault-value-3",
                true,
                "",
                &page,
                secret,
            )
            .unwrap_err();
        assert!(leak.is::<Posture>());
        let s = fresh.summary();
        assert_eq!(s.fetches, 1);
        assert_eq!(
            (s.calls[0].status.as_str(), s.calls[0].target.as_str()),
            ("secret", web::WITHHELD)
        );
        assert!(s.seen.is_empty());
    }

    #[tokio::test]
    async fn a_desk_has_more_turns_than_tool_calls() {
        let child = Child::desk(crate::audit::tools::desk_for_tests());
        assert_eq!(child.turns(), 220);
        for n in 1..=DESK_TURNS {
            let out = child.call("look", &json!({})).await;
            assert!(!out.is_error, "call {n}: {}", out.text);
        }
        let over = child.call("look", &json!({})).await;
        assert!(over.is_error && over.text == DESK_OVER, "{}", over.text);
        // Research keeps its turns from its search and page budget.
        let research = Child::native(Limits {
            searches: 3,
            fetches: 2,
            ..Limits::default()
        });
        assert_eq!(research.turns(), 3 + 2 + SPARE_TURNS);
    }

    #[test]
    fn client_tools_use_codex_shapes() {
        let run = web::Run::new(None, Limits::default()).unwrap();
        let child = Child::client(run, Limits::default());
        let tools = child.dynamic_tools();
        let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["web_search", "web_fetch", SOURCE]);
        assert!(
            tools
                .iter()
                .all(|t| t["type"] == "function" && t["deferLoading"] == false)
        );
        assert!(child.offers("web_fetch") && !child.offers("shell"));
        assert!(!child.native_mode());
    }
}
