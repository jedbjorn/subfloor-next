//! The host side of one research child, shared with the harness adapter:
//! which web the agent may use and what the host observed it doing.
//!
//! Native: the harness's own web tools. The host counts their events and
//! stops the run past the budget. Client: only the daemon's `web_search`
//! and `web_fetch`, answered through `web::call` with the client's key,
//! which also enforces the budget.
use super::{
    report::Seen,
    web::{self, Limits},
};
use crate::vault::scrub;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Mutex;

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
    calls: Vec<Call>,
    seen: Vec<Seen>,
}

/// Counts, audit and observed URLs at the end of a run.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub searches: u32,
    pub fetches: u32,
    pub text_bytes: usize,
    pub calls: Vec<Call>,
    pub seen: Vec<Seen>,
}

pub(crate) struct Child {
    web: Option<web::Run>,
    limits: Limits,
    observed: Mutex<Observed>,
}

const MAX_TARGET: usize = 512;
const MAX_SEEN: usize = 400;

fn clip(s: &str) -> String {
    let s = s.trim();
    let mut end = s.len().min(MAX_TARGET);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    scrub::scrub_owned(s[..end].replace(char::is_control, " "))
}

impl Child {
    /// Native mode: the harness's own web tools, counted by the host.
    pub(crate) fn native() -> Self {
        Self::with(None, Limits::default())
    }

    /// Client mode: only the daemon's tools, through `run`.
    pub(crate) fn client(run: web::Run) -> Self {
        Self::with(Some(run), Limits::default())
    }

    fn with(web: Option<web::Run>, limits: Limits) -> Self {
        Self {
            web,
            limits,
            observed: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn native_with(limits: Limits) -> Self {
        Self::with(None, limits)
    }

    pub(crate) fn native_mode(&self) -> bool {
        self.web.is_none()
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Observed> {
        self.observed.lock().expect("research observations")
    }

    /// The daemon tools as Codex `dynamicTools`; none in native mode.
    pub(crate) fn dynamic_tools(&self) -> Vec<Value> {
        if self.web.is_none() {
            return Vec::new();
        }
        web::tools()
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
        self.web.is_some() && matches!(tool, web::WEB_SEARCH | web::WEB_FETCH)
    }

    /// Answer one daemon tool call. Client mode only.
    pub(crate) async fn call(&self, tool: &str, args: &Value) -> web::ToolResult {
        match &self.web {
            Some(run) => web::call(run, tool, args).await,
            None => web::ToolResult {
                text: web::UNKNOWN_TOOL.to_owned(),
                is_error: true,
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
        if let Some(run) = &self.web {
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
            };
        }
        let s = self.state();
        Summary {
            searches: s.searches,
            fetches: s.opens,
            text_bytes: 0,
            calls: s.calls.clone(),
            seen: s.seen.clone(),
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
        let child = Child::native();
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
        assert!(child.dynamic_tools().is_empty() && !child.offers("web_search"));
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
    fn client_tools_use_codex_shapes() {
        let run = web::Run::new(None).unwrap();
        let child = Child::client(run);
        let tools = child.dynamic_tools();
        let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["web_search", "web_fetch"]);
        assert!(
            tools
                .iter()
                .all(|t| t["type"] == "function" && t["deferLoading"] == false)
        );
        assert!(child.offers("web_fetch") && !child.offers("shell"));
        assert!(!child.native_mode());
    }
}
