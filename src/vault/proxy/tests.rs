//! In-process proxy tests: the proxy router on a unix socket in a temp dir,
//! an in-memory key source, and a fake upstream on 127.0.0.1. Nothing here
//! leaves loopback, and no lease can be minted this way in production.
use super::*;
use crate::auth::LOCAL;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UnixStream},
    sync::mpsc,
};

const KEY: &str = "sk-test-real-key-0001";
const KEY_NEW: &str = "sk-test-real-key-rot-0002";
const PROJECT_KEY: &str = "sk-test-project-key-0003";
const REJECT_401: &str = "sk-test-reject-401";
const REJECT_403: &str = "sk-test-reject-403";
const BUSY_KEY: &str = "sk-test-busy-0429";
const MOVED_KEY: &str = "sk-test-moved-0302";
const ECHO_KEY: &str = "sk-test-echo-key-0004";

// ---- in-memory key source ----

struct Entry {
    login: &'static str,
    kind: &'static str,
    alias: Option<String>,
    project: Option<Uuid>,
    id: Uuid,
    version: i32,
    base_url: Option<String>,
    value: Option<String>,
}

#[derive(Default)]
struct Fake {
    entries: Mutex<Vec<Entry>>,
    locked: std::sync::atomic::AtomicBool,
    touched: Mutex<Vec<Uuid>>,
    rejected: Mutex<Vec<(Uuid, i32)>>,
}

impl Keys for Arc<Fake> {
    async fn resolve(
        &self,
        login: &str,
        kind: &'static str,
        alias: Option<String>,
        project: Option<Uuid>,
    ) -> Result<Option<Resolved>, Error> {
        if self.locked.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::Locked(crate::vault::Lock::Missing));
        }
        let entries = self.entries.lock().unwrap();
        let Some(e) = entries
            .iter()
            .filter(|e| {
                e.login == login
                    && e.kind == kind
                    && e.alias == alias
                    && (e.project.is_none() || e.project == project)
            })
            .max_by_key(|e| e.project.is_some())
        else {
            return Ok(None);
        };
        let value = e.value.clone().ok_or(Error::NoValue)?;
        Ok(Some(Resolved {
            id: e.id,
            version: e.version,
            project_id: e.project,
            alias: e.alias.clone(),
            base_url: e.base_url.clone(),
            models: vec![],
            value: Secret(Zeroizing::new(value)),
            member: e.login != LOCAL,
        }))
    }
    async fn touch(&self, id: Uuid) {
        self.touched.lock().unwrap().push(id);
    }
    async fn rejected(&self, id: Uuid, version: i32, _base_url: Option<String>) {
        self.rejected.lock().unwrap().push((id, version));
    }
}

// ---- fake upstream ----

struct Record {
    method: String,
    uri: String,
    headers: HeaderMap,
    body: Bytes,
}

struct Upstream {
    origin: String,
    seen: Mutex<Vec<Record>>,
    gate: Mutex<Option<mpsc::Receiver<Bytes>>>,
    release: watch::Sender<bool>,
}

fn presented_key(h: &HeaderMap) -> String {
    h.get("x-api-key")
        .or_else(|| h.get(header::AUTHORIZATION))
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_start_matches("Bearer ").to_owned())
        .unwrap_or_default()
}

async fn fake_upstream(State(up): State<Arc<Upstream>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let key = presented_key(&parts.headers);
    let path = parts.uri.path().to_owned();
    up.seen.lock().unwrap().push(Record {
        method: parts.method.to_string(),
        uri: parts.uri.to_string(),
        headers: parts.headers,
        body,
    });
    let build = |status: u16| Response::builder().status(status);
    if path == "/elsewhere" {
        return build(200).body(Body::from("followed")).unwrap();
    }
    match key.as_str() {
        REJECT_401 => {
            return build(401)
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"error":"Incorrect API key {key}"}}"#
                )))
                .unwrap();
        }
        REJECT_403 => {
            return build(403)
                .body(Body::from("forbidden by provider"))
                .unwrap();
        }
        BUSY_KEY => {
            return build(429)
                .header("retry-after", "7")
                .header("x-ratelimit-reset-requests", "7s")
                .body(Body::from(r#"{"error":{"message":"slow down"}}"#))
                .unwrap();
        }
        MOVED_KEY => {
            return build(302)
                .header("location", format!("{}/elsewhere", up.origin))
                .body(Body::from("moved"))
                .unwrap();
        }
        _ => {}
    }
    let sse = |body: Body| {
        build(200)
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .header("x-ratelimit-remaining-requests", "5")
            .header("x-ratelimit-echo", key.clone())
            .header("x-request-id", "req_1")
            .header("set-cookie", "session=1")
            .header("server", "fake")
            .header("location", "/somewhere")
            .body(body)
            .unwrap()
    };
    if path.ends_with("/hold/chat/completions") {
        let mut release = up.release.subscribe();
        let stream = futures_util::stream::once(async move {
            let _ = release.wait_for(|r| *r).await;
            Ok::<_, std::io::Error>(Bytes::from_static(b"data: released\n\n"))
        });
        return sse(Body::from_stream(stream));
    }
    if let Some(rx) = up.gate.lock().unwrap().take() {
        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
            let chunk = rx.recv().await?;
            Some((Ok::<_, std::io::Error>(chunk), rx))
        });
        return sse(Body::from_stream(stream));
    }
    sse(Body::from("data: ok\n\n"))
}

// ---- rig ----

struct Rig {
    fake: Arc<Fake>,
    proxy: Arc<Proxy<Arc<Fake>>>,
    up: Arc<Upstream>,
    client: reqwest::Client,
    sock: PathBuf,
    _dir: tempfile::TempDir,
}

const DAEMON_PORT: u16 = 1;

async fn rig() -> Rig {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let up = Arc::new(Upstream {
        origin: origin.clone(),
        seen: Mutex::default(),
        gate: Mutex::default(),
        release: watch::channel(false).0,
    });
    let app = Router::new().fallback(fake_upstream).with_state(up.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let fake = Arc::new(Fake::default());
    let origins = ["openai", "anthropic", "deepseek", "ollama-cloud"]
        .into_iter()
        .map(|k| (k, origin.clone()))
        .collect();
    let proxy = Arc::new(Proxy::new(fake.clone(), origins, DAEMON_PORT).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("p.sock");
    let socket = tokio::net::UnixListener::bind(&sock).unwrap();
    let routes = router(proxy.clone());
    tokio::spawn(async move { axum::serve(socket, routes).await.unwrap() });
    let client = reqwest::Client::builder()
        .unix_socket(sock.clone())
        .build()
        .unwrap();
    Rig {
        fake,
        proxy,
        up,
        client,
        sock,
        _dir: dir,
    }
}

impl Rig {
    fn add(
        &self,
        kind: &'static str,
        alias: Option<&str>,
        project: Option<Uuid>,
        value: &str,
    ) -> Uuid {
        self.add_for(LOCAL, kind, alias, project, value)
    }

    fn add_for(
        &self,
        login: &'static str,
        kind: &'static str,
        alias: Option<&str>,
        project: Option<Uuid>,
        value: &str,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let base_url = alias.map(|a| format!("{}/{a}", self.up.origin));
        self.fake.entries.lock().unwrap().push(Entry {
            login,
            kind,
            alias: alias.map(str::to_owned),
            project,
            id,
            version: 1,
            base_url,
            value: Some(value.to_owned()),
        });
        id
    }

    fn rotate(&self, id: Uuid, value: &str) {
        let mut entries = self.fake.entries.lock().unwrap();
        let e = entries.iter_mut().find(|e| e.id == id).unwrap();
        e.value = Some(value.to_owned());
        e.version += 1;
    }

    fn lease(&self, kind: &str, alias: Option<&str>, project: Option<Uuid>) -> Lease {
        self.proxy
            .lease(LOCAL, project, kind, alias, Duration::from_secs(600))
            .unwrap()
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("http://{AUTHORITY}{path}"))
            .header("content-type", "application/json")
    }

    fn post(&self, path: &str, lease: &Lease) -> reqwest::RequestBuilder {
        let req = self.request(Method::POST, path);
        if path.starts_with("/anthropic/") {
            req.header("x-api-key", lease.token().expose())
        } else {
            req.bearer_auth(lease.token().expose())
        }
        .body(r#"{"stream":true}"#)
    }

    fn hits(&self) -> usize {
        self.up.seen.lock().unwrap().len()
    }

    /// A raw HTTP/1.1 exchange, for requests reqwest will not send.
    async fn raw(&self, request: &[u8]) -> String {
        let mut s = UnixStream::connect(&self.sock).await.unwrap();
        let _ = s.write_all(request).await;
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
        String::from_utf8_lossy(&out).into_owned()
    }
}

async fn fixed(resp: reqwest::Response, status: u16, message: &str) {
    assert_eq!(resp.status().as_u16(), status);
    assert_eq!(
        resp.headers().get("content-type").unwrap(),
        "application/json"
    );
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["message"], message);
    assert_eq!(body["error"]["type"], "subfloor_vault");
}

// ---- tests ----

#[test]
fn authority_matches_the_sandbox_port() {
    assert_eq!(AUTHORITY, format!("127.0.0.1:{SANDBOX_PORT}"));
}

#[test]
fn nothing_is_logged() {
    let src = include_str!("../proxy.rs");
    let code = &src[..src.find("#[cfg(test)]").unwrap()];
    assert_eq!(code.matches("eprintln!").count(), 1);
    assert!(code.contains(r#"eprintln!("Vault key proxy stopped.");"#));
    for banned in ["println!(", "dbg!(", "tracing::", "log::", "{:?}", "{e}"] {
        assert!(!code.replace("eprintln!(", "").contains(banned), "{banned}");
    }
}

#[test]
fn bases_never_target_the_daemon() {
    for bad in [
        "http://127.0.0.1:39170/v1",
        "http://localhost:39170",
        "http://[::1]:39170/v1",
        "https://localhost:39170/v1",
        "https://0.0.0.0:39170/v1",
        "https://[::ffff:127.0.0.1]:39170/v1",
        "https://a.localhost:39170/v1",
        "http://llm.example.test/v1",
        "https://user:pw@llm.example.test/v1",
        "https://llm.example.test/v1?x=1",
    ] {
        assert!(!safe_base(bad, 39170), "{bad}");
    }
    for ok in [
        "http://127.0.0.1:8080/v1",
        "https://api.openai.com/v1",
        "https://llm.example.test:39170/v1",
    ] {
        assert!(safe_base(ok, 39170), "{ok}");
    }
    assert!(!safe_base("http://127.0.0.1/v1", 80));
    // The Serve proxy port is refused like the daemon port itself.
    for bad in [
        "http://127.0.0.1:39172/v1",
        "http://localhost:39172",
        "http://127.0.0.1:39170/v1",
    ] {
        assert!(!safe_base_of(bad, &[39170, 39172]), "{bad}");
    }
    assert!(safe_base_of("http://127.0.0.1:39173/v1", &[39170, 39172]));
}

#[tokio::test]
async fn leases_fit_their_kind_and_are_hashed() {
    let r = rig().await;
    let ttl = Duration::from_secs(60);
    let p = &r.proxy;
    assert!(p.lease(LOCAL, None, "github", None, ttl).is_none());
    assert!(p.lease(LOCAL, None, "custom", None, ttl).is_none());
    assert!(p.lease(LOCAL, None, "openai", Some("x"), ttl).is_none());
    assert!(
        p.lease(LOCAL, None, "openai-compatible", None, ttl)
            .is_none()
    );
    assert!(
        p.lease(LOCAL, None, "openai-compatible", Some("openai"), ttl)
            .is_none()
    );
    assert!(
        p.lease(LOCAL, None, "openai-compatible", Some("Bad"), ttl)
            .is_none()
    );
    let a = p.lease(LOCAL, None, "openai", None, ttl).unwrap();
    let b = p
        .lease(LOCAL, None, "openai-compatible", Some("my-llm"), ttl)
        .unwrap();
    for lease in [&a, &b] {
        let t = lease.token().expose();
        assert!(t.starts_with("sfp_") && t.len() == 47);
        assert!(
            presented(
                &HeaderMap::from_iter([(
                    header::AUTHORIZATION,
                    format!("Bearer {t}").parse().unwrap()
                )]),
                Auth::Bearer
            )
            .is_some()
        );
    }
    assert_ne!(a.token().expose(), b.token().expose());
    {
        let grants = p.leases.0.lock().unwrap();
        assert_eq!(grants.len(), 2);
        assert!(grants.iter().any(|g| g.hash == digest(a.token().expose())));
    }
    drop(a);
    assert_eq!(p.leases.0.lock().unwrap().len(), 1);
    drop(b);
    assert!(p.leases.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn sse_streams_chunk_by_chunk() {
    let r = rig().await;
    r.add("openai", None, None, KEY);
    let lease = r.lease("openai", None, None);
    let (tx, rx) = mpsc::channel(4);
    *r.up.gate.lock().unwrap() = Some(rx);
    let mut resp = r.post("/openai/responses", &lease).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    tx.send(Bytes::from_static(b"data: {\"delta\":\"one\"}\n\n"))
        .await
        .unwrap();
    // The first event arrives while the upstream is still open.
    let first = tokio::time::timeout(Duration::from_secs(5), resp.chunk())
        .await
        .expect("first chunk before the upstream finished")
        .unwrap()
        .unwrap();
    assert_eq!(&first[..], b"data: {\"delta\":\"one\"}\n\n");
    tx.send(Bytes::from_static(b"data: {\"delta\":\"two\"}\n\n"))
        .await
        .unwrap();
    tx.send(Bytes::from_static(b"data: [DONE]\n\n"))
        .await
        .unwrap();
    drop(tx);
    let rest = resp.bytes().await.unwrap();
    assert_eq!(&rest[..], b"data: {\"delta\":\"two\"}\n\ndata: [DONE]\n\n");
}

#[tokio::test]
async fn upstream_sees_only_the_real_key_and_allowlisted_headers() {
    let r = rig().await;
    let id = r.add("openai", None, None, KEY);
    let lease = r.lease("openai", None, None);
    let token = lease.token().expose().to_owned();
    let resp = r
        .post("/openai/responses", &lease)
        .header("accept", "text/event-stream")
        .header("user-agent", "opencode/2.6.3")
        .header("accept-encoding", "gzip, br")
        .header("x-opencode-session", "s1")
        .header("x-opencode-project", "p1")
        .header("x-session-id", "s1")
        .header("x-session-affinity", "a1")
        .header("traceparent", "00-abc-def-01")
        .header("b3", "abc-def-1")
        .header("cookie", "c=1")
        .header("openai-beta", "responses=v1")
        .header("x-forwarded-for", "10.0.0.1")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let h = resp.headers();
    for dropped in ["set-cookie", "server", "location", "x-ratelimit-echo"] {
        assert!(!h.contains_key(dropped), "{dropped}");
    }
    assert_eq!(h["x-ratelimit-remaining-requests"], "5");
    assert_eq!(h["x-request-id"], "req_1");
    assert_eq!(h["cache-control"], "no-cache");
    assert_eq!(resp.bytes().await.unwrap(), "data: ok\n\n");
    let rec = r.up.seen.lock().unwrap().remove(0);
    assert_eq!(
        (rec.method.as_str(), rec.uri.as_str()),
        ("POST", "/v1/responses")
    );
    assert_eq!(
        rec.headers["authorization"],
        format!("Bearer {KEY}").as_str()
    );
    assert_eq!(rec.headers["user-agent"], AGENT);
    assert_eq!(rec.headers["accept-encoding"], "identity");
    assert_eq!(rec.headers["content-type"], "application/json");
    assert_eq!(rec.headers["accept"], "text/event-stream");
    assert_eq!(&rec.body[..], br#"{"stream":true}"#);
    let mut names: Vec<_> = rec.headers.keys().map(|k| k.as_str()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "accept",
            "accept-encoding",
            "authorization",
            "content-length",
            "content-type",
            "host",
            "user-agent"
        ]
    );
    for v in rec.headers.values() {
        assert!(!v.to_str().unwrap().contains(&token));
        assert!(!v.to_str().unwrap().contains("sfp_"));
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(*r.fake.touched.lock().unwrap(), [id]);
    // Touch is batched: a second request within a minute does not write again.
    r.post("/openai/responses", &lease).send().await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(r.fake.touched.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_key_echoed_in_an_allowed_header_is_dropped() {
    let r = rig().await;
    r.add("deepseek", None, None, ECHO_KEY);
    let lease = r.lease("deepseek", None, None);
    let resp = r
        .post("/deepseek/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert!(!resp.headers().contains_key("x-ratelimit-echo"));
    for v in resp.headers().values() {
        assert!(!v.to_str().unwrap().contains(ECHO_KEY));
    }
    assert_eq!(r.up.seen.lock().unwrap()[0].uri, "/chat/completions");
}

#[tokio::test]
async fn bad_tokens_get_the_fixed_401() {
    let r = rig().await;
    r.add("openai", None, None, KEY);
    r.add("anthropic", None, None, KEY);
    r.add("openai-compatible", Some("my-llm"), None, KEY);
    let path = "/openai/responses";
    let unauthorized = |resp| fixed(resp, 401, BAD_TOKEN);
    unauthorized(r.request(Method::POST, path).send().await.unwrap()).await;
    for bad in [
        "Bearer sk-test-real-key-0001",
        "Bearer sfp_short",
        "bearer sfp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "Bearer sfp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "Bearer sfp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA+/",
    ] {
        let resp = r
            .request(Method::POST, path)
            .header("authorization", bad)
            .send()
            .await
            .unwrap();
        unauthorized(resp).await;
    }
    // Expired.
    let short = r
        .proxy
        .lease(LOCAL, None, "openai", None, Duration::from_millis(30))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    unauthorized(r.post(path, &short).send().await.unwrap()).await;
    // Revoked by dropping the lease.
    let gone = r.lease("openai", None, None);
    let token = gone.token().expose().to_owned();
    drop(gone);
    let resp = r
        .request(Method::POST, path)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    unauthorized(resp).await;
    // Another provider's token, or the right token in the wrong header.
    let anthropic = r.lease("anthropic", None, None);
    unauthorized(
        r.request(Method::POST, path)
            .bearer_auth(anthropic.token().expose())
            .send()
            .await
            .unwrap(),
    )
    .await;
    unauthorized(
        r.request(Method::POST, "/anthropic/messages")
            .bearer_auth(anthropic.token().expose())
            .send()
            .await
            .unwrap(),
    )
    .await;
    // Another alias of openai-compatible.
    let compat = r.lease("openai-compatible", Some("my-llm"), None);
    unauthorized(
        r.post("/other-llm/chat/completions", &compat)
            .send()
            .await
            .unwrap(),
    )
    .await;
    // Two tokens.
    let openai = r.lease("openai", None, None);
    let resp = r
        .post(path, &openai)
        .header(
            "authorization",
            format!("Bearer {}", openai.token().expose()),
        )
        .send()
        .await
        .unwrap();
    unauthorized(resp).await;
    assert_eq!(r.hits(), 0);
    // The valid ones work.
    assert_eq!(r.post(path, &openai).send().await.unwrap().status(), 200);
    assert_eq!(
        r.post("/my-llm/chat/completions", &compat)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(r.up.seen.lock().unwrap()[1].uri, "/my-llm/chat/completions");
}

#[tokio::test]
async fn only_the_allowlisted_method_and_path() {
    let r = rig().await;
    r.add("openai", None, None, KEY);
    r.add("deepseek", None, None, KEY);
    r.add("anthropic", None, None, KEY);
    let openai = r.lease("openai", None, None);
    let deepseek = r.lease("deepseek", None, None);
    for (method, path, lease) in [
        (Method::POST, "/openai/chat/completions", &openai),
        (Method::GET, "/openai/models", &openai),
        (Method::POST, "/openai/models", &openai),
        (Method::POST, "/openai/responses/", &openai),
        (Method::POST, "/openai//responses", &openai),
        (Method::POST, "/openai/%72esponses", &openai),
        (Method::PUT, "/openai/responses", &openai),
        (Method::DELETE, "/openai/responses", &openai),
        (Method::POST, "/openai", &openai),
        (Method::POST, "/OPENAI/responses", &openai),
        (Method::POST, "/deepseek/v1/chat/completions", &deepseek),
        (Method::GET, "/deepseek/models", &deepseek),
        (Method::POST, "/opencode/chat/completions", &deepseek),
        (Method::POST, "/anthropic/v1/messages", &deepseek),
        (Method::POST, "/anthropic/messages/count_tokens", &deepseek),
        (Method::POST, "/", &deepseek),
    ] {
        let resp = r
            .request(method.clone(), path)
            .bearer_auth(lease.token().expose())
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 404, "{method} {path}");
        fixed(resp, 404, NOT_FOUND).await;
    }
    // Dot segments (reqwest would normalize them, so send them raw).
    let t = openai.token().expose();
    for path in [
        "/openai/x/../responses",
        "/openai/./responses",
        "/deepseek/../openai/responses",
    ] {
        let out = r
            .raw(format!(
                "POST {path} HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .as_bytes())
            .await;
        assert!(out.starts_with("HTTP/1.1 404"), "{path}: {out}");
    }
    let resp = r
        .request(Method::OPTIONS, "/openai/responses")
        .send()
        .await
        .unwrap();
    fixed(resp, 405, METHOD).await;
    // OpenAI's WebSocket probe: fixed 404, token or not, never proxied.
    for with_token in [false, true] {
        let mut req = r
            .request(Method::GET, "/openai/responses")
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
        if with_token {
            req = req.bearer_auth(openai.token().expose());
        }
        fixed(req.send().await.unwrap(), 404, NOT_FOUND).await;
    }
    // An upgrade on the allowed POST is refused.
    let resp = r
        .post("/openai/responses", &openai)
        .header("connection", "Upgrade")
        .header("upgrade", "h2c")
        .send()
        .await
        .unwrap();
    fixed(resp, 400, MALFORMED).await;
    // Other kinds drop the query string.
    let resp = r
        .post(
            "/deepseek/chat/completions?target=http://evil.test",
            &deepseek,
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(r.up.seen.lock().unwrap()[0].uri, "/chat/completions");
    assert_eq!(r.hits(), 1);
}

#[tokio::test]
async fn anthropic_keeps_query_and_maps_to_v1() {
    let r = rig().await;
    r.add("anthropic", None, None, KEY);
    let lease = r.lease("anthropic", None, None);
    let resp = r
        .post("/anthropic/messages?beta=true", &lease)
        .header("anthropic-version", "2023-06-01")
        .header("anthropic-beta", "effort-2025-11-24")
        .header("anthropic-beta", "fine-grained-tool-streaming-2025-05-14")
        .header("authorization", "Bearer stray")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let seen = r.up.seen.lock().unwrap();
    let rec = &seen[0];
    assert_eq!(rec.uri, "/v1/messages?beta=true");
    assert_eq!(rec.headers["x-api-key"], KEY);
    assert!(!rec.headers.contains_key("authorization"));
    assert_eq!(rec.headers["anthropic-version"], "2023-06-01");
    let betas: Vec<_> = rec.headers.get_all("anthropic-beta").iter().collect();
    assert_eq!(
        betas,
        [
            "effort-2025-11-24",
            "fine-grained-tool-streaming-2025-05-14"
        ]
    );
}

#[tokio::test]
async fn origin_host_and_framing_are_checked() {
    let r = rig().await;
    r.add("openai", None, None, KEY);
    let lease = r.lease("openai", None, None);
    let path = "/openai/responses";
    let resp = r
        .post(path, &lease)
        .header("origin", "https://evil.test")
        .send()
        .await
        .unwrap();
    fixed(resp, 403, REFUSED).await;
    for host in [
        "localhost:4319",
        "127.0.0.1",
        "127.0.0.1:",
        "127.0.0.1:0",
        "127.0.0.1:4319.evil.test",
        "evil.test",
    ] {
        let resp = r
            .post(path, &lease)
            .header("host", host)
            .send()
            .await
            .unwrap();
        fixed(resp, 403, REFUSED).await;
    }
    let t = lease.token().expose();
    let body = r#"{"stream":true}"#;
    let raw = |head: String| format!("{head}\r\n\r\n{body}");
    for request in [
        // Two Host headers.
        raw(format!(
            "POST {path} HTTP/1.1\r\nHost: {AUTHORITY}\r\nHost: evil.test\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\nConnection: close",
            body.len()
        )),
        // Absolute-form target.
        raw(format!(
            "POST http://{AUTHORITY}{path} HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\nConnection: close",
            body.len()
        )),
    ] {
        let out = r.raw(request.as_bytes()).await;
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    }
    // Conflicting framing never reaches the upstream.
    for framing in [
        format!("Content-Length: {}\r\nContent-Length: 3", body.len()),
        format!(
            "Content-Length: {}\r\nTransfer-Encoding: chunked",
            body.len()
        ),
        "Transfer-Encoding: gzip".to_owned(),
    ] {
        let out = r
            .raw(raw(format!(
                "POST {path} HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\n{framing}\r\nConnection: close"
            ))
            .as_bytes())
            .await;
        assert!(!out.starts_with("HTTP/1.1 2"), "{framing}: {out}");
    }
    assert_eq!(r.hits(), 0);
    // A chunked body is re-framed with a Content-Length upstream.
    let out = r
        .raw(format!(
            "POST {path} HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        )
        .as_bytes())
        .await;
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    let seen = r.up.seen.lock().unwrap();
    assert_eq!(&seen[0].body[..], body.as_bytes());
    assert!(!seen[0].headers.contains_key("transfer-encoding"));
    assert_eq!(
        seen[0].headers["content-length"],
        body.len().to_string().as_str()
    );
}

#[tokio::test]
async fn bodies_over_32_mib_get_413() {
    let r = rig().await;
    r.add("openai", None, None, KEY);
    let lease = r.lease("openai", None, None);
    let t = lease.token().expose();
    // Declared too large: refused before reading.
    let out = r
        .raw(format!(
            "POST /openai/responses HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_BODY + 1
        )
        .as_bytes())
        .await;
    assert!(out.starts_with("HTTP/1.1 413"), "{out}");
    assert!(out.contains(TOO_LARGE));
    // Chunked past the limit: refused while reading.
    let mut s = UnixStream::connect(&r.sock).await.unwrap();
    s.write_all(
        format!(
            "POST /openai/responses HTTP/1.1\r\nHost: {AUTHORITY}\r\nAuthorization: Bearer {t}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let chunk = vec![b'a'; 1 << 20];
    for _ in 0..33 {
        let mut frame = format!("{:x}\r\n", chunk.len()).into_bytes();
        frame.extend_from_slice(&chunk);
        frame.extend_from_slice(b"\r\n");
        if s.write_all(&frame).await.is_err() {
            break;
        }
    }
    let _ = s.write_all(b"0\r\n\r\n").await;
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
    let out = String::from_utf8_lossy(&out);
    assert!(out.starts_with("HTTP/1.1 413"), "{out}");
    assert_eq!(r.hits(), 0);
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let r = rig().await;
    r.add("deepseek", None, None, MOVED_KEY);
    let lease = r.lease("deepseek", None, None);
    let resp = r
        .post("/deepseek/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    assert!(!resp.headers().contains_key("location"));
    fixed(resp, 502, REDIRECT).await;
    let seen = r.up.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen.iter().all(|rec| rec.uri != "/elsewhere"));
}

#[tokio::test]
async fn provider_rejection_is_replaced_and_recorded() {
    let r = rig().await;
    let id = r.add("ollama-cloud", None, None, REJECT_401);
    let lease = r.lease("ollama-cloud", None, None);
    let resp = r
        .post("/ollama-cloud/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    assert_eq!(r.up.seen.lock().unwrap()[0].uri, "/v1/chat/completions");
    let text = resp.headers().clone();
    let body = {
        assert_eq!(resp.status(), 401);
        resp.text().await.unwrap()
    };
    assert!(body.contains(REJECTED) && !body.contains("Incorrect") && !body.contains(REJECT_401));
    assert!(
        text.values()
            .all(|v| !v.to_str().unwrap().contains(REJECT_401))
    );
    assert_eq!(*r.fake.rejected.lock().unwrap(), [(id, 1)]);
    // 403 too, with the status kept.
    r.rotate(id, REJECT_403);
    let resp = r
        .post("/ollama-cloud/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    fixed(resp, 403, REJECTED).await;
    assert_eq!(*r.fake.rejected.lock().unwrap(), [(id, 1), (id, 2)]);
}

#[tokio::test]
async fn rate_limits_pass_through() {
    let r = rig().await;
    r.add("openai", None, None, BUSY_KEY);
    let lease = r.lease("openai", None, None);
    for _ in 0..3 {
        let resp = r.post("/openai/responses", &lease).send().await.unwrap();
        assert_eq!(resp.status(), 429);
        assert_eq!(resp.headers()["retry-after"], "7");
        assert_eq!(resp.headers()["x-ratelimit-reset-requests"], "7s");
        assert_eq!(
            resp.text().await.unwrap(),
            r#"{"error":{"message":"slow down"}}"#
        );
    }
    // No caching or failing fast: every retry reaches the upstream.
    assert_eq!(r.hits(), 3);
}

#[tokio::test]
async fn rotation_and_project_overrides_apply_per_request() {
    let r = rig().await;
    let (p, q) = (Uuid::new_v4(), Uuid::new_v4());
    let global = r.add("deepseek", None, None, KEY);
    let lease = r.lease("deepseek", None, Some(p));
    let other = r.lease("deepseek", None, Some(q));
    let path = "/deepseek/chat/completions";
    let key_seen = |i: usize| presented_key(&r.up.seen.lock().unwrap()[i].headers);
    r.post(path, &lease).send().await.unwrap();
    assert_eq!(key_seen(0), KEY);
    r.rotate(global, KEY_NEW);
    r.post(path, &lease).send().await.unwrap();
    assert_eq!(key_seen(1), KEY_NEW);
    r.add("deepseek", None, Some(p), PROJECT_KEY);
    r.post(path, &lease).send().await.unwrap();
    assert_eq!(key_seen(2), PROJECT_KEY);
    r.post(path, &other).send().await.unwrap();
    assert_eq!(key_seen(3), KEY_NEW);
}

#[tokio::test]
async fn a_run_opens_only_its_own_persons_keys() {
    const ONE: &str = "one@example.com";
    const TWO: &str = "two@example.com";
    let r = rig().await;
    let ttl = Duration::from_secs(60);
    let project = Uuid::new_v4();
    let lease = |login| {
        r.proxy
            .lease(login, Some(project), "openai", None, ttl)
            .unwrap()
    };
    let path = "/openai/responses";
    r.add("openai", None, None, KEY);
    let (own, one, two) = (lease(LOCAL), lease(ONE), lease(TWO));
    // The owner's key never stands in for a member's.
    for member in [&one, &two] {
        fixed(r.post(path, member).send().await.unwrap(), 424, NO_KEY).await;
    }
    r.add_for(ONE, "openai", None, None, KEY_NEW);
    r.add_for(TWO, "openai", None, Some(project), PROJECT_KEY);
    for lease in [&own, &one, &two] {
        assert_eq!(r.post(path, lease).send().await.unwrap().status(), 200);
    }
    let seen: Vec<String> = {
        let seen = r.up.seen.lock().unwrap();
        seen.iter().map(|s| presented_key(&s.headers)).collect()
    };
    assert_eq!(seen, [KEY, KEY_NEW, PROJECT_KEY]);
    // Leaving one project ends that project's tokens, leaving the last one
    // all of them; other people's stay.
    let elsewhere = r.proxy.lease(ONE, None, "openai", None, ttl).unwrap();
    r.proxy.leases.withdraw(ONE, Some(project));
    fixed(r.post(path, &one).send().await.unwrap(), 401, BAD_TOKEN).await;
    let ok = r.post(path, &elsewhere).send().await.unwrap();
    assert_eq!(ok.status(), 200);
    r.proxy.leases.withdraw(ONE, None);
    let gone = r.post(path, &elsewhere).send().await.unwrap();
    fixed(gone, 401, BAD_TOKEN).await;
    assert_eq!(r.post(path, &two).send().await.unwrap().status(), 200);
    // A member's own endpoint must be public; the owner's may be local.
    r.add_for(ONE, "openai-compatible", Some("near"), None, KEY_NEW);
    let near = r
        .proxy
        .lease(ONE, None, "openai-compatible", Some("near"), ttl)
        .unwrap();
    let hits = r.hits();
    let refused = r.post("/near/chat/completions", &near);
    fixed(refused.send().await.unwrap(), 424, BAD_BASE).await;
    assert_eq!(r.hits(), hits);
}

#[tokio::test]
async fn vault_states_get_fixed_errors() {
    let r = rig().await;
    let lease = r.lease("openai", None, None);
    let path = "/openai/responses";
    fixed(r.post(path, &lease).send().await.unwrap(), 424, NO_KEY).await;
    let id = r.add("openai", None, None, KEY);
    r.fake
        .locked
        .store(true, std::sync::atomic::Ordering::SeqCst);
    fixed(r.post(path, &lease).send().await.unwrap(), 423, LOCKED).await;
    r.fake
        .locked
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // A value dropped by a key reset.
    r.fake.entries.lock().unwrap()[0].value = None;
    fixed(r.post(path, &lease).send().await.unwrap(), 424, NO_VALUE).await;
    r.rotate(id, KEY);
    assert_eq!(r.post(path, &lease).send().await.unwrap().status(), 200);
    // A stored base URL aimed at the daemon itself is never contacted.
    r.add("openai-compatible", Some("loop"), None, KEY);
    r.fake.entries.lock().unwrap()[1].base_url = Some(format!("http://127.0.0.1:{DAEMON_PORT}/v1"));
    let compat = r.lease("openai-compatible", Some("loop"), None);
    fixed(
        r.post("/loop/chat/completions", &compat)
            .send()
            .await
            .unwrap(),
        424,
        BAD_BASE,
    )
    .await;
    assert_eq!(r.hits(), 1);
}

#[tokio::test]
async fn at_most_16_in_flight() {
    let r = rig().await;
    r.add("openai-compatible", Some("hold"), None, KEY);
    let lease = r.lease("openai-compatible", Some("hold"), None);
    let mut held = Vec::new();
    for _ in 0..IN_FLIGHT {
        let resp = r
            .post("/hold/chat/completions", &lease)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        held.push(resp);
    }
    let resp = r
        .post("/hold/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.headers()["retry-after"], "1");
    fixed(resp, 429, BUSY).await;
    assert_eq!(r.hits(), IN_FLIGHT);
    r.up.release.send_replace(true);
    for resp in held {
        assert_eq!(resp.bytes().await.unwrap(), "data: released\n\n");
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let resp = r
        .post("/hold/chat/completions", &lease)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn revoking_or_expiring_a_lease_cuts_its_stream() {
    for expire in [false, true] {
        let r = rig().await;
        r.add("openai", None, None, KEY);
        let lease = if expire {
            r.proxy
                .lease(LOCAL, None, "openai", None, Duration::from_millis(400))
                .unwrap()
        } else {
            r.lease("openai", None, None)
        };
        let (tx, rx) = mpsc::channel(4);
        *r.up.gate.lock().unwrap() = Some(rx);
        let mut resp = r.post("/openai/responses", &lease).send().await.unwrap();
        tx.send(Bytes::from_static(b"data: one\n\n")).await.unwrap();
        assert_eq!(&resp.chunk().await.unwrap().unwrap()[..], b"data: one\n\n");
        if !expire {
            drop(lease);
        }
        let next = tokio::time::timeout(Duration::from_secs(5), resp.chunk())
            .await
            .expect("stream cut promptly");
        assert!(next.is_err(), "expire={expire}");
        drop(tx);
    }
}

#[tokio::test]
async fn research_route_takes_only_its_own_lease_kind() {
    use crate::research::{child::Child, web};
    let r = rig().await;
    r.add("deepseek", None, None, KEY);
    let ttl = Duration::from_secs(60);
    let child = Arc::new(Child::client(
        web::Run::new(None, Default::default()).unwrap(),
        Default::default(),
    ));
    let weak = || Arc::downgrade(&child);
    let research = r.proxy.research_lease(LOCAL, weak(), ttl).unwrap();
    let provider = r.lease("deepseek", None, None);
    let token = research.token().expose().to_owned();
    assert!(token.starts_with("sfr_") && token.len() == 47);
    assert!(!research.listed() && !provider.listed());
    let mcp = |bearer: Option<&str>, body: &str| {
        let req = r.request(Method::POST, RESEARCH_PATH).body(body.to_owned());
        match bearer {
            Some(t) => req.bearer_auth(t),
            None => req,
        }
        .send()
    };
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    // No token, a provider token or a malformed one: nothing but the fixed 401.
    for bearer in [None, Some(provider.token().expose()), Some("sfr_short")] {
        fixed(mcp(bearer, list).await.unwrap(), 401, BAD_RESEARCH_TOKEN).await;
    }
    // A research token is never a provider key.
    let resp = r
        .request(Method::POST, "/deepseek/chat/completions")
        .bearer_auth(&token)
        .body(r#"{"stream":true}"#)
        .send()
        .await
        .unwrap();
    fixed(resp, 401, BAD_TOKEN).await;
    assert_eq!(r.hits(), 0);
    assert!(!research.listed());
    let json = |resp: reqwest::Response| async move {
        assert_eq!(resp.status(), 200);
        resp.json::<serde_json::Value>().await.unwrap()
    };
    // As OpenCode 2.6.3 connects: discover probe, initialize, initialized, the
    // event stream, then the tool list.
    let discover = json(mcp(Some(&token), r#"{"jsonrpc":"2.0","id":"server-discover-probe-1","method":"server/discover","params":{}}"#).await.unwrap()).await;
    assert_eq!(discover["error"]["code"], -32601);
    let init = json(mcp(Some(&token), r#"{"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"opencode","version":"2.6.3"}},"jsonrpc":"2.0","id":0}"#).await.unwrap()).await;
    assert_eq!(init["result"]["serverInfo"]["name"], "subfloor-research");
    let note = mcp(
        Some(&token),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    )
    .await
    .unwrap();
    assert_eq!(note.status(), 202);
    assert!(note.bytes().await.unwrap().is_empty());
    let stream = r
        .request(Method::GET, RESEARCH_PATH)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    fixed(stream, 405, MCP_METHOD).await;
    assert!(!research.listed());
    let tools = json(mcp(Some(&token), list).await.unwrap()).await;
    let names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["web_search", "web_fetch", "source"]);
    assert!(research.listed());
    let call = json(mcp(Some(&token), r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"web_search","arguments":{"query":"rust"}}}"#).await.unwrap()).await;
    assert_eq!(call["result"]["content"][0]["text"], web::NO_CLIENT);
    let bad = mcp(Some(&token), "not json").await.unwrap();
    assert_eq!(bad.status(), 400);
    assert_eq!(
        bad.json::<serde_json::Value>().await.unwrap()["error"]["code"],
        -32700
    );
    let big = "x".repeat(MAX_MCP_BODY + 1);
    fixed(mcp(Some(&token), &big).await.unwrap(), 413, MCP_BODY).await;
    // A browser page cannot drive it, and the Host must be the sandbox's.
    let resp = r
        .request(Method::POST, RESEARCH_PATH)
        .bearer_auth(&token)
        .header("origin", "http://evil.example")
        .body(list)
        .send()
        .await
        .unwrap();
    fixed(resp, 403, REFUSED).await;
    // The route dies with the lease.
    drop(research);
    fixed(
        mcp(Some(&token), list).await.unwrap(),
        401,
        BAD_RESEARCH_TOKEN,
    )
    .await;
    // And with the run itself.
    let again = r.proxy.research_lease(LOCAL, weak(), ttl).unwrap();
    let token = again.token().expose().to_owned();
    drop(child);
    fixed(
        mcp(Some(&token), list).await.unwrap(),
        401,
        BAD_RESEARCH_TOKEN,
    )
    .await;
}

/// A stand-in tool server: a fixed tool list and an echoing call.
struct Echo;

impl ToolServer for Echo {
    fn answer(&self, message: Value) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + '_>> {
        Box::pin(async move {
            let tools = || serde_json::json!([{"name":"subfloor_docs"}]);
            match crate::research::mcp::parse(message, "subfloor", tools, |_| true) {
                crate::research::mcp::Message::Answer(answer) => answer,
                crate::research::mcp::Message::Call(call) => Some(
                    crate::research::mcp::tool_result(call.id, &call.name, false),
                ),
            }
        })
    }
}

#[tokio::test]
async fn lead_route_takes_only_its_own_lease_kind() {
    use crate::research::{child::Child, web};
    let r = rig().await;
    r.add("deepseek", None, None, KEY);
    let ttl = Duration::from_secs(60);
    let server: Arc<dyn ToolServer> = Arc::new(Echo);
    let weak = || Arc::downgrade(&server);
    let lead = r
        .proxy
        .tools_lease(LOCAL, Route::Lead, weak(), ttl)
        .unwrap();
    let child = Arc::new(Child::client(
        web::Run::new(None, Default::default()).unwrap(),
        Default::default(),
    ));
    let research = r
        .proxy
        .research_lease(LOCAL, Arc::downgrade(&child), ttl)
        .unwrap();
    let provider = r.lease("deepseek", None, None);
    let token = lead.token().expose().to_owned();
    assert!(token.starts_with("sfl_") && token.len() == 47);
    let mcp = |path: &'static str, bearer: Option<&str>, body: &str| {
        let req = r.request(Method::POST, path).body(body.to_owned());
        match bearer {
            Some(t) => req.bearer_auth(t),
            None => req,
        }
        .send()
    };
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    // No token, another kind's token, a forged one: the fixed 401.
    let forged = format!("sfl_{}", "A".repeat(43));
    for bearer in [
        None,
        Some(provider.token().expose()),
        Some(research.token().expose()),
        Some("sfl_short"),
        Some(forged.as_str()),
    ] {
        fixed(
            mcp(LEAD_PATH, bearer, list).await.unwrap(),
            401,
            BAD_LEAD_TOKEN,
        )
        .await;
    }
    // A lead token opens neither the research route nor a provider route.
    fixed(
        mcp(RESEARCH_PATH, Some(&token), list).await.unwrap(),
        401,
        BAD_RESEARCH_TOKEN,
    )
    .await;
    let resp = r
        .request(Method::POST, "/deepseek/chat/completions")
        .bearer_auth(&token)
        .body(r#"{"stream":true}"#)
        .send()
        .await
        .unwrap();
    fixed(resp, 401, BAD_TOKEN).await;
    assert_eq!(r.hits(), 0);
    assert!(!lead.listed() && !research.listed());
    let stream = r
        .request(Method::GET, LEAD_PATH)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    fixed(stream, 405, LEAD_METHOD).await;
    let big = "x".repeat(MAX_MCP_BODY + 1);
    fixed(
        mcp(LEAD_PATH, Some(&token), &big).await.unwrap(),
        413,
        LEAD_BODY,
    )
    .await;
    assert!(!lead.listed());
    let tools = mcp(LEAD_PATH, Some(&token), list).await.unwrap();
    assert_eq!(tools.status(), 200);
    let tools: Value = tools.json().await.unwrap();
    assert_eq!(tools["result"]["tools"][0]["name"], "subfloor_docs");
    assert!(lead.listed() && !research.listed());
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"subfloor_docs","arguments":{}}}"#;
    let answer: Value = mcp(LEAD_PATH, Some(&token), call)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(answer["result"]["content"][0]["text"], "subfloor_docs");
    // The route dies with the lease, and with the run's server.
    drop(lead);
    fixed(
        mcp(LEAD_PATH, Some(&token), list).await.unwrap(),
        401,
        BAD_LEAD_TOKEN,
    )
    .await;
    let again = r
        .proxy
        .tools_lease(LOCAL, Route::Lead, weak(), ttl)
        .unwrap();
    let token = again.token().expose().to_owned();
    drop(server);
    fixed(
        mcp(LEAD_PATH, Some(&token), list).await.unwrap(),
        401,
        BAD_LEAD_TOKEN,
    )
    .await;
}
