//! Address policy tables. No test here touches DNS or the network: names
//! go through a fake lookup.
use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap_or_else(|_| panic!("bad test address {s}"))
}

/// One address per refused class, in IPv4, IPv6 and mapped forms.
const REFUSED_V4: &[&str] = &[
    "0.0.0.0",
    "0.1.2.3",
    "10.0.0.1",
    "10.255.255.255",
    "100.64.0.1",
    "100.100.100.100",
    "100.127.255.254",
    "127.0.0.1",
    "127.1.2.3",
    "169.254.169.254",
    "169.254.0.1",
    "172.16.0.1",
    "172.31.255.255",
    "192.0.0.1",
    "192.0.0.170",
    "192.0.2.1",
    "192.88.99.1",
    "192.168.1.1",
    "198.18.0.1",
    "198.19.255.255",
    "198.51.100.7",
    "203.0.113.9",
    "224.0.0.1",
    "239.255.255.250",
    "240.0.0.1",
    "255.255.255.255",
];

const REFUSED_V6: &[&str] = &[
    "::",
    "::1",
    "::7f00:1",          // IPv4-compatible (deprecated)
    "::ffff:7f00:1",     // mapped 127.0.0.1
    "::ffff:10.0.0.1",   // mapped RFC1918
    "::ffff:100.64.0.1", // mapped CGNAT
    "::ffff:169.254.169.254",
    "::ffff:0.0.0.0",
    "64:ff9b::7f00:1",    // NAT64 of loopback
    "64:ff9b::a9fe:a9fe", // NAT64 of metadata
    "64:ff9b:1::1",       // local-use NAT64
    "2002:7f00:1::1",     // 6to4 of loopback
    "2002:a00:1::1",      // 6to4 of 10.0.0.1
    "2002:c0a8:101::1",   // 6to4 of 192.168.1.1
    "100::1",             // discard-only
    "2001::1",            // Teredo
    "2001:2::1",          // benchmarking
    "2001:10::1",         // ORCHID
    "2001:db8::1",        // documentation
    "3fff::1",            // documentation (RFC 9637)
    "fc00::1",            // ULA
    "fd00::1",            // ULA
    "fd7a:115c:a1e0::1",  // Tailscale
    "fe80::1",            // link-local
    "febf::1",            // link-local
    "fec0::1",            // site-local
    "ff02::1",            // multicast
    "ff05::1:3",          // multicast
    "5f00::1",            // SRv6 SIDs
    "4000::1",            // unassigned
];

const PUBLIC: &[&str] = &[
    "1.1.1.1",
    "8.8.8.8",
    "93.184.216.34",
    "100.63.255.255",
    "100.128.0.1",
    "172.15.255.255",
    "172.32.0.1",
    "192.0.1.1",
    "198.17.255.255",
    "198.20.0.1",
    "223.255.255.254",
    "2606:4700:4700::1111",
    "2a00:1450:4001::200e",
    "2001:4860:4860::8888",
    "::ffff:1.1.1.1",
    "64:ff9b::101:101",
    "2002:101:101::1",
];

#[test]
fn every_refused_class_is_refused_in_every_form() {
    for s in REFUSED_V4 {
        let v4: Ipv4Addr = s.parse().unwrap();
        assert!(!public(IpAddr::V4(v4)), "{s}");
        assert!(!public(IpAddr::V6(v4.to_ipv6_mapped())), "mapped {s}");
        let [a, b, c, d] = v4.octets();
        let nat64: Ipv6Addr = format!("64:ff9b::{a}.{b}.{c}.{d}").parse().unwrap();
        assert!(!public(IpAddr::V6(nat64)), "nat64 {s}");
        let six = Ipv6Addr::new(
            0x2002,
            u16::from_be_bytes([a, b]),
            u16::from_be_bytes([c, d]),
            0,
            0,
            0,
            0,
            1,
        );
        assert!(!public(IpAddr::V6(six)), "6to4 {s}");
    }
    for s in REFUSED_V6 {
        assert!(!public(ip(s)), "{s}");
    }
}

#[test]
fn public_addresses_pass_unless_they_are_ours() {
    let own = own_addresses();
    for s in PUBLIC {
        let a = ip(s);
        if own.iter().any(|o| canonical(*o) == canonical(a)) {
            continue;
        }
        assert!(public(a), "{s}");
    }
}

#[test]
fn the_hosts_own_addresses_are_refused() {
    let own = own_addresses();
    assert!(!own.is_empty(), "getifaddrs returned nothing");
    for a in &own {
        assert!(!public(*a), "{a}");
        if let IpAddr::V4(v4) = a {
            assert!(!public(IpAddr::V6(v4.to_ipv6_mapped())), "mapped {a}");
        }
    }
}

#[test]
fn literal_spellings_parse_strictly() {
    // Only what IpAddr::from_str accepts is an address.
    assert_eq!(parse_host("127.0.0.1"), Ok(Host::Ip(ip("127.0.0.1"))));
    assert_eq!(parse_host("[::1]"), Ok(Host::Ip(ip("::1"))));
    assert_eq!(
        parse_host("[::ffff:7f00:1]"),
        Ok(Host::Ip(ip("::ffff:127.0.0.1")))
    );
    // Every other numeric spelling is refused, not resolved.
    for odd in [
        "127.1",
        "127.0.1",
        "0x7f.0.0.1",
        "0x7f000001",
        "2130706433",
        "017700000001",
        "0177.0.0.1",
        "127.0.0.1.",
        "1.2.3.4.5",
        "[::1",
        "::1",
        "[fe80::1%eth0]",
        "[]",
        "",
        "127.0.0.01",
    ] {
        assert_eq!(parse_host(odd), Err(Refused::Blocked), "{odd:?}");
    }
    let p = Policy::strict();
    for lit in [
        "127.0.0.1",
        "[::1]",
        "[::ffff:7f00:1]",
        "[::ffff:127.0.0.1]",
    ] {
        let h = parse_host(lit).unwrap();
        assert!(!p.port_allowed(&h, 8080, &[443]));
        let Host::Ip(a) = h else { panic!() };
        assert!(!p.literal(a, 443), "{lit}");
    }
}

#[test]
fn hostname_rules() {
    for bad in [
        "localhost",
        "LOCALHOST",
        "localhost.",
        "foo.localhost",
        "a.b.LOCALHOST.",
        "printer.local",
        "metadata.google.internal",
        "nas.lan",
        "router.home.arpa",
        "box.tail1234.ts.net",
        "ts.net",
        "host.localdomain",
        "intranet",
        "single",
        "a..b",
        ".example.com",
        "exa mple.com",
        "exa%2fmple.com",
        "user@example.com",
        "example.com:80",
        "ⅼocalhost",
        "lоcalhost.com.", // still ASCII-only: Cyrillic о refused
        "1.2.3.4.5.6",
        "foo.123",
        "foo.0x1f",
        &format!("{}.com", "a".repeat(64)),
    ] {
        assert_eq!(name(bad), Err(Refused::Blocked), "{bad:?}");
    }
    assert_eq!(name("Example.COM.").as_deref(), Ok("example.com"));
    assert_eq!(name("xn--nxasmq6b.com").as_deref(), Ok("xn--nxasmq6b.com"));
    assert_eq!(name("a_b.example.org").as_deref(), Ok("a_b.example.org"));
    assert_eq!(
        name("localhost.example.com").as_deref(),
        Ok("localhost.example.com")
    );
}

#[test]
fn the_url_parser_maps_lookalikes_before_our_rules() {
    // IDNA maps the roman-numeral ⅼ to "l": the URL parser hands us
    // "localhost", which the name rules refuse.
    let u = reqwest::Url::parse("http://ⅼocalhost/").unwrap();
    assert_eq!(u.host_str(), Some("localhost"));
    assert!(name(u.host_str().unwrap()).is_err());
    // WHATWG IPv4 parsing turns odd spellings into the real address, which
    // the address rules then refuse.
    for odd in ["127.1", "0x7f.0.0.1", "2130706433", "0177.0.0.1"] {
        let u = reqwest::Url::parse(&format!("http://{odd}/")).unwrap();
        assert_eq!(u.host_str(), Some("127.0.0.1"), "{odd}");
        assert_eq!(
            parse_host(u.host_str().unwrap()),
            Ok(Host::Ip(ip("127.0.0.1")))
        );
    }
}

#[test]
fn the_hook_is_exact() {
    assert_eq!(
        parse_hook("127.0.0.1:8080, 127.0.0.1:9000", &[]),
        vec![8080, 9000]
    );
    for bad in [
        "localhost:8080",
        "127.0.0.2:8080",
        "[::1]:8080",
        "127.0.0.1",
        "127.0.0.1:",
        "127.0.0.1:0",
        "127.0.0.1:70000",
        "127.0.0.1:+80",
        "127.0.0.1:8080/x",
        "http://127.0.0.1:8080",
        "127.0.0.1:39170",
        "0x7f.0.0.1:8080",
    ] {
        assert!(parse_hook(bad, &[]).is_empty(), "{bad}");
    }
    // Never the daemon's own port.
    assert!(parse_hook("127.0.0.1:4555", &[4555]).is_empty());
    let p = Policy::with_loopback(&[4555, 4556], &[4555]);
    let lo = parse_host("127.0.0.1").unwrap();
    assert!(!p.hooked(&lo, 4555));
    assert!(p.hooked(&lo, 4556));
    // Only the literal 127.0.0.1: not ::1, not mapped, not 127.0.0.2.
    for other in ["[::1]", "[::ffff:127.0.0.1]", "127.0.0.2"] {
        assert!(!p.hooked(&parse_host(other).unwrap(), 4556), "{other}");
    }
    assert!(!Policy::strict().hooked(&lo, 4556));
    // Never the Serve proxy port either, even when the hook names it.
    crate::connections::set_proxy_port(4557);
    let p = Policy::with_loopback(&[4557, 4558], &[]);
    assert!(!p.hooked(&lo, 4557) && p.hooked(&lo, 4558));
}

fn fake(answers: &'static [&'static str]) -> Policy {
    Policy::strict().with_lookup(move |_| Ok(answers.iter().map(|s| ip(s)).collect()))
}

#[tokio::test]
async fn names_resolve_to_one_checked_address() {
    let p = fake(&["2606:4700:4700::1111", "1.1.1.1"]);
    assert_eq!(
        p.resolve("one.example", 443).await,
        Ok("1.1.1.1:443".parse().unwrap())
    );
    let p = fake(&["2606:4700:4700::1111"]);
    assert_eq!(
        p.resolve("six.example", 80).await,
        Ok("[2606:4700:4700::1111]:80".parse().unwrap())
    );
}

#[tokio::test]
async fn any_private_answer_refuses_the_name() {
    for answers in [
        &["1.1.1.1", "127.0.0.1"][..],
        &["127.0.0.1", "1.1.1.1"],
        &["8.8.8.8", "::1"],
        &["8.8.8.8", "::ffff:10.0.0.1"],
        &["100.101.102.103"],
        &["169.254.169.254"],
        &["fd7a:115c:a1e0::1"],
    ] {
        let a: Vec<IpAddr> = answers.iter().map(|s| ip(s)).collect();
        let p = Policy::strict().with_lookup(move |_| Ok(a.clone()));
        assert_eq!(
            p.resolve("mixed.example", 443).await,
            Err(Refused::Blocked),
            "{answers:?}"
        );
    }
    // The hook is never applied to a name that resolves to loopback.
    let p = Policy::with_loopback(&[4556], &[]).with_lookup(|_| Ok(vec![ip("127.0.0.1")]));
    assert_eq!(p.resolve("lo.example", 4556).await, Err(Refused::Blocked));
}

#[tokio::test]
async fn names_are_checked_before_lookup_and_failures_are_unresolved() {
    let p = Policy::strict().with_lookup(|n| panic!("looked up {n}"));
    for bad in ["localhost", "x.ts.net", "nas", "127.1", "2130706433"] {
        assert_eq!(p.resolve(bad, 443).await, Err(Refused::Blocked), "{bad}");
    }
    let p = Policy::strict().with_lookup(|_| Err(io::Error::other("nxdomain")));
    assert_eq!(
        p.resolve("gone.example", 443).await,
        Err(Refused::Unresolved)
    );
    let p = Policy::strict().with_lookup(|_| Ok(vec![]));
    assert_eq!(
        p.resolve("empty.example", 443).await,
        Err(Refused::Unresolved)
    );
    assert_eq!(
        Policy::strict().resolve("127.0.0.1", 443).await,
        Err(Refused::Blocked)
    );
    assert_eq!(
        Policy::strict().resolve("[::1]", 443).await,
        Err(Refused::Blocked)
    );
    assert_eq!(
        Policy::with_loopback(&[4556], &[])
            .resolve("127.0.0.1", 4556)
            .await,
        Ok("127.0.0.1:4556".parse().unwrap())
    );
}

#[tokio::test]
async fn the_reqwest_resolver_pins_one_answer_per_lookup() {
    use reqwest::dns::Resolve;
    use std::sync::atomic::{AtomicUsize, Ordering};
    // A rebinding name: public on the first lookup, loopback after.
    let n = Arc::new(AtomicUsize::new(0));
    let seen = n.clone();
    let p = Policy::strict().with_lookup(move |_| {
        Ok(vec![if seen.fetch_add(1, Ordering::SeqCst) == 0 {
            ip("1.1.1.1")
        } else {
            ip("127.0.0.1")
        }])
    });
    let r = Pinned(Arc::new(p));
    let first: Vec<SocketAddr> = r
        .resolve("flip.example".parse().unwrap())
        .await
        .unwrap()
        .collect();
    assert_eq!(first, vec!["1.1.1.1:0".parse().unwrap()]);
    let second = r.resolve("flip.example".parse().unwrap()).await;
    let err = second.err().expect("rebound answer refused");
    assert_eq!(refusal(&*err), Some(Refused::Blocked));
    assert_eq!(n.load(Ordering::SeqCst), 2);
}
