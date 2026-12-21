//! The egress proxy on a unix socket in a temp dir, against loopback fakes
//! admitted by the test hook. Nothing here leaves 127.0.0.1.
use super::*;
use tokio::net::{TcpListener, UnixStream};

struct Setup {
    egress: Arc<Egress>,
    path: PathBuf,
    echo: u16,
    _dir: tempfile::TempDir,
}

/// A TCP echo server: copies bytes back until EOF.
async fn echo_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = l.accept().await else { return };
            tokio::spawn(async move {
                let (mut r, mut w) = s.into_split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
                let _ = w.shutdown().await;
            });
        }
    });
    port
}

/// `daemon` is listed in the hook but is the daemon's port, so it must be
/// refused anyway.
async fn setup(limits: Limits, extra: &[u16], daemon: u16) -> Setup {
    let echo = echo_server().await;
    let mut ports = vec![echo, daemon];
    ports.extend_from_slice(extra);
    let policy = Policy::with_loopback(&ports, &[daemon]).with_lookup(|name| match name {
        "rebind.example" => Ok(vec!["127.0.0.1".parse().unwrap()]),
        "private.example" => Ok(vec![
            "1.1.1.1".parse().unwrap(),
            "10.0.0.1".parse().unwrap(),
        ]),
        _ => Err(io::Error::other("no such name")),
    });
    let egress = Arc::new(Egress::new(Arc::new(policy), limits));
    let dir = tempfile::tempdir().unwrap();
    let path = socket_path(dir.path());
    let listener = bind(&path).unwrap();
    tokio::spawn(egress.clone().serve(listener));
    Setup {
        egress,
        path,
        echo,
        _dir: dir,
    }
}

fn basic(token: &str) -> String {
    format!(
        "Proxy-Authorization: Basic {}\r\n",
        base64::engine::general_purpose::STANDARD.encode(format!("sf:{token}"))
    )
}

/// Send a head and read the response head (byte by byte, so tunnel bytes
/// stay in the stream). Returns the status code.
async fn ask(path: &Path, head: &str) -> (UnixStream, u16, String) {
    let mut s = UnixStream::connect(path).await.unwrap();
    s.write_all(head.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let mut byte = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        match tokio::time::timeout(Duration::from_secs(5), s.read(&mut byte)).await {
            Ok(Ok(1)) => got.push(byte[0]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&got).into_owned();
    let code = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (s, code, text)
}

async fn connect(path: &Path, target: &str, auth: &str) -> (UnixStream, u16) {
    let (s, code, _) = ask(
        path,
        &format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth}\r\n"),
    )
    .await;
    (s, code)
}

async fn body_of(mut s: UnixStream) -> String {
    let mut rest = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut rest)).await;
    rest
}

/// The stream is closed by the proxy within a few seconds.
async fn closed(s: &mut UnixStream) -> bool {
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, s.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => return true,
            Ok(Ok(_)) => continue,
            Err(_) => return false,
        }
    }
}

async fn spare_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

#[tokio::test]
async fn tokens_are_required_and_checked() {
    let daemon = spare_port().await;
    let t = setup(Limits::default(), &[], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    assert!(
        t.egress
            .lease("someone@example.com", Duration::from_secs(60))
            .is_none()
    );
    let target = format!("127.0.0.1:{}", t.echo);
    let (other, _) = mint().unwrap();
    for auth in [
        String::new(),
        basic(&other),
        basic("sfe_short"),
        format!("Proxy-Authorization: Bearer {}\r\n", *other),
        format!("Proxy-Authorization: Digest {}\r\n", lease.token()),
        format!("{}{}", basic(lease.token()), basic(lease.token())),
        format!("Authorization: Bearer {}\r\n", lease.token()),
    ] {
        let (s, code) = connect(&t.path, &target, &auth).await;
        assert_eq!(code, 407, "{auth:?}");
        assert!(body_of(s).await.ends_with(BAD_TOKEN));
    }
    // Basic with the token as user or password, or Bearer, all work.
    for auth in [
        basic(lease.token()),
        format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64::engine::general_purpose::STANDARD.encode(format!("{}:", lease.token()))
        ),
        format!("Proxy-Authorization: Bearer {}\r\n", lease.token()),
    ] {
        let (_, code) = connect(&t.path, &target, &auth).await;
        assert_eq!(code, 200, "{auth:?}");
    }
    // A refused destination still needs a token first.
    let (_, code) = connect(&t.path, "10.0.0.1:443", "").await;
    assert_eq!(code, 407);
    // Expired and revoked leases.
    let short = t.egress.lease(LOCAL, Duration::from_millis(50)).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        connect(&t.path, &target, &basic(short.token())).await.1,
        407
    );
    let token = lease.token().to_owned();
    drop(lease);
    assert_eq!(connect(&t.path, &target, &basic(&token)).await.1, 407);
}

#[tokio::test]
async fn private_destinations_and_other_ports_are_refused() {
    let daemon = spare_port().await;
    let t = setup(Limits::default(), &[], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let auth = basic(lease.token());
    for target in [
        "127.0.0.1:443".to_owned(),
        format!("127.0.0.1:{daemon}"),
        "127.0.0.1:39170".to_owned(),
        "127.0.0.2:443".to_owned(),
        "10.0.0.1:443".to_owned(),
        "192.168.1.1:443".to_owned(),
        "172.16.0.1:443".to_owned(),
        "100.64.0.1:443".to_owned(),
        "100.100.100.100:443".to_owned(),
        "169.254.169.254:443".to_owned(),
        "0.0.0.0:443".to_owned(),
        "[::1]:443".to_owned(),
        "[::ffff:127.0.0.1]:443".to_owned(),
        format!("[::ffff:127.0.0.1]:{}", t.echo),
        "[fd7a:115c:a1e0::1]:443".to_owned(),
        "[fe80::1]:443".to_owned(),
        "box.tail1234.ts.net:443".to_owned(),
        "localhost:443".to_owned(),
        "LOCALHOST.:443".to_owned(),
        "api.localhost:443".to_owned(),
        "printer.local:443".to_owned(),
        "metadata.google.internal:443".to_owned(),
        "intranet:443".to_owned(),
        "127.1:443".to_owned(),
        "0x7f.0.0.1:443".to_owned(),
        "2130706433:443".to_owned(),
        "ⅼocalhost:443".to_owned(),
        "rebind.example:443".to_owned(),
        "private.example:443".to_owned(),
        "example.com:22".to_owned(),
        "example.com:80".to_owned(),
        "example.com:8443".to_owned(),
    ] {
        let (s, code) = connect(&t.path, &target, &auth).await;
        assert_eq!(code, 403, "{target}");
        assert!(body_of(s).await.ends_with(REFUSED), "{target}");
    }
    for (head, want) in [
        ("GET http://10.0.0.1/ HTTP/1.1\r\n", 403),
        (
            "GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\n",
            403,
        ),
        ("GET http://localhost/ HTTP/1.1\r\n", 403),
        ("GET http://example.com:8080/ HTTP/1.1\r\n", 403),
        ("GET http://example.com:443/ HTTP/1.1\r\n", 403),
        ("GET https://example.com/ HTTP/1.1\r\n", 405),
        ("POST http://example.com/ HTTP/1.1\r\n", 405),
        ("DELETE http://example.com/ HTTP/1.1\r\n", 405),
        ("GET / HTTP/1.1\r\n", 405),
        ("GET http://user:pw@example.com/ HTTP/1.1\r\n", 400),
        ("CONNECT ::1:443 HTTP/1.1\r\n", 400),
        ("CONNECT example.com HTTP/1.1\r\n", 400),
        ("CONNECT example.com:99999 HTTP/1.1\r\n", 400),
        ("CONNECT example.com:443 HTTP/2\r\n", 400),
        ("CONNECT  example.com:443 HTTP/1.1\r\n", 400),
    ] {
        let (_, code, _) = ask(&t.path, &format!("{head}{auth}\r\n")).await;
        assert_eq!(code, want, "{head:?}");
    }
    // Unresolvable names are unreachable, not refused.
    assert_eq!(connect(&t.path, "gone.example:443", &auth).await.1, 502);
    // A hooked port with nothing listening.
    let dead = spare_port().await;
    let t2 = setup(Limits::default(), &[dead], daemon).await;
    let l2 = t2.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    assert_eq!(
        connect(&t2.path, &format!("127.0.0.1:{dead}"), &basic(l2.token()))
            .await
            .1,
        502
    );
    // Without the hook the echo server is just loopback.
    let strict = Arc::new(Egress::new(Arc::new(Policy::strict()), Limits::default()));
    let dir = tempfile::tempdir().unwrap();
    let path = socket_path(dir.path());
    tokio::spawn(strict.clone().serve(bind(&path).unwrap()));
    let l3 = strict.lease(LOCAL, Duration::from_secs(60)).unwrap();
    assert_eq!(
        connect(&path, &format!("127.0.0.1:{}", t.echo), &basic(l3.token()))
            .await
            .1,
        403
    );
    assert!(lease.audit().is_empty() && l3.audit().is_empty());
}

#[tokio::test]
async fn an_allowed_tunnel_carries_bytes_both_ways_and_is_audited() {
    let daemon = spare_port().await;
    let t = setup(Limits::default(), &[], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let target = format!("127.0.0.1:{}", t.echo);
    // Bytes sent right behind the head are forwarded too.
    let (mut s, code, _) = ask(
        &t.path,
        &format!("CONNECT {target} HTTP/1.1\r\n{}\r\n", basic(lease.token())),
    )
    .await;
    assert_eq!(code, 200);
    s.write_all(b"hello through the tunnel").await.unwrap();
    let mut buf = [0u8; 24];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"hello through the tunnel");
    s.shutdown().await.unwrap();
    assert!(closed(&mut s).await);
    let audit = lease.audit();
    assert_eq!(
        audit,
        vec![Hit {
            host: "127.0.0.1".into(),
            port: t.echo,
            bytes: 48
        }]
    );
    assert_eq!(lease.bytes(), 48);
    let json = serde_json::to_value(&audit).unwrap();
    let keys: Vec<&String> = json[0].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["bytes", "host", "port"]);
}

#[tokio::test]
async fn plain_http_get_is_forwarded_in_origin_form_without_proxy_headers() {
    let daemon = spare_port().await;
    let web = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web_port = web.local_addr().unwrap().port();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(1);
    tokio::spawn(async move {
        let (mut s, _) = web.accept().await.unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if s.read(&mut byte).await.unwrap() == 0 {
                break;
            }
            head.push(byte[0]);
        }
        tx.send(String::from_utf8_lossy(&head).into_owned())
            .await
            .unwrap();
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
    });
    let t = setup(Limits::default(), &[web_port], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let (s, code, _) = ask(
        &t.path,
        &format!(
            "GET http://127.0.0.1:{web_port}/page?x=1 HTTP/1.1\r\nHost: evil.example\r\n\
             Proxy-Connection: keep-alive\r\nAccept: text/html\r\n{}\r\n",
            basic(lease.token())
        ),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(body_of(s).await, "ok");
    let head = rx.recv().await.unwrap();
    assert!(head.starts_with("GET /page?x=1 HTTP/1.1\r\n"), "{head}");
    assert!(
        head.contains(&format!("Host: 127.0.0.1:{web_port}\r\n")),
        "{head}"
    );
    assert!(head.contains("accept: text/html\r\n"), "{head}");
    assert!(head.contains("Connection: close\r\n"), "{head}");
    let lower = head.to_ascii_lowercase();
    assert!(
        !lower.contains("proxy-") && !lower.contains("evil.example"),
        "{head}"
    );
    assert!(!head.contains(lease.token()));
    let audit = lease.audit();
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].host.as_str(), audit[0].port),
        ("127.0.0.1", web_port)
    );
    assert!(audit[0].bytes > 0);
}

#[tokio::test]
async fn at_most_eight_tunnels_per_lease() {
    let daemon = spare_port().await;
    let t = setup(Limits::default(), &[], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let auth = basic(lease.token());
    let target = format!("127.0.0.1:{}", t.echo);
    let mut open = Vec::new();
    for _ in 0..8 {
        let (s, code) = connect(&t.path, &target, &auth).await;
        assert_eq!(code, 200);
        open.push(s);
    }
    let (s, code) = connect(&t.path, &target, &auth).await;
    assert_eq!(code, 429);
    assert!(body_of(s).await.ends_with(OVER));
    // Another lease has its own slots.
    let other = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    assert_eq!(
        connect(&t.path, &target, &basic(other.token())).await.1,
        200
    );
    // Closing one frees its slot.
    let mut first = open.remove(0);
    first.shutdown().await.unwrap();
    assert!(closed(&mut first).await);
    let mut code = 0;
    for _ in 0..50 {
        let (s, c) = connect(&t.path, &target, &auth).await;
        code = c;
        if c == 200 {
            open.push(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(code, 200);
}

#[tokio::test]
async fn the_byte_cap_closes_tunnels_and_refuses_new_ones() {
    let daemon = spare_port().await;
    let t = setup(
        Limits {
            bytes: 1000,
            ..Limits::default()
        },
        &[],
        daemon,
    )
    .await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let auth = basic(lease.token());
    let target = format!("127.0.0.1:{}", t.echo);
    let (mut s, code) = connect(&t.path, &target, &auth).await;
    assert_eq!(code, 200);
    s.write_all(&[b'x'; 400]).await.unwrap();
    let mut buf = [0u8; 400];
    s.read_exact(&mut buf).await.unwrap();
    // 800 so far; the next 400 would pass 1000.
    let _ = s.write_all(&[b'y'; 400]).await;
    assert!(closed(&mut s).await);
    assert!(lease.bytes() <= 1000);
    assert!(lease.audit()[0].bytes <= 1000);
    let (s, code) = connect(&t.path, &target, &auth).await;
    assert_eq!(code, 429);
    assert!(body_of(s).await.ends_with(OVER));
}

#[tokio::test]
async fn dropping_the_lease_closes_its_tunnels() {
    let daemon = spare_port().await;
    let t = setup(Limits::default(), &[], daemon).await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let (mut s, code) = connect(
        &t.path,
        &format!("127.0.0.1:{}", t.echo),
        &basic(lease.token()),
    )
    .await;
    assert_eq!(code, 200);
    s.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    s.read_exact(&mut buf).await.unwrap();
    drop(lease);
    assert!(closed(&mut s).await);
}

#[tokio::test]
async fn idle_tunnels_and_silent_clients_are_closed() {
    let daemon = spare_port().await;
    let t = setup(
        Limits {
            idle: Duration::from_millis(300),
            head: Duration::from_millis(300),
            ..Limits::default()
        },
        &[],
        daemon,
    )
    .await;
    let lease = t.egress.lease(LOCAL, Duration::from_secs(60)).unwrap();
    let (mut s, code) = connect(
        &t.path,
        &format!("127.0.0.1:{}", t.echo),
        &basic(lease.token()),
    )
    .await;
    assert_eq!(code, 200);
    let started = Instant::now();
    assert!(closed(&mut s).await);
    assert!(started.elapsed() < Duration::from_secs(3));
    // A client that never finishes its head gets 400.
    let mut silent = UnixStream::connect(&t.path).await.unwrap();
    silent
        .write_all(b"CONNECT example.com:443 HTTP/1.1\r\n")
        .await
        .unwrap();
    let mut got = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), silent.read_to_string(&mut got)).await;
    assert!(got.starts_with("HTTP/1.1 400 "), "{got}");
    // An oversized head too.
    let mut big = UnixStream::connect(&t.path).await.unwrap();
    let junk = format!(
        "CONNECT example.com:443 HTTP/1.1\r\nX: {}\r\n\r\n",
        "a".repeat(9000)
    );
    let _ = big.write_all(junk.as_bytes()).await;
    let mut got = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), big.read_to_string(&mut got)).await;
    assert!(got.starts_with("HTTP/1.1 400 "), "{got}");
}

#[test]
fn the_socket_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let path = socket_path(dir.path());
        assert!(path.ends_with("research-egress.sock"));
        std::fs::write(&path, b"stale").unwrap();
        let _l = bind(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    });
}
