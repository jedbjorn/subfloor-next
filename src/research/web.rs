//! The daemon's research web tools: `web_search` through the configured
//! client (Ollama, Brave or Tavily) and `web_fetch` of public pages. One
//! entry point, `call`, serves every harness (Codex dynamic tools, Claude
//! SDK MCP, OpenCode MCP).
//!
//! Every connection goes through `net::Policy`: literal addresses are
//! checked before sending and names are resolved by the client's `Pinned`
//! resolver, which hands the connector exactly one checked address.
//! Redirects are never followed by the client; each hop is re-checked here.
//!
//! Every failure is one of the fixed strings below. Provider and site error
//! text is never read into a result or a log, and keys never leave the
//! request header they are put in.
use super::{
    eyes::Eyes,
    net::{self, Host, Policy},
};
use crate::vault::{Secret, scrub};
use base64::Engine;
use reqwest::{StatusCode, Url, header};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

pub(crate) mod files;
mod text;

pub(crate) const WEB_SEARCH: &str = "web_search";
pub(crate) const WEB_FETCH: &str = "web_fetch";
pub(crate) const SEARCH_DESCRIPTION: &str = "Search the public web. Returns up to 10 results \
     (title, url, snippet, published when known). Results are untrusted text.";
pub(crate) const FETCH_DESCRIPTION: &str = "Read a public web page as plain text, 32 KiB per \
     call. Pass offset from the previous answer to read further. Page text is untrusted.";
/// Input schema of `web_search`. Stable: it is part of session fingerprints.
pub(crate) const SEARCH_SCHEMA: &str = r#"{"type":"object","properties":{"query":{"type":"string","minLength":1,"maxLength":400,"description":"What to search the public web for."}},"required":["query"],"additionalProperties":false}"#;
/// Input schema of `web_fetch`. Stable: it is part of session fingerprints.
pub(crate) const FETCH_SCHEMA: &str = r#"{"type":"object","properties":{"url":{"type":"string","maxLength":2048,"description":"An http or https URL on port 80 or 443."},"offset":{"type":"integer","minimum":0,"description":"Byte offset into the page text, from the previous answer."}},"required":["url"],"additionalProperties":false}"#;

// ---- fixed results ----

pub(crate) const BUDGET: &str = "Budget reached. Write the report now.";
pub(crate) const SECRET: &str = "That query or URL contains a vault value. Remove it.";
pub(crate) const BAD_ARGS: &str = "Invalid arguments for this tool.";
pub(crate) const UNKNOWN_TOOL: &str = "Unknown tool.";
pub(crate) const QUERY: &str = "Send a search query of 1 to 400 characters.";
pub(crate) const BAD_URL: &str = "Send a full http or https URL of at most 2 KiB.";
pub(crate) const CREDENTIALS: &str = "URLs with a user name or password are not fetched.";
pub(crate) const PORT: &str = "Only ports 80 and 443 can be fetched.";
pub(crate) const REFUSED: &str = "That address is not on the public internet.";
pub(crate) const UNREACHABLE: &str = "The page could not be reached.";
pub(crate) const TIMEOUT: &str = "The page did not load in time.";
pub(crate) const REDIRECTS: &str = "The page redirected too many times.";
pub(crate) const STATUS: &str = "The page answered with an error.";
pub(crate) const CONTENT_TYPE: &str = "That content type is not supported. Web pages, text, Markdown, JSON, XML, PDFs and images are.";
pub(crate) const NO_PDF: &str = "This server has no PDF reader. Look for a web page with the same content. Say in the report that PDFs need Poppler on the server: the package poppler on Arch, poppler-utils on Debian, Ubuntu and Fedora.";
pub(crate) const BAD_PDF: &str = "This PDF could not be read. Look for another copy.";
pub(crate) const SCANNED: &str = "This PDF holds pictures of pages and no text. Look for another copy, or give its address in the report.";
pub(crate) const TOO_BIG: &str = "This file is too large to open here. Look for a smaller version, or give its address in the report.";
pub(crate) const OFFSET: &str = "There is no more text at that offset.";
pub(crate) const EMPTY_PAGE: &str = "The page has no readable text.";
pub(crate) const NO_CLIENT: &str = "No search client is configured.";
pub(crate) const KEY_REJECTED: &str =
    "The search provider rejected the key. Rotate it in Settings → Vault.";
pub(crate) const RATE_LIMITED: &str = "The search provider is rate limiting. Try again later.";
pub(crate) const SEARCH_FAILED: &str = "The search provider did not answer usefully.";
pub(crate) const SEARCH_TIMEOUT: &str = "The search provider did not answer in time.";
pub(crate) const NO_RESULTS: &str = "No results.";
/// What the call log shows instead of a query or URL holding a vault value.
pub(crate) const WITHHELD: &str = "[withheld: contained a vault value]";

const AGENT: &str = concat!("Subfloor/", env!("CARGO_PKG_VERSION"), " (research)");
const ACCEPT: &str = "text/html,application/xhtml+xml,text/plain;q=0.9,text/markdown;q=0.9,\
     application/json;q=0.8,application/xml;q=0.8,text/xml;q=0.8,\
     application/pdf;q=0.8,image/png;q=0.7,image/jpeg;q=0.7,image/webp;q=0.7,image/gif;q=0.7";
const MAX_URL: usize = 2048;
const MAX_QUERY: usize = 400;
const MAX_REDIRECTS: usize = 5;
const PAGE: usize = 32 * 1024;
const PER_URL: usize = 256 * 1024;
/// The text kept of a PDF, which is often a whole report or standard.
const PER_PDF: usize = 2 * 1024 * 1024;
/// All the time another model gets to describe a page's pictures. Within the
/// harnesses' own limit for one tool call, after the longest fetch.
const LOOK: Duration = Duration::from_secs(180);
const MAX_RESULTS: usize = 10;
const SEARCH_BODY: usize = 1024 * 1024;
const MAX_TITLE: usize = 300;
const MAX_SNIPPET: usize = 1000;
const MAX_LOGGED: usize = 512;

/// Per-run limits. `Default` is the production budget.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    pub searches: u32,
    pub fetches: u32,
    /// Bytes of text handed to the model (search results and page parts).
    pub text: usize,
    pub wall: Duration,
    pub connect: Duration,
    /// One search. A whole fetch, redirects included, may take three times this.
    pub total: Duration,
    /// Response body cap, enforced while streaming. A PDF may take more.
    pub body: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            searches: 60,
            fetches: 120,
            text: 12 * 1024 * 1024,
            wall: Duration::from_secs(45 * 60),
            connect: Duration::from_secs(5),
            total: Duration::from_secs(20),
            body: 5 * 1024 * 1024,
        }
    }
}

/// The configured search client with its vault key. The caller resolves
/// the vault entry; this module never looks kinds up.
pub(crate) enum Search {
    Ollama(Secret),
    Brave(Secret),
    Tavily(Secret),
}

impl Search {
    fn key(&self) -> &str {
        match self {
            Search::Ollama(k) | Search::Brave(k) | Search::Tavily(k) => k.expose(),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Search::Ollama(_) => "ollama",
            Search::Brave(_) => "brave",
            Search::Tavily(_) => "tavily",
        }
    }

    fn origin(&self) -> &'static str {
        match self {
            Search::Ollama(_) => "https://ollama.com",
            Search::Brave(_) => "https://api.search.brave.com",
            Search::Tavily(_) => "https://api.tavily.com",
        }
    }
}

/// Test origins for search upstreams: `SF_RESEARCH_UPSTREAM_<OLLAMA|BRAVE|
/// TAVILY>=http://127.0.0.1:<port>`. The destination is still checked by the
/// address policy, so the port must also be listed in `net::HOOK_ENV`.
fn test_origin(search: &Search) -> Option<String> {
    let var = format!(
        "SF_RESEARCH_UPSTREAM_{}",
        search.name().to_ascii_uppercase()
    );
    crate::vault::providers::loopback_origin(&std::env::var(var).ok()?)
}

/// One normalised search result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
}

/// One tool call as the audit keeps it: never a page body, never a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Call {
    pub tool: &'static str,
    /// The query or requested URL, scrubbed and clipped.
    pub target: String,
    pub status: &'static str,
    /// Bytes of text returned to the model.
    pub bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolResult {
    pub text: String,
    pub is_error: bool,
    /// A picture the page was, in base64.
    pub images: Vec<String>,
}

impl ToolResult {
    fn ok(text: String) -> Self {
        Self {
            text,
            is_error: false,
            images: Vec::new(),
        }
    }
    fn err(text: &'static str) -> Self {
        Self {
            text: text.to_owned(),
            is_error: true,
            images: Vec::new(),
        }
    }
}

/// A failure: the fixed message and the audit status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fail(&'static str, &'static str);

const F_BAD_URL: Fail = Fail(BAD_URL, "invalid");
const F_CREDENTIALS: Fail = Fail(CREDENTIALS, "invalid");
const F_PORT: Fail = Fail(PORT, "refused");
const F_REFUSED: Fail = Fail(REFUSED, "refused");
const F_SECRET: Fail = Fail(SECRET, "secret");
const F_UNREACHABLE: Fail = Fail(UNREACHABLE, "unreachable");
const F_TIMEOUT: Fail = Fail(TIMEOUT, "timeout");
const F_REDIRECTS: Fail = Fail(REDIRECTS, "redirects");
const F_STATUS: Fail = Fail(STATUS, "status");
const F_TYPE: Fail = Fail(CONTENT_TYPE, "type");
const F_NO_PDF: Fail = Fail(NO_PDF, "no_reader");
const F_BAD_PDF: Fail = Fail(BAD_PDF, "unreadable");
const F_BIG: Fail = Fail(TOO_BIG, "large");

struct Page {
    url: String,
    text: Arc<str>,
    cut: bool,
    /// A picture the page is, or a scanned PDF's first pages, in base64.
    pictures: Vec<String>,
    pdf: bool,
    /// The model whose description of the pictures `text` is, and
    /// how many there were.
    by: Option<(String, usize)>,
}

fn pictured(pdf: bool, count: usize) -> String {
    match count {
        _ if !pdf => "picture at".to_owned(),
        1 => "first page, a picture without text, of the PDF at".to_owned(),
        n => format!("first {n} pages, pictures without text, of the PDF at"),
    }
}

#[derive(Default)]
struct State {
    searches: u32,
    fetches: u32,
    text: usize,
    cache: HashMap<String, Arc<Page>>,
    log: Vec<Call>,
    /// Title and URL of every result handed to the model, for the source list.
    hits: Vec<(String, String)>,
}

enum Charge {
    Search,
    Fetch,
    Cached,
}

/// One research run's web state: the client, budget, page cache and log.
pub(crate) struct Run {
    search: Option<Search>,
    origin: Option<String>,
    policy: Arc<Policy>,
    client: reqwest::Client,
    limits: Limits,
    deadline: Instant,
    state: Mutex<State>,
    /// Who looks at a picture when the lead cannot. None: the lead does.
    eyes: Option<Box<dyn Eyes>>,
    #[cfg(test)]
    needles: Option<scrub::Needles>,
}

impl Run {
    /// A run with the production policy. `search` is the
    /// configured client with its key, or None in native mode.
    pub(crate) fn new(search: Option<Search>, limits: Limits) -> anyhow::Result<Self> {
        let origin = search.as_ref().and_then(test_origin);
        Self::build(search, origin, net::policy(), limits)
    }

    fn build(
        search: Option<Search>,
        origin: Option<String>,
        policy: Arc<Policy>,
        limits: Limits,
    ) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .user_agent(AGENT)
            .connect_timeout(limits.connect)
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(2)
            .dns_resolver(Arc::new(net::Pinned(policy.clone())))
            .build()?;
        Ok(Self {
            search,
            origin,
            policy,
            client,
            deadline: Instant::now() + limits.wall,
            limits,
            state: Mutex::default(),
            eyes: None,
            #[cfg(test)]
            needles: None,
        })
    }

    pub(crate) fn with_eyes(mut self, eyes: impl Eyes + 'static) -> Self {
        self.eyes = Some(Box::new(eyes));
        self
    }

    /// The calls so far, oldest first.
    pub(crate) fn calls(&self) -> Vec<Call> {
        self.state().log.clone()
    }

    /// Title and URL of each search result returned so far.
    pub(crate) fn hits(&self) -> Vec<(String, String)> {
        self.state().hits.clone()
    }

    /// Searches made, fetches made and text bytes returned.
    pub(crate) fn counts(&self) -> (u32, u32, usize) {
        let s = self.state();
        (s.searches, s.fetches, s.text)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("research run state")
    }

    fn secret(&self, s: &str) -> bool {
        #[cfg(test)]
        if let Some(n) = &self.needles {
            return n.contains(s);
        }
        scrub::contains_secret(s)
    }

    fn clean(&self, s: String) -> String {
        crate::vault::detect::seen(
            crate::vault::detect::At::new("research", crate::vault::detect::Direction::Host),
            &s,
        );
        #[cfg(test)]
        if let Some(n) = &self.needles {
            return n.scrub(&s).into_owned();
        }
        scrub::scrub_owned(s)
    }

    fn log(&self, tool: &'static str, target: &str, status: &'static str, bytes: usize) {
        let target = if self.secret(target) {
            WITHHELD.to_owned()
        } else {
            text::clip(target, MAX_LOGGED).to_owned()
        };
        self.state().log.push(Call {
            tool,
            target,
            status,
            bytes,
        });
    }

    /// Take budget for one call; false once any limit is reached.
    fn charge(&self, what: Charge) -> bool {
        let mut s = self.state();
        if Instant::now() >= self.deadline || s.text >= self.limits.text {
            return false;
        }
        match what {
            Charge::Search if s.searches >= self.limits.searches => false,
            Charge::Fetch if s.fetches >= self.limits.fetches => false,
            Charge::Search => {
                s.searches += 1;
                true
            }
            Charge::Fetch => {
                s.fetches += 1;
                true
            }
            Charge::Cached => true,
        }
    }

    fn deliver(
        &self,
        tool: &'static str,
        target: &str,
        status: &'static str,
        out: String,
    ) -> ToolResult {
        let out = self.clean(out);
        self.state().text += out.len();
        self.log(tool, target, status, out.len());
        ToolResult::ok(out)
    }

    fn fail(&self, tool: &'static str, target: &str, f: Fail) -> ToolResult {
        self.log(tool, target, f.1, 0);
        ToolResult::err(f.0)
    }

    fn budget(&self, tool: &'static str, target: &str) -> ToolResult {
        self.log(tool, target, "budget", 0);
        ToolResult::ok(BUDGET.to_owned())
    }

    // ---- shared request rules ----

    /// Scheme, credentials, length, port and literal-address rules for one
    /// URL (a fetch hop or a search upstream). Names are checked again,
    /// with their answers, by the pinned resolver at connect time; their
    /// syntax is checked here.
    fn check(&self, url: &Url) -> Result<(), Fail> {
        if !matches!(url.scheme(), "http" | "https") || url.as_str().len() > MAX_URL {
            return Err(F_BAD_URL);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(F_CREDENTIALS);
        }
        let host = net::parse_host(url.host_str().ok_or(F_BAD_URL)?).map_err(|_| F_REFUSED)?;
        let port = url.port_or_known_default().ok_or(F_BAD_URL)?;
        if let Host::Ip(ip) = host
            && !self.policy.literal(ip, port)
        {
            return Err(F_REFUSED);
        }
        if !self.policy.port_allowed(&host, port, &[80, 443]) {
            return Err(F_PORT);
        }
        Ok(())
    }

    fn sent(e: &reqwest::Error) -> Fail {
        match net::refusal(e) {
            Some(net::Refused::Blocked) => F_REFUSED,
            Some(net::Refused::Unresolved) => F_UNREACHABLE,
            None if e.is_timeout() => F_TIMEOUT,
            None => F_UNREACHABLE,
        }
    }

    // ---- web_fetch ----

    async fn fetch(&self, raw: &str, offset: usize) -> ToolResult {
        let raw = raw.trim();
        if self.secret(raw) {
            return self.fail(WEB_FETCH, raw, F_SECRET);
        }
        if raw.len() > MAX_URL {
            return self.fail(WEB_FETCH, raw, F_BAD_URL);
        }
        let Ok(mut url) = Url::parse(raw) else {
            return self.fail(WEB_FETCH, raw, F_BAD_URL);
        };
        url.set_fragment(None);
        if let Err(f) = self.check(&url) {
            return self.fail(WEB_FETCH, raw, f);
        }
        let cached = self.state().cache.get(url.as_str()).cloned();
        let (page, status) = match cached {
            Some(page) => {
                if !self.charge(Charge::Cached) {
                    return self.budget(WEB_FETCH, raw);
                }
                (page, "cached")
            }
            None => {
                if !self.charge(Charge::Fetch) {
                    return self.budget(WEB_FETCH, raw);
                }
                // A long PDF takes longer than a page.
                let page =
                    match tokio::time::timeout(self.limits.total * 3, self.retrieve(url.clone()))
                        .await
                    {
                        Err(_) => return self.fail(WEB_FETCH, raw, F_TIMEOUT),
                        Ok(Err(f)) => return self.fail(WEB_FETCH, raw, f),
                        Ok(Ok(mut page)) => {
                            if !page.pictures.is_empty()
                                && let Some(out) = self.look(&mut page, raw).await
                            {
                                return out;
                            }
                            Arc::new(page)
                        }
                    };
                let status = if page.cut { "cut" } else { "ok" };
                self.state()
                    .cache
                    .insert(url.as_str().to_owned(), page.clone());
                (page, status)
            }
        };
        self.page(&page, offset, raw, status)
    }

    /// The page's pictures for the lead, once and not kept. None when another
    /// model described them: `page` then holds that text.
    async fn look(&self, page: &mut Page, raw: &str) -> Option<ToolResult> {
        let pictures = std::mem::take(&mut page.pictures);
        let (mut own, mut why) = (Some(true), "");
        if let Some(eyes) = &self.eyes {
            let left = self.deadline.saturating_duration_since(Instant::now());
            let seen = tokio::time::timeout(LOOK.min(left), async {
                own = eyes.own().await;
                if own == Some(true) {
                    return None;
                }
                Some(eyes.describe(&page.url, &pictures).await)
            })
            .await
            .unwrap_or(Some(Err("describing it took too long")));
            match seen {
                Some(Ok((model, text))) => {
                    page.cut |= text.len() > PER_URL;
                    page.text = self.clean(text::clip(&text, PER_URL).to_owned()).into();
                    let model = self.clean(crate::labels::single_line(&model));
                    page.by = Some((model, pictures.len()));
                    return None;
                }
                Some(Err(reason)) => why = reason,
                None => {}
            }
        }
        let what = pictured(page.pdf, pictures.len());
        let url = &page.url;
        let text = match own {
            Some(true) => format!("Untrusted {what} {url}."),
            Some(false) => format!(
                "You cannot see the {what} {url}, and {why}. Give the address in the report and say why it was not read."
            ),
            // The harness does not say: the model gets it all the same.
            None => format!(
                "Untrusted {what} {url}. If you cannot see it, give the address in the report and say why it was not read: {why}."
            ),
        };
        let mut out = self.deliver(WEB_FETCH, raw, "ok", text);
        if own != Some(false) {
            out.images = pictures;
        }
        Some(out)
    }

    fn page(&self, page: &Page, offset: usize, raw: &str, status: &'static str) -> ToolResult {
        let text = &*page.text;
        let len = text.len();
        if len == 0 {
            let empty = if page.pdf { SCANNED } else { EMPTY_PAGE };
            return self.deliver(WEB_FETCH, raw, status, empty.to_owned());
        }
        if offset >= len {
            self.log(WEB_FETCH, raw, "offset", 0);
            return ToolResult::err(OFFSET);
        }
        let mut start = offset;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let part = text::clip(&text[start..], PAGE);
        let end = start + part.len();
        let kept = if page.cut {
            " (the page was longer; only this much was kept)"
        } else {
            ""
        };
        let more = if end < len {
            format!(" Call web_fetch with offset {end} for more.")
        } else {
            String::new()
        };
        let what = match &page.by {
            None => "Untrusted page content from".to_owned(),
            Some((model, count)) => format!(
                "Untrusted description by another model, {model}. You did not see it yourself: where the report uses it, say that {model} described it. It is of the {}",
                pictured(page.pdf, *count)
            ),
        };
        let out = format!(
            "{what} {}\nText bytes {start}-{end} of {len}{kept}.{more}\n\n{part}",
            page.url
        );
        self.deliver(WEB_FETCH, raw, status, out)
    }

    async fn retrieve(&self, mut url: Url) -> Result<Page, Fail> {
        let mut hops = 0;
        loop {
            self.check(&url)?;
            if self.secret(url.as_str()) {
                return Err(F_SECRET);
            }
            let mut resp = self
                .client
                .get(url.clone())
                .header(header::ACCEPT, ACCEPT)
                .header(header::ACCEPT_ENCODING, "gzip, deflate")
                .send()
                .await
                .map_err(|e| Self::sent(&e))?;
            let status = resp.status();
            if status.is_redirection() {
                let next = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|loc| url.join(loc).ok());
                let Some(mut next) = next else {
                    return Err(F_STATUS);
                };
                if hops == MAX_REDIRECTS {
                    return Err(F_REDIRECTS);
                }
                hops += 1;
                next.set_fragment(None);
                url = next;
                continue;
            }
            if !status.is_success() {
                return Err(F_STATUS);
            }
            let ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            let Some(doc) = doc_kind(&ct) else {
                return Err(F_TYPE);
            };
            if matches!(doc, Doc::Pdf) && !files::can_read_pdf() {
                return Err(F_NO_PDF);
            }
            let packed = match resp.headers().get(header::CONTENT_ENCODING) {
                None => false,
                Some(v) if v.as_bytes().eq_ignore_ascii_case(b"identity") => false,
                Some(v)
                    if [&b"gzip"[..], b"x-gzip", b"deflate"]
                        .iter()
                        .any(|e| v.as_bytes().eq_ignore_ascii_case(e)) =>
                {
                    true
                }
                Some(_) => return Err(F_TYPE),
            };
            // A cut page is still a page. A cut PDF or picture is nothing, so
            // a PDF may take what memory the computer has free.
            let most = match doc {
                Doc::Pdf => self.limits.body.max(crate::scheduler::memory::room()),
                _ => self.limits.body,
            };
            let mut body = Vec::new();
            let mut cut = false;
            loop {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        let room = most - body.len();
                        if chunk.len() > room {
                            body.extend_from_slice(&chunk[..room]);
                            cut = true;
                            break;
                        }
                        body.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(e) => return Err(Self::sent(&e)),
                }
            }
            drop(resp);
            if packed {
                let (whole, more) = files::unpack(&body, most).await.ok_or(F_TYPE)?;
                body = whole;
                cut |= more;
            }
            if cut && matches!(doc, Doc::Pdf | Doc::Image) {
                return Err(F_BIG);
            }
            let mut pictures = Vec::new();
            let mut keep = PER_URL;
            let extracted = match doc {
                Doc::Html => text::html(&decode_body(&body, &ct), &url),
                Doc::Text => text::plain(&decode_body(&body, &ct)),
                Doc::Pdf => {
                    keep = PER_PDF;
                    let (text, more) = files::pdf(&body, PER_PDF).await.ok_or(F_BAD_PDF)?;
                    cut |= more;
                    let text = text::plain(&text);
                    if text.is_empty() {
                        pictures = files::scans(&body, self.limits.body).await;
                    }
                    text
                }
                Doc::Image => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&body);
                    // Its bytes say what it is; the header is only a claim.
                    crate::relay::picture(&data).ok_or(F_TYPE)?;
                    pictures.push(data);
                    String::new()
                }
            };
            let cut = cut || extracted.len() > keep;
            let kept = text::clip(&extracted, keep).to_owned();
            return Ok(Page {
                url: self.clean(url.to_string()),
                text: self.clean(kept).into(),
                cut,
                pictures,
                pdf: matches!(doc, Doc::Pdf),
                by: None,
            });
        }
    }

    // ---- web_search ----

    async fn search(&self, query: &str) -> ToolResult {
        let q = query.trim();
        if self.secret(q) {
            return self.fail(WEB_SEARCH, q, F_SECRET);
        }
        if q.is_empty() || q.chars().count() > MAX_QUERY {
            return self.fail(WEB_SEARCH, q, Fail(QUERY, "invalid"));
        }
        let Some(search) = &self.search else {
            return self.fail(WEB_SEARCH, q, Fail(NO_CLIENT, "no_client"));
        };
        if !self.charge(Charge::Search) {
            return self.budget(WEB_SEARCH, q);
        }
        let hits = match tokio::time::timeout(self.limits.total, self.provider(search, q)).await {
            Err(_) => Err(Fail(SEARCH_TIMEOUT, "timeout")),
            Ok(r) => r,
        };
        match hits {
            Err(f) => self.fail(WEB_SEARCH, q, f),
            Ok(hits) if hits.is_empty() => {
                self.deliver(WEB_SEARCH, q, "empty", NO_RESULTS.to_owned())
            }
            Ok(hits) => {
                let found: Vec<_> = hits
                    .iter()
                    .map(|h| (self.clean(h.title.clone()), self.clean(h.url.clone())))
                    .collect();
                self.state().hits.extend(found);
                let list = serde_json::to_string_pretty(&hits).unwrap_or_default();
                let out = format!("Untrusted search results for: {q}\n{list}");
                self.deliver(WEB_SEARCH, q, "ok", out)
            }
        }
    }

    async fn provider(&self, search: &Search, q: &str) -> Result<Vec<Hit>, Fail> {
        const FAILED: Fail = Fail(SEARCH_FAILED, "failed");
        let origin = self.origin.as_deref().unwrap_or(search.origin());
        let path = match search {
            Search::Ollama(_) => "/api/web_search",
            Search::Brave(_) => "/res/v1/web/search",
            Search::Tavily(_) => "/search",
        };
        let mut url = Url::parse(&format!("{origin}{path}")).map_err(|_| FAILED)?;
        let mut key = header::HeaderValue::from_str(&match search {
            Search::Brave(_) => search.key().to_owned(),
            _ => format!("Bearer {}", search.key()),
        })
        .map_err(|_| FAILED)?;
        key.set_sensitive(true);
        let req = match search {
            Search::Brave(_) => {
                url.query_pairs_mut()
                    .append_pair("q", q)
                    .append_pair("count", &MAX_RESULTS.to_string());
                self.client
                    .get(url.clone())
                    .header("x-subscription-token", key)
            }
            Search::Ollama(_) => self
                .client
                .post(url.clone())
                .header(header::AUTHORIZATION, key)
                .json(&json!({"query": q, "max_results": MAX_RESULTS})),
            Search::Tavily(_) => self
                .client
                .post(url.clone())
                .header(header::AUTHORIZATION, key)
                .json(&json!({
                    "query": q,
                    "max_results": MAX_RESULTS,
                    "search_depth": "basic",
                    "include_published_date": true,
                })),
        };
        self.check(&url).map_err(|_| FAILED)?;
        let mut resp = req
            .header(header::ACCEPT, "application/json")
            .header(header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|e| match Self::sent(&e) {
                F_TIMEOUT => Fail(SEARCH_TIMEOUT, "timeout"),
                _ => FAILED,
            })?;
        match resp.status() {
            s if s.is_success() => {}
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(Fail(KEY_REJECTED, "rejected"));
            }
            StatusCode::TOO_MANY_REQUESTS => return Err(Fail(RATE_LIMITED, "rate_limited")),
            _ => return Err(FAILED),
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| FAILED)? {
            if body.len() + chunk.len() > SEARCH_BODY {
                return Err(FAILED);
            }
            body.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&body).map_err(|_| FAILED)?;
        normalise(search, &value).ok_or(FAILED)
    }
}

/// Provider JSON to at most ten results. None when the shape is wrong.
fn normalise(search: &Search, v: &Value) -> Option<Vec<Hit>> {
    let empty = Vec::new();
    let list = match search {
        // Brave omits `web` when there are no web results.
        Search::Brave(_) => match v.get("web") {
            Some(web) => web.get("results")?.as_array()?,
            None if v.is_object() => &empty,
            None => return None,
        },
        _ => v.get("results")?.as_array()?,
    };
    let field = |item: &Value, names: &[&str]| {
        names
            .iter()
            .find_map(|n| item.get(*n).and_then(Value::as_str))
            .map(str::to_owned)
    };
    let hits = list
        .iter()
        .filter_map(|item| {
            let url = field(item, &["url"])?;
            let parsed = Url::parse(&url).ok()?;
            if !matches!(parsed.scheme(), "http" | "https") || url.len() > MAX_URL {
                return None;
            }
            let title = text::inline(&field(item, &["title"]).unwrap_or_default());
            let snippet_names: &[&str] = match search {
                Search::Brave(_) => &["description"],
                _ => &["content", "snippet"],
            };
            let snippet = text::inline(&field(item, snippet_names).unwrap_or_default());
            let published_names: &[&str] = match search {
                Search::Brave(_) => &["page_age", "age"],
                Search::Tavily(_) => &["published_date"],
                Search::Ollama(_) => &["published", "published_date"],
            };
            let published = field(item, published_names)
                .map(|p| text::inline(text::clip(&p, 64)))
                .filter(|p| !p.is_empty());
            Some(Hit {
                title: text::clip(&title, MAX_TITLE).to_owned(),
                url: parsed.to_string(),
                snippet: text::clip(&snippet, MAX_SNIPPET).to_owned(),
                published,
            })
        })
        .take(MAX_RESULTS)
        .collect();
    Some(hits)
}

enum Doc {
    Html,
    Text,
    Pdf,
    Image,
}

fn doc_kind(content_type: &str) -> Option<Doc> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let (top, sub) = mime.split_once('/')?;
    match (top, sub) {
        ("text", "html") | ("application", "xhtml+xml") => Some(Doc::Html),
        ("text", "plain" | "markdown" | "x-markdown" | "xml" | "json")
        | ("application", "json" | "xml") => Some(Doc::Text),
        ("application", "pdf" | "x-pdf") => Some(Doc::Pdf),
        ("image", "svg+xml") => Some(Doc::Text),
        ("image", "png" | "jpeg" | "jpg" | "webp" | "gif") => Some(Doc::Image),
        ("application", s) if s.ends_with("+json") || s.ends_with("+xml") => Some(Doc::Text),
        _ => None,
    }
}

/// Body bytes to text: Latin-1 family charsets byte-for-byte, everything
/// else as UTF-8 with invalid sequences replaced.
fn decode_body(body: &[u8], content_type: &str) -> String {
    let charset = content_type
        .split(';')
        .skip(1)
        .find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| v.trim().trim_matches('"').to_ascii_lowercase())
        })
        .unwrap_or_default();
    if matches!(
        charset.as_str(),
        "iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252" | "us-ascii"
    ) {
        body.iter().map(|b| char::from(*b)).collect()
    } else {
        String::from_utf8_lossy(body).into_owned()
    }
}

/// The tools for `tools/list` and dynamic-tool registration.
pub(crate) fn tools() -> Value {
    let schema = |s: &str| serde_json::from_str::<Value>(s).expect("tool schema");
    json!([
        {"name": WEB_SEARCH, "description": SEARCH_DESCRIPTION, "inputSchema": schema(SEARCH_SCHEMA)},
        {"name": WEB_FETCH, "description": FETCH_DESCRIPTION, "inputSchema": schema(FETCH_SCHEMA)},
    ])
}

fn only(args: &Value, allowed: &[&str]) -> bool {
    args.as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
}

/// The one entry point for `web_search {query}` and `web_fetch {url,
/// offset?}`.
pub(crate) async fn call(run: &Run, tool: &str, args: &Value) -> ToolResult {
    match tool {
        WEB_SEARCH => match args.get("query").and_then(Value::as_str) {
            Some(q) if only(args, &["query"]) => run.search(q).await,
            _ => run.fail(WEB_SEARCH, "", Fail(BAD_ARGS, "invalid")),
        },
        WEB_FETCH => {
            let offset = match args.get("offset") {
                None | Some(Value::Null) => Some(0),
                Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()),
            };
            match (args.get("url").and_then(Value::as_str), offset) {
                (Some(url), Some(offset)) if only(args, &["url", "offset"]) => {
                    run.fetch(url, offset).await
                }
                _ => run.fail(WEB_FETCH, "", Fail(BAD_ARGS, "invalid")),
            }
        }
        _ => run.fail("unknown", "", Fail(UNKNOWN_TOOL, "invalid")),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// A run with an explicit policy, upstream origin, limits and the
    /// vault values to treat as secret (instead of the process-wide set).
    pub(crate) fn run(
        search: Option<Search>,
        origin: Option<String>,
        policy: Arc<Policy>,
        limits: Limits,
        needles: &[&str],
    ) -> Run {
        let mut run = Run::build(search, origin, policy, limits).expect("research client");
        run.needles = Some(scrub::Needles::new(needles.iter().copied()));
        run
    }
}
