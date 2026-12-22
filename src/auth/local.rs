//! Who the owner is on this computer.
//!
//! An agent's shell shares the host network and the server's own account, so
//! reaching a loopback port proves nothing. The owner is whoever holds the
//! token in `$SF_STATE/owner/token` (mode 0600), a folder the harness mask
//! hides (`runner::confine`). `sf`, the scripts and the desktop client read
//! that file and send it as a bearer token. A browser never sees it: a link
//! carries a single-use, short-lived code, and opening it sets a cookie
//! derived from the token.
//!
//! Cookies ignore ports, so a cookie for 127.0.0.1 or a guessable name would
//! also go to a dev server an agent runs on another port. The browser cookie
//! is therefore bound to a host name only this server and its owner's
//! browser know, `subfloor-<secret>.localhost`, which browsers resolve to
//! loopback themselves. Name and cookie change with the token and the port.
//! The desktop client has a cookie jar of its own that never leaves the
//! server's address, so it gets a session cookie on 127.0.0.1.
//!
//! On the Serve proxy port, identity headers count only on a connection
//! whose other end belongs to tailscaled's account, and a visit from one of
//! this computer's own addresses never counts as its Tailscale login.
//!
//! What this does not stop. The mask narrows what an agent can read, not
//! which account it is: it can change files the owner later runs or loads
//! (shell startup files, the agent CLIs' own settings, this checkout, the
//! state folder, a user cron job), and with a usable SSH key or agent it can
//! sign in to this computer, or to another device that is the owner on the
//! tailnet, and act from there. In an X11 session it can drive the owner's desktop. A browser profile
//! outside the usual folders, or a browser or trial first used while a turn
//! runs, is not hidden from that turn. Tailscale in userspace networking
//! mode connects to loopback ports for tailnet peers from its own account,
//! so there the proxy port cannot tell a peer from Serve.
use super::LocalConnection;
use crate::{Api, bad, denied};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Extension, Request},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    net::IpAddr,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// The folder in SF_STATE the mask hides as a whole. The token is never
/// replaced under a running turn, and nothing else goes in here.
pub(crate) const FOLDER: &str = "owner";
const COOKIE: &str = "subfloor";
/// The longest browsers keep a cookie. Each visit to the app renews it.
const COOKIE_SECONDS: u32 = 400 * 24 * 60 * 60;
/// How long an unopened link works.
const LINK_SECONDS: u64 = 600;
const LINKS: usize = 32;

fn random(bytes: usize) -> Result<String> {
    let mut raw = vec![0u8; bytes];
    SystemRandom::new()
        .fill(&mut raw)
        .map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compare without telling how much matched.
fn same(a: &str, b: &str) -> bool {
    Sha256::digest(a.as_bytes()) == Sha256::digest(b.as_bytes())
}

struct Link {
    code: String,
    until: Instant,
    /// For the desktop client's webview rather than a browser.
    desktop: bool,
    /// The page to land on.
    next: String,
}

pub(crate) struct Key {
    token: String,
    port: u16,
    /// The browser's host name and the two cookie values.
    name: String,
    browser: String,
    desktop: String,
    trial: bool,
    links: Mutex<Vec<Link>>,
}

static KEY: OnceLock<Key> = OnceLock::new();

/// Read or create the token. Called once, before anything listens.
pub(crate) fn install(state: &Path, port: u16) -> Result<()> {
    let key = Key::new(token(state).context("owner token")?, port, state);
    ensure!(KEY.set(key).is_ok(), "Owner token already loaded");
    Ok(())
}

fn token(state: &Path) -> Result<String> {
    let folder = state.join(FOLDER);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    let private = |meta: &fs::Metadata| {
        // SAFETY: getuid has no preconditions.
        meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0
    };
    let meta = fs::symlink_metadata(&folder)?;
    ensure!(
        meta.is_dir() && private(&meta),
        "{} must be a private directory (mode 0700)",
        folder.display()
    );
    let file = folder.join("token");
    // A token others could read, or a damaged one, is replaced.
    if let Ok(meta) = fs::symlink_metadata(&file)
        && meta.is_file()
        && private(&meta)
        && let Ok(text) = fs::read_to_string(&file)
        && text.trim().len() == 64
        && text.trim().bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(text.trim().to_owned());
    }
    let token = random(32)?;
    let fresh = folder.join("token.new");
    let _ = fs::remove_file(&fresh);
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&fresh)?;
    writeln!(out, "{token}")?;
    out.sync_all()?;
    fs::rename(&fresh, &file)?;
    Ok(token)
}

/// How a request on the loopback port proved to be the owner's.
#[derive(Debug, PartialEq)]
enum Proof {
    Token,
    Browser,
    Desktop,
}

impl Key {
    fn new(token: String, port: u16, state: &Path) -> Self {
        let derive = |what: &str| -> String {
            Sha256::digest(format!("subfloor {what}\n{port}\n{token}"))
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        Self {
            name: format!("subfloor-{}.localhost", &derive("name")[..16]),
            browser: derive("browser"),
            desktop: derive("desktop"),
            trial: state.join(".subfloor-trial").exists(),
            token,
            port,
            links: Mutex::default(),
        }
    }

    /// Whether the visitor used this server's own browser name. Like the
    /// loopback names, on any port, so `ssh -L` can pick one.
    fn named(&self, host: &str) -> bool {
        host.split_once(':').map_or(host, |(name, _)| name) == self.name
    }

    fn bearer(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|token| same(token, &self.token))
    }

    fn proof(&self, headers: &HeaderMap, host: &str) -> Option<Proof> {
        if self.bearer(headers) {
            return Some(Proof::Token);
        }
        let (value, proof) = if self.named(host) {
            (&self.browser, Proof::Browser)
        } else {
            (&self.desktop, Proof::Desktop)
        };
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, found)| name == COOKIE && same(found, value))
            .then_some(proof)
    }

    fn mint(&self, desktop: bool, next: String, life: Duration, now: Instant) -> Result<String> {
        let code = random(24)?;
        let mut links = self.links.lock().expect("links");
        links.retain(|l| now < l.until);
        if links.len() >= LINKS {
            links.remove(0);
        }
        links.push(Link {
            code: code.clone(),
            until: now + life,
            desktop,
            next,
        });
        Ok(code)
    }

    /// The link a code belongs to, used up when `take` is set.
    fn link(&self, code: &str, now: Instant, take: bool) -> Option<(bool, String)> {
        let mut links = self.links.lock().expect("links");
        links.retain(|l| now < l.until);
        let at = links.iter().position(|l| same(&l.code, code))?;
        let found = (links[at].desktop, links[at].next.clone());
        if take {
            links.remove(at);
        }
        Some(found)
    }

    /// `GET /open?code=...`: trade a link for the cookie.
    fn open(&self, headers: &HeaderMap, host: &str, query: &str) -> Response {
        let code = query.strip_prefix("code=").unwrap_or_default();
        let named = self.named(host);
        let now = Instant::now();
        match self.link(code, now, false) {
            // A browser link opened by address, as over `ssh -L`: continue on
            // the name, on the port the visitor used, with the code unspent.
            Some((false, _)) if !named => {
                let port = host.split_once(':').map_or("80", |(_, port)| port);
                let name = &self.name;
                redirect(&format!("http://{name}:{port}/open?code={code}"), None)
            }
            Some((desktop, _)) if desktop != named => match self.link(code, now, true) {
                Some((_, next)) => redirect(&next, Some(self.cookie(desktop))),
                None => self.page(true),
            },
            // The same link clicked twice in a browser that is already in.
            _ if self.proof(headers, host).is_some() => redirect("/", None),
            _ => self.page(true),
        }
    }

    fn cookie(&self, desktop: bool) -> String {
        if desktop {
            // Gone with the client, which opens a new link each time.
            let value = &self.desktop;
            return format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax");
        }
        let value = &self.browser;
        format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={COOKIE_SECONDS}")
    }

    fn page(&self, spent: bool) -> Response {
        let page = include_str!("local.html")
            .replace(
                "{title}",
                if spent {
                    "This link was used or has expired"
                } else {
                    "Open Subfloor with its link"
                },
            )
            .replace(
                "{command}",
                if self.trial {
                    "./scripts/subfloor trial link"
                } else {
                    "./scripts/subfloor link"
                },
            );
        (StatusCode::FORBIDDEN, super::PAGE_HEADERS, Html(page)).into_response()
    }

    /// A loopback visit that proved nothing. The update script of an older
    /// version waits for the new server without a token, so the server says
    /// that it is up and which build it is, and nothing else.
    fn stranger(&self, req: &Request, host: &str) -> Api<Response> {
        if req.method() != Method::GET {
            return Err(denied());
        }
        match req.uri().path() {
            "/" => Ok(self.page(false)),
            "/open" => Ok(self.open(req.headers(), host, req.uri().query().unwrap_or_default())),
            "/api/status" => Ok(Json(json!({"ready":true})).into_response()),
            "/api/server-update" => {
                Ok(Json(json!({"running":crate::server_update::build()})).into_response())
            }
            _ => Err(denied()),
        }
    }
}

fn redirect(to: &str, cookie: Option<String>) -> Response {
    let mut res = (StatusCode::SEE_OTHER, super::PAGE_HEADERS).into_response();
    let headers = res.headers_mut();
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(to).unwrap_or(HeaderValue::from_static("/")),
    );
    if let Some(cookie) = cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
        headers.insert(header::SET_COOKIE, cookie);
    }
    res
}

/// What `identify` does with a request on the loopback port.
pub(super) enum Visit {
    /// The owner. A browser's cookie is renewed with this value.
    Owner(Option<HeaderValue>),
    Answer(Response),
}

pub(super) fn visit(req: &Request, host: &str) -> Api<Visit> {
    let key = KEY.get().ok_or_else(denied)?;
    if !super::loopback(host) && !(key.named(host) && super::port(host)) {
        return Err(denied());
    }
    // A link opened again by a signed-in browser still goes through `open`.
    let proof = key.proof(req.headers(), host);
    if proof.is_none() || (req.uri().path() == "/open" && proof != Some(Proof::Token)) {
        return Ok(Visit::Answer(key.stranger(req, host)?));
    }
    let renew =
        (proof == Some(Proof::Browser) && req.method() == Method::GET && req.uri().path() == "/")
            .then(|| HeaderValue::from_str(&key.cookie(false)).ok())
            .flatten();
    Ok(Visit::Owner(renew))
}

/// A Serve visit from this computer itself: an agent can make one with a
/// plain request to the server's own tailnet address. It needs the token.
/// The browser here uses the local link instead, because a cookie on the
/// tailnet name would go to every other app Serve publishes on that name.
pub(super) fn own_visit(req: &Request, visitor: IpAddr) -> Option<Api<Response>> {
    if !own_address(visitor) {
        return None;
    }
    let key = KEY.get();
    if key.is_some_and(|k| k.bearer(req.headers())) {
        return None;
    }
    Some(match key {
        Some(key) if req.method() == Method::GET && req.uri().path() == "/" => Ok(key.page(false)),
        _ => Err(denied()),
    })
}

/// Whether an address belongs to this computer. Unknown counts as yes.
fn own_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    let mut first = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list that stays valid until freeifaddrs.
    // Each non-null ifa_addr points to a sockaddr of its family's size.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 {
            return true;
        }
        let mut found = false;
        let mut at = first;
        while let Some(entry) = at.as_ref() {
            if let Some(addr) = entry.ifa_addr.as_ref() {
                let own: Option<IpAddr> = match i32::from(addr.sa_family) {
                    libc::AF_INET => {
                        let v4 = &*entry.ifa_addr.cast::<libc::sockaddr_in>();
                        Some(IpAddr::from(v4.sin_addr.s_addr.to_ne_bytes()))
                    }
                    libc::AF_INET6 => {
                        let v6 = &*entry.ifa_addr.cast::<libc::sockaddr_in6>();
                        Some(IpAddr::from(v6.sin6_addr.s6_addr))
                    }
                    _ => None,
                };
                found |= own == Some(ip);
            }
            at = entry.ifa_next;
        }
        libc::freeifaddrs(first);
        found
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkRequest {
    /// For the desktop client's own webview.
    #[serde(default)]
    desktop: bool,
    /// A page of this server to land on instead of the start page.
    next: Option<String>,
    /// A shorter life than usual.
    seconds: Option<u64>,
}

/// `POST /api/local/link`: a fresh link, for the owner on this computer.
pub(crate) async fn link(
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Json(req): Json<LinkRequest>,
) -> Api {
    let key = KEY.get().filter(|_| local).ok_or_else(denied)?;
    let next = req.next.unwrap_or_else(|| "/".into());
    if next.len() > 2048
        || !next.starts_with('/')
        || next.starts_with("//")
        || next.contains('\\')
        || !next.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(bad("Choose a page of this server."));
    }
    let seconds = req.seconds.unwrap_or(LINK_SECONDS).clamp(1, LINK_SECONDS);
    let code = key
        .mint(
            req.desktop,
            next,
            Duration::from_secs(seconds),
            Instant::now(),
        )
        .map_err(|_| bad("No link could be made. Try again."))?;
    let name = if req.desktop { "127.0.0.1" } else { &key.name };
    Ok(Json(json!({
        "url": format!("http://{name}:{}/open?code={code}", key.port),
        "expires_in": seconds,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn key(port: u16) -> Key {
        Key::new("a1".repeat(32), port, Path::new("/nonexistent"))
    }

    fn headers(pairs: &[(header::HeaderName, String)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(name.clone(), HeaderValue::from_str(value).unwrap());
        }
        map
    }

    fn location(res: &Response) -> &str {
        res.headers()[header::LOCATION].to_str().unwrap()
    }

    #[test]
    fn the_token_is_private_kept_and_replaced_when_exposed() {
        let dir = tempfile::tempdir().unwrap();
        let first = token(dir.path()).unwrap();
        let file = dir.path().join(FOLDER).join("token");
        assert_eq!(first.len(), 64);
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(dir.path().join(FOLDER)).unwrap().mode() & 0o777,
            0o700
        );
        assert_eq!(token(dir.path()).unwrap(), first);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let second = token(dir.path()).unwrap();
        assert_ne!(second, first);
        fs::write(&file, "short").unwrap();
        assert_ne!(token(dir.path()).unwrap(), second);
        fs::set_permissions(dir.path().join(FOLDER), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(token(dir.path()).is_err());
    }

    #[test]
    fn each_cookie_works_only_on_its_own_name_and_port() {
        let key = key(39170);
        let named = format!("{}:8080", key.name);
        let cookie = |value: &str| headers(&[(header::COOKIE, format!("a=b; {COOKIE}={value}"))]);
        assert_eq!(
            key.proof(&cookie(&key.browser), &named),
            Some(Proof::Browser)
        );
        assert_eq!(key.proof(&cookie(&key.browser), "127.0.0.1:39170"), None);
        assert_eq!(
            key.proof(&cookie(&key.desktop), "127.0.0.1:39170"),
            Some(Proof::Desktop)
        );
        assert_eq!(key.proof(&cookie(&key.desktop), &named), None);
        // Neither the token nor another port's values pass as a cookie.
        assert_eq!(key.proof(&cookie(&key.token), &named), None);
        let moved = super::tests::key(39180);
        assert_ne!(moved.name, key.name);
        assert_eq!(
            moved.proof(&cookie(&key.browser), &format!("{}:39180", moved.name)),
            None
        );
        let bearer = |t: &str| headers(&[(header::AUTHORIZATION, format!("Bearer {t}"))]);
        assert_eq!(
            key.proof(&bearer(&key.token), "localhost:39170"),
            Some(Proof::Token)
        );
        assert_eq!(key.proof(&bearer(&key.browser), "localhost:39170"), None);
        assert_eq!(key.proof(&HeaderMap::new(), "localhost:39170"), None);
    }

    #[test]
    fn a_link_opens_once_in_time_and_on_its_own_kind_of_client() {
        let key = key(39170);
        let named = format!("{}:39170", key.name);
        let none = HeaderMap::new();
        let mint = |desktop, seconds| {
            key.mint(
                desktop,
                "/next".into(),
                Duration::from_secs(seconds),
                Instant::now(),
            )
            .unwrap()
        };
        let code = mint(false, 60);
        // By address it moves to the name first and stays unspent.
        let moved = key.open(&none, "127.0.0.1:8080", &format!("code={code}"));
        assert_eq!(
            location(&moved),
            format!("http://{}:8080/open?code={code}", key.name)
        );
        assert!(!moved.headers().contains_key(header::SET_COOKIE));
        let opened = key.open(&none, &named, &format!("code={code}"));
        assert_eq!(location(&opened), "/next");
        let cookie = opened.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with(&format!("{COOKIE}={};", key.browser)));
        assert!(cookie.contains("HttpOnly") && cookie.contains("Max-Age"));
        assert!(!cookie.contains(&key.token));
        let again = key.open(&none, &named, &format!("code={code}"));
        assert_eq!(again.status(), StatusCode::FORBIDDEN);
        // A signed-in browser that opens it again just lands in the app.
        let signed_in = headers(&[(header::COOKIE, format!("{COOKIE}={}", key.browser))]);
        let again = key.open(&signed_in, &named, &format!("code={code}"));
        assert_eq!(location(&again), "/");
        // Expired, empty and unknown codes.
        let code = mint(false, 60);
        let later = Instant::now() + Duration::from_secs(61);
        assert!(key.link(&code, later, true).is_none());
        for query in ["", "code=", "code=0000"] {
            let res = key.open(&none, &named, query);
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{query}");
        }
        // The client's link sets a session cookie, and never on the name.
        let code = mint(true, 60);
        let res = key.open(&none, &named, &format!("code={code}"));
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = key.open(&none, "127.0.0.1:39170", &format!("code={code}"));
        let cookie = res.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains(&key.desktop) && !cookie.contains("Max-Age"));
    }

    #[test]
    fn this_computer_s_own_addresses_are_known() {
        for own in [
            "127.0.0.1",
            "127.8.9.1",
            "::1",
            "::ffff:127.0.0.1",
            "0.0.0.0",
        ] {
            assert!(own_address(own.parse().unwrap()), "{own}");
        }
        for other in ["203.0.113.77", "2001:db8::77"] {
            assert!(!own_address(other.parse().unwrap()), "{other}");
        }
    }
}
