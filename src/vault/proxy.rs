//! Key proxy for OpenCode. OpenCode never holds a real provider key: each run
//! gets a throwaway `sfp_` token and a base URL; this proxy checks the token,
//! looks up the current vault key and forwards one allowlisted request to the
//! pinned upstream with the real key.
//!
//! Transport: an owner-only (0600) unix socket under SF_STATE, never a host
//! TCP port. OpenCode runs without a network; a forwarder inside its sandbox
//! carries bytes from `127.0.0.1:SANDBOX_PORT` to this socket unchanged, so
//! the only Host this proxy accepts is `AUTHORITY`. The router has no app
//! auth middleware: the lease token is the only credential it knows.
//!
//! Research runs on OpenCode in client mode get a second kind of lease: an
//! `sfr_` token for `POST /research/mcp`, the daemon's research web tools as
//! an MCP server for that one run. A research token is never a provider key
//! and a provider token never opens the research route.
//!
//! Every error is a fixed string. Nothing here logs a header, body, token or
//! key.
use super::{
    Error, Resolved, Secret, Vault,
    providers::{self, Ai, Auth, PROVIDERS, Provider},
};
use crate::{auth::LOCAL, research::child::Child};
use anyhow::Context;
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::Instant,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// The port the in-sandbox forwarder listens on inside OpenCode's network
/// namespace. OpenCode's baseURL is `http://127.0.0.1:4319/<provider id>`.
pub(crate) const SANDBOX_PORT: u16 = 4319;
/// The only Host header the proxy accepts.
pub(crate) const AUTHORITY: &str = "127.0.0.1:4319";
/// Socket file name under SF_STATE.
const SOCKET: &str = "vault-proxy.sock";
/// The research MCP route: the daemon's web tools for one client-mode run.
pub(crate) const RESEARCH_PATH: &str = "/research/mcp";
/// A research MCP message is small: a tool name and its arguments.
const MAX_MCP_BODY: usize = 64 * 1024;

const MAX_BODY: usize = 32 * 1024 * 1024;
const IN_FLIGHT: usize = 16;
const FIRST_BYTE: Duration = Duration::from_secs(600);
const CHUNK_GAP: Duration = Duration::from_secs(300);
const CONNECT: Duration = Duration::from_secs(10);
const MAX_TTL: Duration = Duration::from_secs(48 * 3600);
const TOUCH_EVERY: Duration = Duration::from_secs(60);
pub(super) const AGENT: &str = concat!("Subfloor/", env!("CARGO_PKG_VERSION"), " (vault proxy)");

const REFUSED: &str = "Subfloor vault proxy: request refused.";
const NOT_FOUND: &str = "Subfloor vault proxy: not found.";
const METHOD: &str = "Subfloor vault proxy: method not allowed.";
const MALFORMED: &str = "Subfloor vault proxy: malformed request.";
const BAD_TOKEN: &str = "Subfloor vault proxy: this run token is not valid.";
const TOO_LARGE: &str = "Subfloor vault proxy: the request body is larger than 32 MiB.";
const BUSY: &str = "Subfloor vault proxy: too many requests in flight. Retry shortly.";
const LOCKED: &str = "Subfloor vault: the vault is locked. Restore vault.key or reset the vault key in Settings → Vault.";
const NO_KEY: &str =
    "Subfloor vault: no key is stored for this provider. Add one in Settings → Vault.";
const NO_VALUE: &str =
    "Subfloor vault: the stored key needs a value. Paste it again with Rotate in Settings → Vault.";
const UNREADABLE: &str =
    "Subfloor vault: the stored key could not be opened. Rotate it in Settings → Vault.";
const UNAVAILABLE: &str = "Subfloor vault: the vault is unavailable.";
const BAD_BASE: &str = "Subfloor vault: the stored base URL cannot be used.";
pub(super) const REJECTED: &str =
    "Subfloor vault: the provider rejected the stored key. Rotate it in Settings → Vault.";
const UNREACHABLE: &str = "Subfloor vault: could not reach the provider.";
const TIMEOUT: &str = "Subfloor vault: the provider did not answer in time.";
const REDIRECT: &str =
    "Subfloor vault: the provider answered with a redirect, which is not followed.";
const BAD_RESEARCH_TOKEN: &str = "Subfloor research: this run token is not valid.";
const MCP_METHOD: &str = "Subfloor research: only POST is supported.";
const MCP_BODY: &str = "Subfloor research: the message is too large.";

/// Where the proxy reads keys and records their use. The daemon uses the
/// vault; tests use an in-memory fake.
pub(super) trait Keys: Send + Sync + 'static {
    fn resolve(
        &self,
        kind: &'static str,
        alias: Option<String>,
        project: Option<Uuid>,
    ) -> impl Future<Output = Result<Option<Resolved>, Error>> + Send;
    fn touch(&self, id: Uuid) -> impl Future<Output = ()> + Send;
    /// The provider answered 401/403 to this value version.
    fn rejected(
        &self,
        id: Uuid,
        version: i32,
        base_url: Option<String>,
    ) -> impl Future<Output = ()> + Send;
}

impl Keys for &'static Vault {
    async fn resolve(
        &self,
        kind: &'static str,
        alias: Option<String>,
        project: Option<Uuid>,
    ) -> Result<Option<Resolved>, Error> {
        Vault::resolve(self, kind, alias.as_deref(), project).await
    }
    async fn touch(&self, id: Uuid) {
        let _ = Vault::touch(self, id).await;
    }
    async fn rejected(&self, id: Uuid, version: i32, base_url: Option<String>) {
        let _ = self
            .record_check(id, version, base_url.as_deref(), "rejected", None)
            .await;
    }
}

// ---- leases ----

/// What a lease opens.
#[derive(Clone)]
enum Scope {
    /// One provider's AI routes with the vault key of `kind` (and `alias`).
    Provider {
        kind: &'static str,
        alias: Option<String>,
    },
    /// The research MCP route for one run; `listed` is set once the harness
    /// has read the tool list.
    Research {
        child: Weak<Child>,
        listed: Arc<AtomicBool>,
    },
}

struct Grant {
    hash: [u8; 32],
    login: String,
    project: Option<Uuid>,
    scope: Scope,
    expires: Instant,
    /// Dropped with the grant; every stream of this lease then ends.
    live: watch::Sender<()>,
}

/// What a valid token grants, copied out of the registry.
struct Pass {
    login: String,
    project: Option<Uuid>,
    scope: Scope,
    expires: Instant,
    live: watch::Receiver<()>,
}

/// Holds only SHA-256 digests of tokens, never a token.
#[derive(Default)]
struct Registry(Mutex<Vec<Grant>>);

/// Constant-time equality of two digests.
fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

impl Registry {
    fn find(&self, hash: &[u8; 32]) -> Option<Pass> {
        let now = Instant::now();
        let mut grants = self.0.lock().expect("lease registry");
        grants.retain(|g| g.expires > now);
        // Compare against every grant; no early exit on a match.
        let mut found = None;
        for (i, g) in grants.iter().enumerate() {
            if same(&g.hash, hash) {
                found = Some(i);
            }
        }
        let g = &grants[found?];
        Some(Pass {
            login: g.login.clone(),
            project: g.project,
            scope: g.scope.clone(),
            expires: g.expires,
            live: g.live.subscribe(),
        })
    }

    fn revoke(&self, hash: &[u8; 32]) {
        self.0
            .lock()
            .expect("lease registry")
            .retain(|g| !same(&g.hash, hash));
    }
}

/// A run's proxy token. Dropping it revokes the token and ends its streams.
/// No Debug or Clone: the token is a credential for the run's lifetime.
pub(crate) struct Lease {
    token: Secret,
    hash: [u8; 32],
    registry: Arc<Registry>,
    listed: Option<Arc<AtomicBool>>,
}

impl Lease {
    /// `sfp_` + 43 base64url characters. Give it to OpenCode where the
    /// provider SDK expects its API key (`apiKey`, sent as
    /// `Authorization: Bearer`, or `x-api-key` for anthropic). A research
    /// lease's token is `sfr_` + 43 characters, for the MCP route only.
    pub(crate) fn token(&self) -> &Secret {
        &self.token
    }

    /// A research lease: whether the harness has read the tool list through
    /// it. Always false for a provider lease.
    pub(crate) fn listed(&self) -> bool {
        self.listed
            .as_ref()
            .is_some_and(|l| l.load(Ordering::SeqCst))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.registry.revoke(&self.hash);
    }
}

const PROVIDER_PREFIX: &str = "sfp_";
const RESEARCH_PREFIX: &str = "sfr_";

fn mint(prefix: &str) -> Option<(Secret, [u8; 32])> {
    let mut raw = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(&mut *raw).ok()?;
    let token = Zeroizing::new(format!(
        "{prefix}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(*raw)
    ));
    let hash = digest(&token);
    Some((Secret(token), hash))
}

// ---- the proxy ----

pub(super) struct Proxy<K> {
    keys: K,
    leases: Arc<Registry>,
    client: reqwest::Client,
    slots: Arc<Semaphore>,
    /// Test-only upstream origins (see `providers::test_origins`).
    origins: HashMap<&'static str, String>,
    /// The daemon's own TCP port; never an upstream.
    daemon_port: u16,
    touched: Mutex<HashMap<Uuid, Instant>>,
}

impl<K: Keys> Proxy<K> {
    pub(super) fn new(
        keys: K,
        origins: HashMap<&'static str, String>,
        daemon_port: u16,
    ) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .connect_timeout(CONNECT)
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .context("vault proxy client")?;
        Ok(Self {
            keys,
            leases: Arc::default(),
            client,
            slots: Arc::new(Semaphore::new(IN_FLIGHT)),
            origins,
            daemon_port,
            touched: Mutex::default(),
        })
    }

    /// Mint a run token for an owner run. None for a non-owner login, a kind
    /// without an AI upstream, or an alias that does not fit the kind.
    pub(super) fn lease(
        &self,
        login: &str,
        project: Option<Uuid>,
        kind: &str,
        alias: Option<&str>,
        ttl: Duration,
    ) -> Option<Lease> {
        if login != LOCAL {
            return None;
        }
        let p = providers::find(kind).filter(|p| p.ai.is_some())?;
        let alias = match (p.kind == "openai-compatible", alias) {
            (true, Some(a)) => Some(super::routes::alias(a).ok()?),
            (false, None) => None,
            _ => return None,
        };
        let scope = Scope::Provider {
            kind: p.kind,
            alias,
        };
        self.grant(login, project, scope, PROVIDER_PREFIX, ttl)
    }

    /// Mint a research MCP token for an owner's client-mode research run.
    /// The route answers with `child`'s web tools until the lease is
    /// dropped. None for a non-owner login.
    pub(super) fn research_lease(
        &self,
        login: &str,
        child: Weak<Child>,
        ttl: Duration,
    ) -> Option<Lease> {
        if login != LOCAL {
            return None;
        }
        let listed = Arc::new(AtomicBool::new(false));
        let scope = Scope::Research {
            child,
            listed: listed.clone(),
        };
        let mut lease = self.grant(login, None, scope, RESEARCH_PREFIX, ttl)?;
        lease.listed = Some(listed);
        Some(lease)
    }

    fn grant(
        &self,
        login: &str,
        project: Option<Uuid>,
        scope: Scope,
        prefix: &str,
        ttl: Duration,
    ) -> Option<Lease> {
        let (token, hash) = mint(prefix)?;
        let grant = Grant {
            hash,
            login: login.to_owned(),
            project,
            scope,
            expires: Instant::now() + ttl.min(MAX_TTL),
            live: watch::channel(()).0,
        };
        let now = Instant::now();
        let mut grants = self.leases.0.lock().expect("lease registry");
        grants.retain(|g| g.expires > now);
        grants.push(grant);
        drop(grants);
        Some(Lease {
            token,
            hash,
            registry: self.leases.clone(),
            listed: None,
        })
    }

    fn touch(self: &Arc<Self>, id: Uuid) {
        let now = Instant::now();
        let mut seen = self.touched.lock().expect("vault touch");
        if seen
            .get(&id)
            .is_some_and(|t| now.duration_since(*t) < TOUCH_EVERY)
        {
            return;
        }
        seen.insert(id, now);
        drop(seen);
        let me = self.clone();
        tokio::spawn(async move { me.keys.touch(id).await });
    }

    /// The upstream base for a resolved entry, or None when it may not be used.
    fn base(&self, p: &Provider, ai: &Ai, r: &Resolved) -> Option<String> {
        let base = if p.kind == "openai-compatible" {
            r.base_url.clone()?
        } else {
            providers::rebase(ai.upstream, self.origins.get(p.kind).map(String::as_str))
        };
        safe_base(&base, self.daemon_port).then_some(base)
    }

    async fn serve(self: Arc<Self>, req: Request) -> Response {
        let (parts, body) = req.into_parts();
        let h = &parts.headers;
        let mut hosts = h.get_all(header::HOST).iter();
        let host = matches!((hosts.next(), hosts.next()), (Some(v), None) if v == AUTHORITY);
        if !host || parts.uri.scheme().is_some() || h.contains_key(header::ORIGIN) {
            return reply(StatusCode::FORBIDDEN, REFUSED);
        }
        if parts.method == Method::OPTIONS {
            return reply(StatusCode::METHOD_NOT_ALLOWED, METHOD);
        }
        if parts.uri.path() == RESEARCH_PATH {
            return self.research(&parts, body).await;
        }
        let (p, ai, alias, path) = match matched(parts.method.as_str(), parts.uri.path()) {
            Some(Matched::Forward(p, ai, alias, path)) => (p, ai, alias, path),
            Some(Matched::Decline) | None => return reply(StatusCode::NOT_FOUND, NOT_FOUND),
        };
        if h.contains_key(header::UPGRADE) {
            return reply(StatusCode::BAD_REQUEST, MALFORMED);
        }
        let Some(pass) = presented(h, ai.client_auth).and_then(|t| self.leases.find(&digest(t)))
        else {
            return reply(StatusCode::UNAUTHORIZED, BAD_TOKEN);
        };
        let Scope::Provider {
            kind: granted,
            alias: granted_alias,
        } = &pass.scope
        else {
            return reply(StatusCode::UNAUTHORIZED, BAD_TOKEN);
        };
        if pass.login != LOCAL || *granted != p.kind || *granted_alias != alias {
            return reply(StatusCode::UNAUTHORIZED, BAD_TOKEN);
        }
        let declared = h
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        if declared.is_some_and(|n| n > MAX_BODY as u64) {
            return reply(StatusCode::PAYLOAD_TOO_LARGE, TOO_LARGE);
        }
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            let mut busy = reply(StatusCode::TOO_MANY_REQUESTS, BUSY);
            busy.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return busy;
        };
        // The vault's own conditions use statuses providers do not send, so
        // OpenCode reports them without retrying and Subfloor can tell them
        // apart from the provider's answers: 423 locked, 424 no usable key.
        let resolved = match self.keys.resolve(p.kind, alias, pass.project).await {
            Ok(Some(r)) => r,
            Ok(None) => return reply(StatusCode::FAILED_DEPENDENCY, NO_KEY),
            Err(Error::Locked(_)) => return reply(StatusCode::LOCKED, LOCKED),
            Err(Error::NoValue) => return reply(StatusCode::FAILED_DEPENDENCY, NO_VALUE),
            Err(Error::Unreadable) => return reply(StatusCode::FAILED_DEPENDENCY, UNREADABLE),
            Err(_) => return reply(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE),
        };
        let Some(base) = self.base(p, ai, &resolved) else {
            return reply(StatusCode::FAILED_DEPENDENCY, BAD_BASE);
        };
        let mut url = format!("{}{path}", base.trim_end_matches('/'));
        if let Some(query) = parts.uri.query().filter(|_| ai.keep_query) {
            url.push('?');
            url.push_str(query);
        }
        let Ok(body) = axum::body::to_bytes(body, MAX_BODY).await else {
            return reply(StatusCode::PAYLOAD_TOO_LARGE, TOO_LARGE);
        };
        let key = resolved.value.expose();
        let Some(headers) = upstream_headers(h, ai, key) else {
            return reply(StatusCode::FAILED_DEPENDENCY, UNREADABLE);
        };
        self.touch(resolved.id);
        let send = self.client.post(url).headers(headers).body(body).send();
        let mut live = pass.live;
        let until = pass.expires;
        let upstream = tokio::select! {
            sent = tokio::time::timeout(FIRST_BYTE, send) => match sent {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => return reply(StatusCode::BAD_GATEWAY, UNREACHABLE),
                Err(_) => return reply(StatusCode::GATEWAY_TIMEOUT, TIMEOUT),
            },
            _ = live.changed() => return reply(StatusCode::UNAUTHORIZED, BAD_TOKEN),
            _ = tokio::time::sleep_until(until) => return reply(StatusCode::UNAUTHORIZED, BAD_TOKEN),
        };
        let status = upstream.status();
        if status.is_redirection() {
            return reply(StatusCode::BAD_GATEWAY, REDIRECT);
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            self.keys
                .rejected(resolved.id, resolved.version, resolved.base_url.clone())
                .await;
            return reply(status, REJECTED);
        }
        let mut out = Response::builder().status(status);
        for (name, value) in upstream.headers() {
            if keep(name.as_str()) && !contains(value.as_bytes(), key.as_bytes()) {
                out = out.header(name, value);
            }
        }
        drop(resolved);
        let flow = Flow {
            upstream,
            live,
            until,
            _slot: slot,
        };
        out.body(relay(flow))
            .unwrap_or_else(|_| reply(StatusCode::BAD_GATEWAY, UNREACHABLE))
    }
}

impl<K: Keys> Proxy<K> {
    /// `POST /research/mcp`: one MCP JSON-RPC message for the run whose
    /// research token is presented. Streamable HTTP without streams: one
    /// JSON answer, 202 for a notification, 405 for the event stream.
    async fn research(&self, parts: &axum::http::request::Parts, body: Body) -> Response {
        if parts.method != Method::POST {
            return reply(StatusCode::METHOD_NOT_ALLOWED, MCP_METHOD);
        }
        let h = &parts.headers;
        if h.contains_key(header::UPGRADE) {
            return reply(StatusCode::BAD_REQUEST, MALFORMED);
        }
        let Some(pass) = research_token(h).and_then(|t| self.leases.find(&digest(t))) else {
            return reply(StatusCode::UNAUTHORIZED, BAD_RESEARCH_TOKEN);
        };
        let Scope::Research { child, listed } = &pass.scope else {
            return reply(StatusCode::UNAUTHORIZED, BAD_RESEARCH_TOKEN);
        };
        let Some(child) = child.upgrade().filter(|_| pass.login == LOCAL) else {
            return reply(StatusCode::UNAUTHORIZED, BAD_RESEARCH_TOKEN);
        };
        let declared = h
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        if declared.is_some_and(|n| n > MAX_MCP_BODY as u64) {
            return reply(StatusCode::PAYLOAD_TOO_LARGE, MCP_BODY);
        }
        let Ok(raw) = axum::body::to_bytes(body, MAX_MCP_BODY).await else {
            return reply(StatusCode::PAYLOAD_TOO_LARGE, MCP_BODY);
        };
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(&raw) else {
            return json_reply(StatusCode::BAD_REQUEST, crate::research::mcp::parse_error());
        };
        let lists = message["method"] == "tools/list";
        let mut live = pass.live;
        let answer = tokio::select! {
            answer = child.mcp(message) => answer,
            _ = live.changed() => return reply(StatusCode::UNAUTHORIZED, BAD_RESEARCH_TOKEN),
            _ = tokio::time::sleep_until(pass.expires) => {
                return reply(StatusCode::UNAUTHORIZED, BAD_RESEARCH_TOKEN);
            }
        };
        match answer {
            Some(answer) => {
                if lists && answer.get("result").is_some() {
                    listed.store(true, Ordering::SeqCst);
                }
                json_reply(StatusCode::OK, answer)
            }
            None => {
                let mut accepted = Response::new(Body::empty());
                *accepted.status_mut() = StatusCode::ACCEPTED;
                accepted
            }
        }
    }
}

/// The research token from the one `Authorization: Bearer sfr_…` header.
fn research_token(h: &HeaderMap) -> Option<&str> {
    let mut all = h.get_all(header::AUTHORIZATION).iter();
    let (Some(value), None) = (all.next(), all.next()) else {
        return None;
    };
    let token = value.to_str().ok()?.strip_prefix("Bearer ")?;
    well_formed(token, RESEARCH_PREFIX).then_some(token)
}

fn well_formed(token: &str, prefix: &str) -> bool {
    token.len() == 47
        && token.starts_with(prefix)
        && token[4..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn json_reply(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// HTTPS or a literal loopback http base (the vault's own rule), and never
/// the daemon's own listener on any loopback address.
pub(super) fn safe_base(raw: &str, daemon_port: u16) -> bool {
    if !crate::runner::opencode::endpoint(raw) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let host = url.host_str().unwrap_or("");
    let local = match host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => host.is_empty() || host == "localhost" || host.ends_with(".localhost"),
    };
    !(local && url.port_or_known_default() == Some(daemon_port))
}

enum Matched {
    Forward(&'static Provider, &'static Ai, Option<String>, &'static str),
    Decline,
}

/// `/<provider id>/<path>` against the per-kind allowlist. Exact string
/// match, so encoded or dot segments never match.
fn matched(method: &str, path: &str) -> Option<Matched> {
    let (id, _) = path.strip_prefix('/')?.split_once('/')?;
    let rest = &path[id.len() + 1..];
    let builtin = PROVIDERS.iter().find(|p| {
        p.ai.as_ref()
            .is_some_and(|a| !a.opencode_id.is_empty() && a.opencode_id == id)
    });
    let (p, alias) = match builtin {
        Some(p) => (p, None),
        None => (
            providers::find("openai-compatible")?,
            Some(super::routes::alias(id).ok()?),
        ),
    };
    let ai = p.ai.as_ref()?;
    if let Some(&(_, allowed)) = ai.paths.iter().find(|(m, x)| *m == method && *x == rest) {
        return Some(Matched::Forward(p, ai, alias, allowed));
    }
    ai.decline
        .iter()
        .any(|(m, x)| *m == method && *x == rest)
        .then_some(Matched::Decline)
}

/// The run token from the header the provider's SDK puts its key in.
fn presented(h: &HeaderMap, auth: Auth) -> Option<&str> {
    let name = match auth {
        Auth::Bearer => header::AUTHORIZATION,
        Auth::Header(n) => HeaderName::from_static(n),
    };
    let mut all = h.get_all(&name).iter();
    let (Some(value), None) = (all.next(), all.next()) else {
        return None;
    };
    let value = value.to_str().ok()?;
    let token = match auth {
        Auth::Bearer => value.strip_prefix("Bearer ")?,
        Auth::Header(_) => value,
    };
    well_formed(token, PROVIDER_PREFIX).then_some(token)
}

/// The real key in the provider's auth header, marked sensitive.
pub(super) fn credential(auth: Auth, key: &str) -> Option<(HeaderName, HeaderValue)> {
    let (name, text) = match auth {
        Auth::Bearer => (
            header::AUTHORIZATION,
            Zeroizing::new(format!("Bearer {key}")),
        ),
        Auth::Header(n) => (HeaderName::from_static(n), Zeroizing::new(key.to_owned())),
    };
    let mut value = HeaderValue::from_str(&text).ok()?;
    value.set_sensitive(true);
    Some((name, value))
}

/// Only content-type, accept and the kind's own headers go upstream, plus our
/// user-agent, identity encoding and the real key.
fn upstream_headers(h: &HeaderMap, ai: &Ai, key: &str) -> Option<HeaderMap> {
    let mut out = HeaderMap::new();
    for name in ["content-type", "accept"].iter().chain(ai.forward) {
        for value in h.get_all(*name) {
            out.append(HeaderName::from_static(name), value.clone());
        }
    }
    out.insert(header::USER_AGENT, HeaderValue::from_static(AGENT));
    out.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    let (name, value) = credential(ai.upstream_auth, key)?;
    out.insert(name, value);
    Some(out)
}

/// Response headers OpenCode needs; everything else (set-cookie, location,
/// server, framing) is dropped.
fn keep(name: &str) -> bool {
    matches!(
        name,
        "content-type"
            | "content-encoding"
            | "cache-control"
            | "retry-after"
            | "request-id"
            | "x-request-id"
    ) || name.starts_with("x-ratelimit-")
        || name.starts_with("anthropic-ratelimit-")
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn reply(status: StatusCode, message: &'static str) -> Response {
    let body = serde_json::json!({
        "type": "error",
        "error": {"type": "subfloor_vault", "message": message},
    });
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// One upstream response being streamed back. Holds its in-flight slot.
struct Flow {
    upstream: reqwest::Response,
    live: watch::Receiver<()>,
    until: Instant,
    _slot: OwnedSemaphorePermit,
}

enum Step {
    Chunk(Bytes),
    End,
    Cut,
}

/// Stream chunk by chunk, unbuffered. A chunk gap over 300 s, an upstream
/// error, or the lease being revoked or expiring cuts the response short (an
/// error, so the client never mistakes it for a complete answer).
fn relay(flow: Flow) -> Body {
    Body::from_stream(futures_util::stream::unfold(
        Some(flow),
        |state| async move {
            let mut f = state?;
            let step = tokio::select! {
                next = tokio::time::timeout(CHUNK_GAP, f.upstream.chunk()) => match next {
                    Ok(Ok(Some(bytes))) => Step::Chunk(bytes),
                    Ok(Ok(None)) => Step::End,
                    _ => Step::Cut,
                },
                _ = f.live.changed() => Step::Cut,
                _ = tokio::time::sleep_until(f.until) => Step::Cut,
            };
            match step {
                Step::Chunk(bytes) => Some((Ok(bytes), Some(f))),
                Step::End => None,
                Step::Cut => Some((Err(std::io::Error::other("stream cut")), None)),
            }
        },
    ))
}

async fn handle<K: Keys>(State(proxy): State<Arc<Proxy<K>>>, req: Request) -> Response {
    proxy.serve(req).await
}

/// Transport-agnostic: the daemon serves it on the unix socket; tests drive
/// it the same way over their own socket.
pub(super) fn router<K: Keys>(proxy: Arc<Proxy<K>>) -> Router {
    Router::new().fallback(handle::<K>).with_state(proxy)
}

// ---- process-wide instance ----

static PROXY: OnceLock<(Arc<Proxy<&'static Vault>>, PathBuf)> = OnceLock::new();

/// Bind `$SF_STATE/vault-proxy.sock` (0600; SF_STATE is checked 0700) and
/// serve the proxy. Call once, after `vault::init`.
pub(crate) async fn start(state: &Path, daemon_port: u16) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let vault: &'static Vault = super::get()
        .map(|v| &**v)
        .context("vault not initialised")?;
    let path = state.join(SOCKET);
    anyhow::ensure!(
        path.as_os_str().len() < 100,
        "SF_STATE is too long for the vault proxy socket; use a shorter path"
    );
    if path.symlink_metadata().is_ok() {
        std::fs::remove_file(&path)?;
    }
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let proxy = Arc::new(Proxy::new(vault, providers::test_origins(), daemon_port)?);
    PROXY
        .set((proxy.clone(), path))
        .map_err(|_| anyhow::anyhow!("vault proxy already started"))?;
    tokio::spawn(async move {
        if axum::serve(listener, router(proxy)).await.is_err() {
            eprintln!("Vault key proxy stopped.");
        }
    });
    Ok(())
}

/// The daemon's own TCP port, which no upstream or probe may target.
pub(crate) fn daemon_port() -> u16 {
    PROXY.get().map_or(0, |(p, _)| p.daemon_port)
}

/// The proxy's unix socket, for binding into the OpenCode sandbox.
pub(crate) fn socket() -> Option<&'static Path> {
    PROXY.get().map(|(_, path)| path.as_path())
}

/// Mint a run token for an owner run of `kind` (and `alias` for
/// openai-compatible) in `project`. Keep the Lease for the run's lifetime;
/// dropping it revokes the token. `ttl` is capped at 48 hours.
pub(crate) fn lease(
    login: &str,
    project: Option<Uuid>,
    kind: &str,
    alias: Option<&str>,
    ttl: Duration,
) -> Option<Lease> {
    PROXY.get()?.0.lease(login, project, kind, alias, ttl)
}

/// Mint a research MCP token for an owner's client-mode research run on
/// OpenCode. Keep the Lease for the run; dropping it revokes the token.
pub(crate) fn research_lease(login: &str, child: Weak<Child>, ttl: Duration) -> Option<Lease> {
    PROXY.get()?.0.research_lease(login, child, ttl)
}

#[cfg(test)]
mod tests;
