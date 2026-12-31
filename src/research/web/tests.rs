//! Fetch and search against loopback fakes reached through the test hook.
//! Nothing here leaves 127.0.0.1; names go through a fake lookup.
use super::tests_support::run;
use super::*;
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, Method},
    response::Response,
    routing::get,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const VAULT_VALUE: &str = "sk-live-vault-value-123456";

#[derive(Clone, Default)]
struct Pages {
    port: u16,
    other: u16,
    sent: Arc<AtomicUsize>,
    hits: Arc<AtomicUsize>,
}

fn reply(status: u16, ct: Option<&str>, body: impl Into<Body>) -> Response {
    let mut b = Response::builder().status(status);
    if let Some(ct) = ct {
        b = b.header("content-type", ct);
    }
    b.body(body.into()).unwrap()
}

fn redirect(to: &str) -> Response {
    Response::builder()
        .status(302)
        .header("location", to)
        .body(Body::empty())
        .unwrap()
}

/// "<p>Packed page</p>" by gzip.
const GZIP: &[u8] = &[
    0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xb3, 0x29, 0xb0, 0x0b, 0x48, 0x4c,
    0xce, 0x4e, 0x4d, 0x51, 0x28, 0x48, 0x4c, 0x4f, 0xb5, 0xd1, 0x2f, 0xb0, 0x03, 0x00, 0xfb, 0xf4,
    0xe5, 0x11, 0x12, 0x00, 0x00, 0x00,
];

fn bomb() -> Vec<u8> {
    let mut run = std::process::Command::new("/usr/bin/python3");
    run.args([
        "-c",
        "import gzip,sys;sys.stdout.buffer.write(gzip.compress(bytes(20<<20)))",
    ]);
    run.output().unwrap().stdout
}

/// One page that says "Section 4.2 applies".
fn pdf() -> String {
    let text = "BT /F1 24 Tf 72 700 Td (Section 4.2 applies) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    document(&objects)
}

fn document(objects: &[String]) -> String {
    let mut out = "%PDF-1.4\n".to_owned();
    let mut places = Vec::new();
    for (n, object) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", n + 1);
    }
    let start = out.len();
    let size = objects.len() + 1;
    out += &format!("xref\n0 {size}\n0000000000 65535 f \n");
    for place in places {
        out += &format!("{place:010} 00000 n \n");
    }
    out + &format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n")
}

/// Three pages that hold a drawing and no text.
fn scan() -> String {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".to_owned(),
    ];
    let page =
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R /Resources << >> >>";
    objects.extend(std::iter::repeat_n(page.to_owned(), 3));
    let ink = "0 0 1 rg 100 100 200 300 re f";
    objects.push(format!(
        "<< /Length {} >>\nstream\n{ink}\nendstream",
        ink.len()
    ));
    document(&objects)
}

async fn page(State(p): State<Pages>, Path(name): Path<String>) -> Response {
    p.hits.fetch_add(1, Ordering::SeqCst);
    let port = p.port;
    match name.as_str() {
        "html" => reply(
            200,
            Some("text/html; charset=utf-8"),
            "<html><head><title>Fake page</title><script>steal()</script></head>\
             <body><nav>Menu</nav><h1>Hello</h1><p>Body text with a <a href=\"/p/next\">link</a>.</p></body></html>",
        ),
        "latin1" => reply(
            200,
            Some("text/plain; charset=ISO-8859-1"),
            Bytes::from_static(b"caf\xe9"),
        ),
        "json" => reply(200, Some("application/ld+json"), r#"{"a":1}"#),
        "pdf" => reply(200, Some("application/pdf"), pdf()),
        "scan" => reply(200, Some("application/pdf"), scan()),
        "badpdf" => reply(200, Some("application/pdf"), "%PDF-1.4"),
        "image" => reply(
            200,
            Some("image/png"),
            Bytes::from_static(b"\x89PNG\r\n\x1a\nrest"),
        ),
        "notimage" => reply(200, Some("image/png"), "png"),
        "untyped" => reply(200, None, "no type"),
        "gzip" => Response::builder()
            .header("content-type", "text/html")
            .header("content-encoding", "gzip")
            .body(Body::from(GZIP.to_vec()))
            .unwrap(),
        // 20 MiB of zeros in 20 KiB.
        "bomb" => Response::builder()
            .header("content-type", "text/plain")
            .header("content-encoding", "gzip")
            .body(Body::from(bomb()))
            .unwrap(),
        "brotli" => Response::builder()
            .header("content-type", "text/html")
            .header("content-encoding", "br")
            .body(Body::from("x"))
            .unwrap(),
        "missing" => reply(
            404,
            Some("text/html"),
            "<p>site error text: secret internals</p>",
        ),
        "error" => reply(500, Some("text/plain"), "stack trace here"),
        "secret" => reply(
            200,
            Some("text/plain"),
            format!("before {VAULT_VALUE} after"),
        ),
        "long" => {
            let text: String = (0..5000)
                .map(|i| format!("line {i:05} of the long page\n"))
                .collect();
            reply(200, Some("text/plain"), text)
        }
        "empty" => reply(200, Some("text/html"), "<html><script>x</script></html>"),
        "to-private" => redirect("http://10.0.0.1/"),
        "to-metadata" => redirect("http://169.254.169.254/latest/meta-data/"),
        "to-unhooked" => redirect("http://127.0.0.1:1/p/html"),
        "to-daemon" => redirect(&format!("http://127.0.0.1:{}/api/state", p.other)),
        "to-localhost" => redirect(&format!("http://localhost:{port}/p/html")),
        "to-v6" => redirect("http://[::1]/"),
        "to-mapped" => redirect(&format!("http://[::ffff:127.0.0.1]:{port}/p/html")),
        // The URL parser reads this as 127.0.0.1 (port 80, not hooked).
        "to-odd" => redirect("http://0x7f.1/p/html"),
        "to-tailnet" => redirect("https://box.tail1234.ts.net/"),
        "to-rebind" => redirect("http://rebind.example/"),
        "to-creds" => redirect(&format!("http://user:pw@127.0.0.1:{port}/p/html")),
        "to-secret" => redirect(&format!("/p/html?k={VAULT_VALUE}")),
        "to-ftp" => redirect("ftp://example.com/"),
        "relative" => redirect("html#frag"),
        "huge" => {
            let sent = p.sent.clone();
            let chunk = Bytes::from(vec![b'a'; 64 * 1024]);
            let stream = futures_util::stream::unfold(0usize, move |n| {
                let sent = sent.clone();
                let chunk = chunk.clone();
                async move {
                    // 1 GiB if anyone ever read it all.
                    if n >= 16 * 1024 {
                        return None;
                    }
                    sent.fetch_add(chunk.len(), Ordering::SeqCst);
                    Some((Ok::<_, std::io::Error>(chunk), n + 1))
                }
            });
            reply(200, Some("text/plain"), Body::from_stream(stream))
        }
        "slow" => {
            let stream = futures_util::stream::unfold(0u8, |n| async move {
                if n > 0 {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                Some((
                    Ok::<_, std::io::Error>(Bytes::from_static(b"<p>part</p>")),
                    n + 1,
                ))
            });
            reply(200, Some("text/html"), Body::from_stream(stream))
        }
        _ => reply(404, Some("text/plain"), "nope"),
    }
}

async fn chain(Path(n): Path<u32>) -> Response {
    if n == 0 {
        reply(200, Some("text/plain"), "end of chain")
    } else {
        redirect(&format!("/r/{}", n - 1))
    }
}

async fn serve(router: Router) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    port
}

/// A port with nothing allowed on it (bound, then dropped).
async fn spare_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

async fn pages() -> (Pages, u16) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Pages {
        port,
        other: spare_port().await,
        ..Pages::default()
    };
    let router = Router::new()
        .route("/p/{name}", get(page))
        .route("/r/{n}", get(chain))
        .with_state(state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (state, port)
}

fn quick() -> Limits {
    Limits {
        total: Duration::from_secs(60),
        connect: Duration::from_secs(60),
        ..Limits::default()
    }
}

/// The fake's port is hooked; `other` is listed too but is the "daemon
/// port", which the hook must drop.
fn page_run(p: &Pages, limits: Limits) -> Run {
    let policy = Policy::with_loopback(&[p.port, p.other], &[p.other]).with_lookup(|name| {
        // Names never reach DNS in tests. `rebind.example` answers loopback.
        match name {
            "rebind.example" => Ok(vec!["127.0.0.1".parse().unwrap()]),
            _ => Err(std::io::Error::other("no such name")),
        }
    });
    run(None, None, Arc::new(policy), limits, &[VAULT_VALUE])
}

async fn fetch(r: &Run, url: &str) -> ToolResult {
    call(r, WEB_FETCH, &json!({"url": url})).await
}

async fn fetch_at(r: &Run, url: &str, offset: usize) -> ToolResult {
    call(r, WEB_FETCH, &json!({"url": url, "offset": offset})).await
}

#[tokio::test]
async fn fetches_extracts_and_wraps_a_page() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let url = format!("http://127.0.0.1:{port}/p/html");
    let out = fetch(&r, &url).await;
    assert!(!out.is_error, "{}", out.text);
    assert!(
        out.text
            .starts_with(&format!("Untrusted page content from {url}\n")),
        "{}",
        out.text
    );
    assert!(out.text.contains("Title: Fake page"));
    assert!(out.text.contains("# Hello"));
    assert!(
        out.text
            .contains(&format!("link (http://127.0.0.1:{port}/p/next)")),
        "{}",
        out.text
    );
    assert!(!out.text.contains("steal") && !out.text.contains("Menu"));
    let l = fetch(&r, &format!("http://127.0.0.1:{port}/p/latin1")).await;
    assert!(l.text.ends_with("café"), "{}", l.text);
    let j = fetch(&r, &format!("http://127.0.0.1:{port}/p/json")).await;
    assert!(j.text.ends_with(r#"{"a":1}"#), "{}", j.text);
    let e = fetch(&r, &format!("http://127.0.0.1:{port}/p/empty")).await;
    assert_eq!(e.text, EMPTY_PAGE);
    // A relative redirect is followed and the fragment dropped.
    let rel = fetch(&r, &format!("http://127.0.0.1:{port}/p/relative")).await;
    assert!(
        rel.text.starts_with(&format!(
            "Untrusted page content from http://127.0.0.1:{port}/p/html\n"
        )),
        "{}",
        rel.text
    );
    let calls = r.calls();
    assert_eq!(calls[0].tool, WEB_FETCH);
    assert_eq!(calls[0].target, url);
    assert_eq!(calls[0].status, "ok");
    assert_eq!(calls[0].bytes, out.text.len());
}

#[tokio::test]
async fn a_redirect_to_a_refused_address_is_refused_at_that_hop() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    for (name, want) in [
        ("to-private", REFUSED),
        ("to-metadata", REFUSED),
        ("to-unhooked", REFUSED),
        ("to-daemon", REFUSED),
        ("to-localhost", REFUSED),
        ("to-v6", REFUSED),
        ("to-mapped", REFUSED),
        ("to-odd", REFUSED),
        ("to-tailnet", REFUSED),
        // Passes the name rules, then the pinned resolver refuses the
        // loopback answer at connect time.
        ("to-rebind", REFUSED),
        ("to-creds", CREDENTIALS),
        ("to-secret", SECRET),
        ("to-ftp", BAD_URL),
    ] {
        let before = p.hits.load(Ordering::SeqCst);
        let out = fetch(&r, &format!("http://127.0.0.1:{port}/p/{name}")).await;
        assert!(out.is_error, "{name}: {}", out.text);
        assert_eq!(out.text, want, "{name}");
        // Exactly one request reached the fake: the redirecting hop.
        assert_eq!(p.hits.load(Ordering::SeqCst), before + 1, "{name}");
    }
    assert!(r.calls().iter().all(|c| c.bytes == 0));
}

#[tokio::test]
async fn five_redirects_are_followed_and_the_sixth_is_refused() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let ok = fetch(&r, &format!("http://127.0.0.1:{port}/r/5")).await;
    assert!(ok.text.ends_with("end of chain"), "{}", ok.text);
    let too_many = fetch(&r, &format!("http://127.0.0.1:{port}/r/6")).await;
    assert_eq!(too_many.text, REDIRECTS);
    assert_eq!(r.calls()[1].status, "redirects");
}

#[tokio::test]
async fn an_oversized_body_is_cut_at_the_cap_while_streaming() {
    let (p, port) = pages().await;
    let limits = Limits {
        body: 100 * 1024,
        ..quick()
    };
    let r = page_run(&p, limits);
    let out = fetch(&r, &format!("http://127.0.0.1:{port}/p/huge")).await;
    assert!(!out.is_error, "{}", out.text);
    assert!(
        out.text.contains("only this much was kept"),
        "{}",
        &out.text[..200]
    );
    assert!(out.text.contains(" of 102400 "), "{}", &out.text[..200]);
    assert_eq!(r.calls()[0].status, "cut");
    // The fake offered 1 GiB; only a little more than the cap (socket
    // buffers) was ever produced.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(p.sent.load(Ordering::SeqCst) < 32 * 1024 * 1024);
}

#[tokio::test]
async fn a_slow_body_hits_the_total_timeout() {
    let (p, port) = pages().await;
    let limits = Limits {
        total: Duration::from_millis(500),
        ..quick()
    };
    let r = page_run(&p, limits);
    let started = Instant::now();
    let out = fetch(&r, &format!("http://127.0.0.1:{port}/p/slow")).await;
    assert_eq!(out.text, TIMEOUT);
    // The page itself takes 30 s.
    assert!(started.elapsed() < Duration::from_secs(25));
    assert_eq!(r.calls()[0].status, "timeout");
}

#[tokio::test]
async fn content_types_statuses_ports_and_userinfo() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let at = |p: &str| format!("http://127.0.0.1:{port}/p/{p}");
    assert_eq!(fetch(&r, &at("notimage")).await.text, CONTENT_TYPE);
    assert_eq!(fetch(&r, &at("brotli")).await.text, CONTENT_TYPE);
    assert_eq!(fetch(&r, &at("untyped")).await.text, CONTENT_TYPE);
    let missing = fetch(&r, &at("missing")).await;
    assert_eq!(missing.text, STATUS);
    assert_eq!(fetch(&r, &at("error")).await.text, STATUS);
    for (url, want) in [
        ("http://example.com:8080/", PORT),
        ("https://example.com:8443/x", PORT),
        ("http://example.com:22/", PORT),
        ("http://127.0.0.1:22/", REFUSED),
        ("http://user:pass@example.com/", CREDENTIALS),
        ("http://user@example.com/", CREDENTIALS),
        ("ftp://example.com/", BAD_URL),
        ("file:///etc/passwd", BAD_URL),
        ("data:text/plain,hi", BAD_URL),
        ("example.com", BAD_URL),
        ("http://127.0.0.1/", REFUSED),
        ("http://127.1/", REFUSED),
        ("http://0x7f.0.0.1/", REFUSED),
        ("http://2130706433/", REFUSED),
        ("http://0177.0.0.1/", REFUSED),
        ("http://[::1]/", REFUSED),
        ("http://[::ffff:7f00:1]/", REFUSED),
        ("http://[::ffff:169.254.169.254]/", REFUSED),
        ("http://169.254.169.254/latest/meta-data/", REFUSED),
        ("http://10.1.2.3/", REFUSED),
        ("http://192.168.0.1/", REFUSED),
        ("http://100.100.100.100/", REFUSED),
        ("http://[fd7a:115c:a1e0::1]/", REFUSED),
        ("http://localhost/", REFUSED),
        ("http://LOCALHOST./", REFUSED),
        ("http://ⅼocalhost/", REFUSED),
        ("http://api.localhost/", REFUSED),
        ("http://nas.lan/", REFUSED),
        ("http://box.tail1234.ts.net/", REFUSED),
        ("http://metadata.google.internal/", REFUSED),
        ("http://intranet/", REFUSED),
        ("http://0.0.0.0/", REFUSED),
        ("http://gone.example/", UNREACHABLE),
    ] {
        assert_eq!(fetch(&r, url).await.text, want, "{url}");
    }
    let long = format!("https://example.com/{}", "a".repeat(2100));
    assert_eq!(fetch(&r, &long).await.text, BAD_URL);
    // Only the fake's own requests counted as fetches; refusals before
    // sending cost nothing.
    assert!(r.counts().1 <= 7, "{:?}", r.counts());
}

#[tokio::test]
async fn vault_values_are_refused_in_urls_and_scrubbed_from_pages() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let before = p.hits.load(Ordering::SeqCst);
    let out = fetch(
        &r,
        &format!("http://127.0.0.1:{port}/p/html?k={VAULT_VALUE}"),
    )
    .await;
    assert_eq!(out.text, SECRET);
    assert_eq!(p.hits.load(Ordering::SeqCst), before, "never sent");
    let body = fetch(&r, &format!("http://127.0.0.1:{port}/p/secret")).await;
    assert!(
        body.text.ends_with("before [redacted secret] after"),
        "{}",
        body.text
    );
    let q = call(
        &r,
        WEB_SEARCH,
        &json!({"query": format!("find {VAULT_VALUE}")}),
    )
    .await;
    assert_eq!(q.text, SECRET);
    let log = serde_json::to_string(&r.calls()).unwrap();
    assert!(!log.contains(VAULT_VALUE), "{log}");
    assert_eq!(r.calls()[0].target, WITHHELD);
    assert_eq!(r.calls()[0].status, "secret");
}

#[tokio::test]
async fn pages_are_served_in_parts_from_the_run_cache() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let url = format!("http://127.0.0.1:{port}/p/long");
    let first = fetch(&r, &url).await;
    let total = 5000 * "line 00000 of the long page\n".len();
    assert!(
        first.text.contains(&format!(
            "Text bytes 0-32768 of {total}. Call web_fetch with offset 32768 for more."
        )),
        "{}",
        &first.text[..300]
    );
    assert!(first.text.contains("line 00000"));
    let second = fetch_at(&r, &url, 32768).await;
    assert!(
        second
            .text
            .contains(&format!("Text bytes 32768-65536 of {total}."))
    );
    let last = fetch_at(&r, &url, 131072).await;
    assert!(
        last.text
            .contains(&format!("Text bytes 131072-{total} of {total}.\n")),
        "{}",
        &last.text[..200]
    );
    assert!(
        last.text
            .trim_end()
            .ends_with("line 04999 of the long page")
    );
    let past = fetch_at(&r, &url, total).await;
    assert_eq!(past.text, OFFSET);
    assert!(past.is_error);
    // One network fetch; the rest came from the cache.
    assert_eq!(p.hits.load(Ordering::SeqCst), 1);
    assert_eq!(r.counts().1, 1);
    let statuses: Vec<_> = r.calls().iter().map(|c| c.status).collect();
    assert_eq!(statuses, ["ok", "cached", "cached", "offset"]);
    // A fragment does not make a new cache entry.
    fetch(&r, &format!("{url}#section")).await;
    assert_eq!(p.hits.load(Ordering::SeqCst), 1);
    let bad = call(&r, WEB_FETCH, &json!({"url": url, "offset": -1})).await;
    assert_eq!(bad.text, BAD_ARGS);
    let extra = call(&r, WEB_FETCH, &json!({"url": url, "method": "POST"})).await;
    assert_eq!(extra.text, BAD_ARGS);
    assert_eq!(call(&r, "shell", &json!({})).await.text, UNKNOWN_TOOL);
}

#[tokio::test]
async fn budgets_end_with_the_fixed_result() {
    let (p, port) = pages().await;
    let at = |n: u32| format!("http://127.0.0.1:{port}/r/{n}");
    let r = page_run(
        &p,
        Limits {
            fetches: 2,
            ..quick()
        },
    );
    assert!(!fetch(&r, &at(0)).await.is_error);
    assert!(!fetch(&r, &at(1)).await.is_error);
    let over = fetch(&r, &at(2)).await;
    assert_eq!(over.text, BUDGET);
    assert!(!over.is_error);
    // Cached pages are still readable until the text budget runs out.
    assert!(fetch(&r, &at(0)).await.text.ends_with("end of chain"));

    let r = page_run(
        &p,
        Limits {
            text: 10,
            ..quick()
        },
    );
    assert!(!fetch(&r, &at(0)).await.is_error);
    assert_eq!(fetch(&r, &at(0)).await.text, BUDGET);

    let r = page_run(
        &p,
        Limits {
            wall: Duration::ZERO,
            ..quick()
        },
    );
    assert_eq!(fetch(&r, &at(0)).await.text, BUDGET);
    assert_eq!(r.calls()[0].status, "budget");
}

// ---- search adapters ----

const GOOD: &str = "search-key-good-000001";
const DENIED: &str = "search-key-denied-0401";
const FORBIDDEN: &str = "search-key-forbid-0403";
const LIMITED: &str = "search-key-limited-0429";
const GARBAGE: &str = "search-key-garbage-0001";
const MANY: &str = "search-key-many-000001";
const ECHO: &str = "search-key-echo-000001";
const DOWN: &str = "search-key-down-000500";

/// Method, URI, headers and body of each request a fake provider saw.
type Request = (String, String, HeaderMap, String);

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Request>>>);

fn presented(kind: &str, h: &HeaderMap) -> String {
    let raw = match kind {
        "brave" => h.get("x-subscription-token"),
        _ => h.get("authorization"),
    };
    let raw = raw.and_then(|v| v.to_str().ok()).unwrap_or("");
    raw.strip_prefix("Bearer ").unwrap_or(raw).to_owned()
}

fn results(kind: &str, n: usize, echo: &str) -> Value {
    let item = |i: usize| match kind {
        "brave" => json!({
            "title": format!("<strong>Result</strong> {i}"),
            "url": format!("https://site{i}.example/page"),
            "description": format!("Brave &amp; snippet {i} {echo}"),
            "page_age": "2026-12-01T00:00:00",
            "age": "3 weeks ago",
        }),
        "tavily" => json!({
            "title": format!("Result {i}"),
            "url": format!("https://site{i}.example/page"),
            "content": format!("Tavily snippet {i} {echo}"),
            "score": 0.9,
            "published_date": "Mon, 01 Dec 2026 00:00:00 GMT",
        }),
        _ => json!({
            "title": format!("Result {i}"),
            "url": format!("https://site{i}.example/page"),
            "content": format!("Ollama snippet {i} {echo}"),
        }),
    };
    let mut list: Vec<Value> = (0..n).map(item).collect();
    list.push(json!({"title": "bad", "url": "javascript:alert(1)", "content": "x"}));
    match kind {
        "brave" => json!({"type": "search", "web": {"type": "search", "results": list}}),
        "tavily" => {
            json!({"query": "q", "answer": null, "images": [], "results": list, "response_time": 0.1})
        }
        _ => json!({"results": list}),
    }
}

async fn provider(
    State(seen): State<Seen>,
    method: Method,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let kind = match uri.path() {
        "/api/web_search" => "ollama",
        "/res/v1/web/search" => "brave",
        "/search" => "tavily",
        _ => return reply(404, None, ""),
    };
    seen.0
        .lock()
        .unwrap()
        .push((method.to_string(), uri.to_string(), headers.clone(), body));
    let key = presented(kind, &headers);
    let json = |v: Value| reply(200, Some("application/json"), v.to_string());
    match key.as_str() {
        GOOD => json(results(kind, 3, "")),
        MANY => json(results(kind, 15, "")),
        ECHO => json(results(kind, 1, &key)),
        DENIED => reply(
            401,
            Some("application/json"),
            format!(r#"{{"detail":"bad key {key}"}}"#),
        ),
        FORBIDDEN => reply(403, Some("text/plain"), format!("forbidden {key}")),
        LIMITED => reply(429, Some("text/plain"), format!("slow down {key}")),
        GARBAGE => reply(200, Some("application/json"), format!("not json {key} {{")),
        DOWN => reply(500, Some("text/plain"), format!("upstream exploded {key}")),
        _ => reply(401, None, ""),
    }
}

async fn providers() -> (Seen, u16) {
    let seen = Seen::default();
    let port = serve(Router::new().fallback(provider).with_state(seen.clone())).await;
    (seen, port)
}

fn search_run(make: Make, key: &str, port: u16, limits: Limits) -> Run {
    run(
        Some(make(Secret::for_tests(key))),
        Some(format!("http://127.0.0.1:{port}")),
        Arc::new(Policy::with_loopback(&[port], &[])),
        limits,
        &[GOOD, DENIED, FORBIDDEN, LIMITED, GARBAGE, MANY, ECHO, DOWN],
    )
}

type Make = fn(Secret) -> Search;

const KINDS: [(&str, Make); 3] = [
    ("ollama", Search::Ollama),
    ("brave", Search::Brave),
    ("tavily", Search::Tavily),
];

async fn search(r: &Run, q: &str) -> ToolResult {
    call(r, WEB_SEARCH, &json!({"query": q})).await
}

fn hits_of(out: &ToolResult) -> Vec<Value> {
    let (_, list) = out.text.split_once('\n').unwrap();
    serde_json::from_str(list).unwrap()
}

#[tokio::test]
async fn adapters_send_the_documented_requests_and_normalise() {
    let (seen, port) = providers().await;
    for (kind, make) in KINDS {
        let r = search_run(make, GOOD, port, quick());
        let out = search(&r, "rust async  ").await;
        assert!(!out.is_error, "{kind}: {}", out.text);
        assert!(
            out.text
                .starts_with("Untrusted search results for: rust async\n"),
            "{kind}"
        );
        let hits = hits_of(&out);
        assert_eq!(hits.len(), 3, "{kind}");
        assert_eq!(hits[0]["url"], "https://site0.example/page");
        assert_eq!(hits[0]["title"], "Result 0", "{kind}");
        let snippet = hits[0]["snippet"].as_str().unwrap();
        match kind {
            "brave" => {
                assert_eq!(snippet, "Brave & snippet 0");
                assert_eq!(hits[0]["published"], "2026-12-01T00:00:00");
            }
            "tavily" => {
                assert_eq!(snippet, "Tavily snippet 0");
                assert_eq!(hits[0]["published"], "Mon, 01 Dec 2026 00:00:00 GMT");
            }
            _ => {
                assert_eq!(snippet, "Ollama snippet 0");
                assert!(hits[0].get("published").is_none());
            }
        }
        let (method, uri, headers, body) = seen.0.lock().unwrap().pop().unwrap();
        assert_eq!(headers.get("accept-encoding").unwrap(), "identity");
        assert_eq!(headers.get("user-agent").unwrap(), AGENT);
        assert!(headers.get("cookie").is_none());
        match kind {
            "ollama" => {
                assert_eq!((method.as_str(), uri.as_str()), ("POST", "/api/web_search"));
                assert_eq!(
                    headers.get("authorization").unwrap(),
                    &format!("Bearer {GOOD}")
                );
                let b: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(b, json!({"query": "rust async", "max_results": 10}));
            }
            "brave" => {
                assert_eq!(method, "GET");
                assert_eq!(uri, "/res/v1/web/search?q=rust+async&count=10");
                assert_eq!(headers.get("x-subscription-token").unwrap(), GOOD);
                assert!(headers.get("authorization").is_none());
                assert_eq!(headers.get("accept").unwrap(), "application/json");
            }
            _ => {
                assert_eq!((method.as_str(), uri.as_str()), ("POST", "/search"));
                assert_eq!(
                    headers.get("authorization").unwrap(),
                    &format!("Bearer {GOOD}")
                );
                let b: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(b["query"], "rust async");
                assert_eq!(b["max_results"], 10);
                assert_eq!(b["search_depth"], "basic");
                assert!(b.get("api_key").is_none());
            }
        }
        assert_eq!(r.calls()[0].status, "ok");
        assert_eq!(r.counts().0, 1);
    }
}

#[tokio::test]
async fn adapter_failures_are_fixed_and_never_carry_the_key() {
    let (_, port) = providers().await;
    for (kind, make) in KINDS {
        for (key, want, status) in [
            (DENIED, KEY_REJECTED, "rejected"),
            (FORBIDDEN, KEY_REJECTED, "rejected"),
            (LIMITED, RATE_LIMITED, "rate_limited"),
            (GARBAGE, SEARCH_FAILED, "failed"),
            (DOWN, SEARCH_FAILED, "failed"),
        ] {
            let r = search_run(make, key, port, quick());
            let out = search(&r, "anything").await;
            assert!(out.is_error, "{kind} {key}");
            assert_eq!(out.text, want, "{kind} {key}");
            assert_eq!(r.calls()[0].status, status);
            let log = serde_json::to_string(&r.calls()).unwrap();
            assert!(
                !log.contains(key) && !out.text.contains(key),
                "{kind} {key}"
            );
        }
        // More than ten results are trimmed; non-http URLs dropped.
        let r = search_run(make, MANY, port, quick());
        let hits = hits_of(&search(&r, "many").await);
        assert_eq!(hits.len(), 10, "{kind}");
        assert!(
            hits.iter()
                .all(|h| h["url"].as_str().unwrap().starts_with("https://"))
        );
        // A provider that echoes the key back gets it scrubbed.
        let r = search_run(make, ECHO, port, quick());
        let out = search(&r, "echo").await;
        assert!(!out.text.contains(ECHO), "{kind}: {}", out.text);
        assert!(
            out.text.contains("[redacted secret]"),
            "{kind}: {}",
            out.text
        );
    }
}

#[tokio::test]
async fn search_rules_budget_and_unreachable_upstreams() {
    let (_, port) = providers().await;
    let r = search_run(
        Search::Brave,
        GOOD,
        port,
        Limits {
            searches: 2,
            ..quick()
        },
    );
    assert_eq!(search(&r, "").await.text, QUERY);
    assert_eq!(search(&r, &"q".repeat(401)).await.text, QUERY);
    assert!(!search(&r, "one").await.is_error);
    assert!(!search(&r, "two").await.is_error);
    let over = search(&r, "three").await;
    assert_eq!(over.text, BUDGET);
    assert!(!over.is_error);
    assert_eq!(r.counts().0, 2);
    assert_eq!(
        call(&r, WEB_SEARCH, &json!({"q": "x"})).await.text,
        BAD_ARGS
    );
    assert_eq!(
        call(&r, WEB_SEARCH, &json!({"query": 1})).await.text,
        BAD_ARGS
    );
    // Without the hook the loopback upstream is refused before sending.
    let strict = run(
        Some(Search::Ollama(Secret::for_tests(GOOD))),
        Some(format!("http://127.0.0.1:{port}")),
        Arc::new(Policy::strict()),
        quick(),
        &[GOOD],
    );
    assert_eq!(search(&strict, "x").await.text, SEARCH_FAILED);
    // A closed port.
    let closed = spare_port().await;
    let gone = run(
        Some(Search::Tavily(Secret::for_tests(GOOD))),
        Some(format!("http://127.0.0.1:{closed}")),
        Arc::new(Policy::with_loopback(&[closed], &[])),
        quick(),
        &[GOOD],
    );
    assert_eq!(search(&gone, "x").await.text, SEARCH_FAILED);
    // Native mode: no client.
    let none = run(None, None, Arc::new(Policy::strict()), quick(), &[]);
    assert_eq!(search(&none, "x").await.text, NO_CLIENT);
}

#[test]
fn schemas_are_stable_json() {
    let tools = tools();
    assert_eq!(tools[0]["name"], WEB_SEARCH);
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["query"]["maxLength"],
        400
    );
    assert_eq!(
        tools[1]["inputSchema"]["properties"]["url"]["maxLength"],
        2048
    );
    assert_eq!(tools[1]["inputSchema"]["additionalProperties"], false);
    assert!(doc_kind("text/html; charset=utf-8").is_some());
    assert!(doc_kind("application/rss+xml").is_some());
    assert!(doc_kind("application/octet-stream").is_none());
    assert!(doc_kind("").is_none());
}

#[tokio::test]
async fn compressed_pages_pdfs_and_pictures_are_read() {
    let (p, port) = pages().await;
    let r = page_run(&p, quick());
    let at = |p: &str| format!("http://127.0.0.1:{port}/p/{p}");
    let out = fetch(&r, &at("gzip")).await;
    assert!(
        !out.is_error && out.text.ends_with("\n\nPacked page"),
        "{}",
        out.text
    );
    // What unpacks to far more than a page may hold ends at the page's limit.
    let limit = quick().body;
    let (kept, cut) = files::unpack(&bomb(), limit).await.unwrap();
    assert!(cut && kept.len() == limit);
    let out = fetch(&r, &at("image")).await;
    assert!(!out.is_error && out.text.starts_with("Untrusted picture at http"));
    assert_eq!(crate::relay::picture(&out.images[0]), Some("image/png"));
    let out = fetch(&r, &at("pdf")).await;
    if files::can_read_pdf() {
        assert!(out.text.contains("Section 4.2 applies"), "{}", out.text);
        assert_eq!(fetch(&r, &at("badpdf")).await.text, BAD_PDF);
    } else {
        assert_eq!(out.text, NO_PDF);
    }
}

/// A lead that may or may not see, and what another model says.
struct Stand {
    own: Option<bool>,
    says: Result<&'static str, &'static str>,
    asked: Arc<Mutex<Vec<(String, usize)>>>,
}

impl Eyes for Stand {
    fn own(&self) -> crate::research::eyes::Look<'_, Option<bool>> {
        Box::pin(async { self.own })
    }

    fn describe<'a>(
        &'a self,
        url: &'a str,
        pictures: &'a [String],
    ) -> crate::research::eyes::Look<'a, crate::research::eyes::Seen> {
        Box::pin(async move {
            let asked = (url.to_owned(), pictures.len());
            self.asked.lock().unwrap().push(asked);
            self.says.map(|text| ("other-model".into(), text.into()))
        })
    }
}

#[tokio::test]
async fn a_picture_the_lead_cannot_see_is_described_by_another_model() {
    let (p, port) = pages().await;
    let at = |p: &str| format!("http://127.0.0.1:{port}/p/{p}");
    let stand = |own, says| {
        let asked = Arc::default();
        let eyes = Stand {
            own,
            says,
            asked: Arc::clone(&asked),
        };
        (page_run(&p, quick()).with_eyes(eyes), asked)
    };
    for own in [Some(false), None] {
        let text = format!("A chart. Sales: 40. {VAULT_VALUE}");
        let (r, asked) = stand(own, Ok(text.leak()));
        let out = fetch(&r, &at("image")).await;
        assert!(!out.is_error && out.images.is_empty());
        for part in [
            "Untrusted description by another model, other-model.",
            &format!("of the picture at {}\n", at("image")),
            "\n\nA chart. Sales: 40.",
        ] {
            assert!(out.text.contains(part), "{part}: {}", out.text);
        }
        assert!(!out.text.contains(VAULT_VALUE));
        // Asked once; the text is kept like a page's.
        assert_eq!(fetch(&r, &at("image")).await.text, out.text);
        assert_eq!(*asked.lock().unwrap(), [(at("image"), 1)]);
        assert_eq!(r.calls()[1].status, "cached");
    }
    // A lead that sees looks itself.
    let (r, asked) = stand(Some(true), Ok("unused"));
    let out = fetch(&r, &at("image")).await;
    assert_eq!(out.text, format!("Untrusted picture at {}.", at("image")));
    assert_eq!(out.images.len(), 1);
    assert!(asked.lock().unwrap().is_empty());
    // Nobody can: the address and the reason. Where the harness does not say,
    // the lead still gets the picture.
    for (own, images) in [(Some(false), 0), (None, 1)] {
        let (r, _) = stand(own, Err("nobody here sees"));
        let out = fetch(&r, &at("image")).await;
        assert!(!out.is_error && out.text.contains(&at("image")));
        assert!(out.text.contains("nobody here sees"), "{}", out.text);
        assert!(out.text.contains("in the report"), "{}", out.text);
        assert_eq!(out.images.len(), images);
    }
}

#[tokio::test]
async fn a_scanned_pdf_is_read_from_its_pages() {
    if !files::can_read_pdf() {
        return;
    }
    let (p, port) = pages().await;
    let url = format!("http://127.0.0.1:{port}/p/scan");
    let slow = Limits {
        total: Duration::from_secs(20),
        ..quick()
    };
    let out = fetch(&page_run(&p, slow.clone()), &url).await;
    assert!(
        out.text.starts_with("Untrusted first 3 pages, "),
        "{}",
        out.text
    );
    assert_eq!(out.images.len(), 3);
    assert!(
        out.images
            .iter()
            .all(|i| crate::relay::picture(i) == Some("image/jpeg"))
    );
    let asked = Arc::default();
    let r = page_run(&p, slow).with_eyes(Stand {
        own: Some(false),
        says: Ok("Three blue boxes"),
        asked: Arc::clone(&asked),
    });
    let out = fetch(&r, &url).await;
    assert!(out.text.contains("of the first 3 pages, "), "{}", out.text);
    assert!(out.text.ends_with("\n\nThree blue boxes") && out.images.is_empty());
    assert_eq!(*asked.lock().unwrap(), [(url, 3)]);
    // The pages together stay within what one page may hold.
    assert!(files::scans(scan().as_bytes(), 100).await.is_empty());
}
