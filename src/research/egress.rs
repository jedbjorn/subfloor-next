//! Research egress: an HTTP proxy for sandboxed harnesses' native web tools
//! in research runs. The sandbox has no network; a forwarder carries its
//! `HTTPS_PROXY` connections to this proxy's 0600 unix socket.
//!
//! It accepts only `CONNECT host:443` and absolute-form `GET http://host/`
//! on port 80, each with a per-run lease token in `Proxy-Authorization`
//! (`Basic` with the token as user or password, or `Bearer`). Destinations
//! go through `net::Policy` and the connection is made to exactly the
//! address it returns. Per lease: at most 8 open tunnels, a byte cap
//! (default 256 MiB, both directions), a 10 minute idle timeout, and every
//! tunnel ends when the lease is dropped or expires.
//!
//! It records host, port and bytes per lease for the audit. It never logs or
//! keeps paths, headers or bodies, and every error is a fixed response.
use super::net::{self, Host, Policy, Refused};
use crate::auth::LOCAL;
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UnixListener},
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::Instant,
};
use zeroize::Zeroizing;

/// Socket file name under SF_STATE, next to `vault-proxy.sock`.
pub(crate) const SOCKET: &str = "research-egress.sock";
const MAX_TTL: Duration = Duration::from_secs(48 * 3600);
const MAX_HEAD: usize = 8 * 1024;
const PENDING: usize = 64;
const BUF: usize = 16 * 1024;

const BAD_REQUEST: &str = "Subfloor egress: malformed request.";
const METHOD: &str = "Subfloor egress: only CONNECT to port 443 and GET to port 80 are allowed.";
const REFUSED: &str = "Subfloor egress: destination refused.";
const BAD_TOKEN: &str = "Subfloor egress: proxy token missing or not valid.";
const OVER: &str = "Subfloor egress: connection or byte limit reached.";
const UNREACHABLE: &str = "Subfloor egress: destination unreachable.";

/// `$SF_STATE/research-egress.sock`.
pub(crate) fn socket_path(state: &Path) -> PathBuf {
    state.join(SOCKET)
}

/// Bind the socket (0600), replacing a stale file. SF_STATE is 0700.
pub(crate) fn bind(path: &Path) -> io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if path.as_os_str().len() >= 100 {
        return Err(io::Error::other(
            "SF_STATE is too long for the research egress socket",
        ));
    }
    if path.symlink_metadata().is_ok() {
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Proxy limits. `Default` is production.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    pub connections: usize,
    pub bytes: u64,
    pub idle: Duration,
    /// Time allowed for a client to send its request head.
    pub head: Duration,
    pub connect: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 8,
            bytes: 256 * 1024 * 1024,
            idle: Duration::from_secs(600),
            head: Duration::from_secs(10),
            connect: Duration::from_secs(5),
        }
    }
}

/// One destination in a lease's audit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Hit {
    pub host: String,
    pub port: u16,
    pub bytes: u64,
}

struct Usage {
    bytes: AtomicU64,
    cap: u64,
    hits: Mutex<Vec<Hit>>,
}

impl Usage {
    /// Count `n` more bytes for `hit`; false once the cap is passed (the
    /// bytes over the cap are not forwarded).
    fn charge(&self, hit: usize, n: usize) -> bool {
        let n = n as u64;
        let before = self.bytes.fetch_add(n, Ordering::SeqCst);
        if before + n > self.cap {
            return false;
        }
        if let Some(h) = self.hits.lock().expect("egress audit").get_mut(hit) {
            h.bytes += n;
        }
        true
    }

    fn spent(&self) -> bool {
        self.bytes.load(Ordering::SeqCst) >= self.cap
    }

    fn record(&self, host: String, port: u16) -> usize {
        let mut hits = self.hits.lock().expect("egress audit");
        if let Some(i) = hits.iter().position(|h| h.host == host && h.port == port) {
            return i;
        }
        hits.push(Hit {
            host,
            port,
            bytes: 0,
        });
        hits.len() - 1
    }
}

struct Grant {
    hash: [u8; 32],
    expires: Instant,
    slots: Arc<Semaphore>,
    usage: Arc<Usage>,
    /// Dropped with the grant; every tunnel of this lease then ends.
    live: watch::Sender<()>,
}

struct Pass {
    expires: Instant,
    slots: Arc<Semaphore>,
    usage: Arc<Usage>,
    live: watch::Receiver<()>,
}

/// Holds only SHA-256 digests of tokens.
#[derive(Default)]
struct Registry(Mutex<Vec<Grant>>);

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
        let mut grants = self.0.lock().expect("egress leases");
        grants.retain(|g| g.expires > now);
        let mut found = None;
        for (i, g) in grants.iter().enumerate() {
            if same(&g.hash, hash) {
                found = Some(i);
            }
        }
        let g = &grants[found?];
        Some(Pass {
            expires: g.expires,
            slots: g.slots.clone(),
            usage: g.usage.clone(),
            live: g.live.subscribe(),
        })
    }

    fn revoke(&self, hash: &[u8; 32]) {
        self.0
            .lock()
            .expect("egress leases")
            .retain(|g| !same(&g.hash, hash));
    }
}

/// A run's egress token. Dropping it revokes the token and closes its
/// tunnels. No Debug or Clone.
pub(crate) struct Lease {
    token: Zeroizing<String>,
    hash: [u8; 32],
    usage: Arc<Usage>,
    registry: Arc<Registry>,
}

impl Lease {
    /// `sfe_` + 43 base64url characters. Put it in the child's proxy URL
    /// (`http://sf:<token>@127.0.0.1:4320`).
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// Destinations used so far: host, port and bytes, nothing else.
    pub(crate) fn audit(&self) -> Vec<Hit> {
        self.usage.hits.lock().expect("egress audit").clone()
    }

    /// Bytes carried so far, both directions.
    pub(crate) fn bytes(&self) -> u64 {
        self.usage.bytes.load(Ordering::SeqCst).min(self.usage.cap)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.registry.revoke(&self.hash);
    }
}

fn mint() -> Option<(Zeroizing<String>, [u8; 32])> {
    let mut raw = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(&mut *raw).ok()?;
    let token = Zeroizing::new(format!(
        "sfe_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(*raw)
    ));
    let hash = digest(&token);
    Some((token, hash))
}

fn well_formed(token: &str) -> bool {
    token.len() == 47
        && token.starts_with("sfe_")
        && token[4..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The token from the one `Proxy-Authorization` header.
fn presented(values: &[&str]) -> Option<Zeroizing<String>> {
    let [value] = values else {
        return None;
    };
    let value = value.trim();
    let token = if let Some(b64) = value
        .strip_prefix("Basic ")
        .or_else(|| value.strip_prefix("basic "))
    {
        let raw = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .ok()?,
        );
        let text = std::str::from_utf8(&raw).ok()?;
        let (user, pass) = text.split_once(':')?;
        Zeroizing::new(if pass.is_empty() { user } else { pass }.to_owned())
    } else {
        Zeroizing::new(
            value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))?
                .trim()
                .to_owned(),
        )
    };
    well_formed(&token).then_some(token)
}

// ---- the proxy ----

pub(crate) struct Egress {
    registry: Arc<Registry>,
    policy: Arc<Policy>,
    limits: Limits,
    pending: Arc<Semaphore>,
}

enum Target {
    Connect,
    Get { path: String },
}

struct Request {
    target: Target,
    /// None when the host spelling is refused.
    host: Option<Host>,
    port: u16,
    headers: Vec<(String, String)>,
    /// Bytes the client sent after the head.
    rest: Vec<u8>,
}

enum Bad {
    Malformed,
    Method,
}

fn respond(status: u16, reason: &str, body: &str, extra: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn bad_request() -> Vec<u8> {
    respond(400, "Bad Request", BAD_REQUEST, "")
}
fn not_allowed() -> Vec<u8> {
    respond(405, "Method Not Allowed", METHOD, "")
}
fn refused() -> Vec<u8> {
    respond(403, "Forbidden", REFUSED, "")
}
fn bad_token() -> Vec<u8> {
    respond(
        407,
        "Proxy Authentication Required",
        BAD_TOKEN,
        "Proxy-Authenticate: Basic realm=\"subfloor research\"\r\n",
    )
}
fn over() -> Vec<u8> {
    respond(429, "Too Many Requests", OVER, "")
}
fn unreachable() -> Vec<u8> {
    respond(502, "Bad Gateway", UNREACHABLE, "")
}

/// Split `host[:port]` or `[v6][:port]`. A missing port is `default`.
fn split_authority(raw: &str, default: Option<u16>) -> Option<(&str, u16)> {
    let (host, tail) = if raw.starts_with('[') {
        raw.split_at(raw.find(']')? + 1)
    } else {
        raw.split_at(raw.find(':').unwrap_or(raw.len()))
    };
    if host.is_empty() {
        return None;
    }
    let port = match tail {
        "" => default?,
        t => {
            let p = t.strip_prefix(':')?;
            if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse().ok()?
        }
    };
    Some((host, port))
}

/// Parse the request head. Header names are lowercased; values kept only
/// for forwarding a plain GET, never logged.
fn parse(head: &[u8], rest: Vec<u8>) -> Result<(Request, Vec<String>), Bad> {
    let text = std::str::from_utf8(head).map_err(|_| Bad::Malformed)?;
    let mut lines = text.split("\r\n");
    let line = lines.next().ok_or(Bad::Malformed)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Bad::Malformed);
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(Bad::Malformed);
    }
    let mut headers = Vec::new();
    let mut auth = Vec::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        let (name, value) = l.split_once(':').ok_or(Bad::Malformed)?;
        if name.is_empty() || name.bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(Bad::Malformed);
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "proxy-authorization" {
            auth.push(value);
        } else {
            headers.push((name, value));
        }
    }
    let (target, host, port) = match method {
        "CONNECT" => {
            let (host, port) = split_authority(target, None).ok_or(Bad::Malformed)?;
            (Target::Connect, host.to_owned(), port)
        }
        "GET" => {
            let rest = target.strip_prefix("http://").ok_or(Bad::Method)?;
            let split = rest.find(['/', '?']).unwrap_or(rest.len());
            let (auth_part, path) = rest.split_at(split);
            if auth_part.contains('@') || auth_part.is_empty() {
                return Err(Bad::Malformed);
            }
            let (host, port) = split_authority(auth_part, Some(80)).ok_or(Bad::Malformed)?;
            let path = match path {
                "" => "/".to_owned(),
                p if p.starts_with('?') => format!("/{p}"),
                p => p.to_owned(),
            };
            if path.bytes().any(|b| b <= b' ' || b == 0x7f) {
                return Err(Bad::Malformed);
            }
            (Target::Get { path }, host.to_owned(), port)
        }
        _ => return Err(Bad::Method),
    };
    // A host the rules refuse is a destination refusal, answered after
    // the token check.
    let host = net::parse_host(&host).ok();
    Ok((
        Request {
            target,
            host,
            port,
            headers,
            rest,
        },
        auth,
    ))
}

/// Read until the end of the head. Returns the head and any bytes after it.
async fn read_head<S: AsyncRead + Unpin>(s: &mut S) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            if i > MAX_HEAD {
                return None;
            }
            let rest = buf.split_off(i + 4);
            buf.truncate(i);
            return Some((buf, rest));
        }
        if buf.len() > MAX_HEAD {
            return None;
        }
    }
}

/// Headers never sent on to a plain-HTTP origin.
fn hop_header(name: &str) -> bool {
    matches!(
        name,
        "proxy-authorization"
            | "proxy-connection"
            | "connection"
            | "keep-alive"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "host"
    )
}

impl Egress {
    pub(crate) fn new(policy: Arc<Policy>, limits: Limits) -> Self {
        Self {
            registry: Arc::default(),
            policy,
            limits,
            pending: Arc::new(Semaphore::new(PENDING)),
        }
    }

    /// The production proxy: the process-wide policy and default limits.
    pub(crate) fn production() -> Self {
        Self::new(net::policy(), Limits::default())
    }

    /// Mint an egress token for an owner research run. None for any other
    /// login. `ttl` is capped at 48 hours.
    pub(crate) fn lease(&self, login: &str, ttl: Duration) -> Option<Lease> {
        if login != LOCAL {
            return None;
        }
        let (token, hash) = mint()?;
        let usage = Arc::new(Usage {
            bytes: AtomicU64::new(0),
            cap: self.limits.bytes,
            hits: Mutex::default(),
        });
        let grant = Grant {
            hash,
            expires: Instant::now() + ttl.min(MAX_TTL),
            slots: Arc::new(Semaphore::new(self.limits.connections)),
            usage: usage.clone(),
            live: watch::channel(()).0,
        };
        let now = Instant::now();
        let mut grants = self.registry.0.lock().expect("egress leases");
        grants.retain(|g| g.expires > now);
        grants.push(grant);
        drop(grants);
        Some(Lease {
            token,
            hash,
            usage,
            registry: self.registry.clone(),
        })
    }

    /// Serve connections from `listener` until it fails.
    pub(crate) async fn serve(self: Arc<Self>, listener: UnixListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let Ok(pending) = self.pending.clone().try_acquire_owned() else {
                drop(stream);
                continue;
            };
            let me = self.clone();
            tokio::spawn(async move { me.connection(stream, pending).await });
        }
    }

    async fn connection<S>(&self, mut client: S, pending: OwnedSemaphorePermit)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let Ok(Some((head, rest))) =
            tokio::time::timeout(self.limits.head, read_head(&mut client)).await
        else {
            let _ = client.write_all(&bad_request()).await;
            return;
        };
        drop(pending);
        let (req, auth) = match parse(&head, rest) {
            Ok(parsed) => parsed,
            Err(Bad::Malformed) => {
                let _ = client.write_all(&bad_request()).await;
                return;
            }
            Err(Bad::Method) => {
                let _ = client.write_all(&not_allowed()).await;
                return;
            }
        };
        drop(head);
        let auth: Vec<&str> = auth.iter().map(String::as_str).collect();
        let Some(pass) = presented(&auth).and_then(|t| self.registry.find(&digest(&t))) else {
            let _ = client.write_all(&bad_token()).await;
            return;
        };
        let standard = match req.target {
            Target::Connect => 443,
            Target::Get { .. } => 80,
        };
        let Some(host) = req
            .host
            .as_ref()
            .filter(|h| self.policy.port_allowed(h, req.port, &[standard]))
        else {
            let _ = client.write_all(&refused()).await;
            return;
        };
        if pass.usage.spent() {
            let _ = client.write_all(&over()).await;
            return;
        }
        let Ok(slot) = pass.slots.clone().try_acquire_owned() else {
            let _ = client.write_all(&over()).await;
            return;
        };
        let addr = match self.policy.resolve_host(host, req.port).await {
            Ok(a) => a,
            Err(Refused::Blocked) => {
                let _ = client.write_all(&refused()).await;
                return;
            }
            Err(Refused::Unresolved) => {
                let _ = client.write_all(&unreachable()).await;
                return;
            }
        };
        let Ok(Ok(mut upstream)) =
            tokio::time::timeout(self.limits.connect, TcpStream::connect(addr)).await
        else {
            let _ = client.write_all(&unreachable()).await;
            return;
        };
        let hit = pass.usage.record(host.label(), req.port);
        let first = match &req.target {
            Target::Connect => {
                if client
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .is_err()
                {
                    return;
                }
                req.rest
            }
            Target::Get { path } => {
                let mut out = format!("GET {path} HTTP/1.1\r\nHost: ");
                out.push_str(&match req.port {
                    80 => host.authority(),
                    p => format!("{}:{p}", host.authority()),
                });
                out.push_str("\r\n");
                for (name, value) in &req.headers {
                    if !hop_header(name) {
                        out.push_str(&format!("{name}: {value}\r\n"));
                    }
                }
                out.push_str("Connection: close\r\n\r\n");
                let mut first = out.into_bytes();
                first.extend_from_slice(&req.rest);
                first
            }
        };
        if !first.is_empty() {
            if !pass.usage.charge(hit, first.len()) {
                return;
            }
            if upstream.write_all(&first).await.is_err() {
                return;
            }
        }
        drop(first);
        tunnel(client, upstream, &pass, hit, self.limits.idle).await;
        drop(slot);
    }
}

/// Copy both ways until both sides close, the lease ends, the byte cap is
/// passed or nothing moves for `idle`.
async fn tunnel<S>(client: S, upstream: TcpStream, pass: &Pass, hit: usize, idle: Duration)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut cr, mut cw) = tokio::io::split(client);
    let (mut ur, mut uw) = upstream.into_split();
    let mut a = vec![0u8; BUF];
    let mut b = vec![0u8; BUF];
    let (mut client_open, mut upstream_open) = (true, true);
    let mut live = pass.live.clone();
    while client_open || upstream_open {
        tokio::select! {
            n = cr.read(&mut a), if client_open => match n {
                Ok(0) | Err(_) => {
                    client_open = false;
                    let _ = uw.shutdown().await;
                }
                Ok(n) => {
                    if !pass.usage.charge(hit, n) {
                        break;
                    }
                    match tokio::time::timeout(idle, uw.write_all(&a[..n])).await {
                        Ok(Ok(())) => {}
                        _ => break,
                    }
                }
            },
            n = ur.read(&mut b), if upstream_open => match n {
                Ok(0) | Err(_) => {
                    upstream_open = false;
                    let _ = cw.shutdown().await;
                }
                Ok(n) => {
                    if !pass.usage.charge(hit, n) {
                        break;
                    }
                    match tokio::time::timeout(idle, cw.write_all(&b[..n])).await {
                        Ok(Ok(())) => {}
                        _ => break,
                    }
                }
            },
            _ = tokio::time::sleep(idle) => break,
            _ = live.changed() => break,
            _ = tokio::time::sleep_until(pass.expires) => break,
        }
    }
}

// ---- process-wide instance ----

static EGRESS: std::sync::OnceLock<(Arc<Egress>, PathBuf)> = std::sync::OnceLock::new();

/// Bind `$SF_STATE/research-egress.sock` (0600) and serve the production
/// proxy for the daemon's lifetime. Call once, after the vault proxy has
/// recorded the daemon's port.
pub(crate) async fn start(state: &Path) -> anyhow::Result<()> {
    let path = socket_path(state);
    let listener = bind(&path)?;
    let egress = Arc::new(Egress::production());
    EGRESS
        .set((egress.clone(), path))
        .map_err(|_| anyhow::anyhow!("research egress already started"))?;
    tokio::spawn(egress.serve(listener));
    Ok(())
}

/// The proxy's unix socket, for binding into a research sandbox.
pub(crate) fn socket() -> Option<&'static Path> {
    EGRESS.get().map(|(_, path)| path.as_path())
}

/// Mint an egress lease for a research run of `login` (owner only). Keep
/// it for the run; dropping it revokes the token and closes its tunnels.
pub(crate) fn lease(login: &str, ttl: Duration) -> Option<Lease> {
    EGRESS.get()?.0.lease(login, ttl)
}

/// Remove the socket file at shutdown.
pub(crate) fn shutdown() {
    if let Some((_, path)) = EGRESS.get() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests;
