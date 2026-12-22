pub(crate) mod local;
pub(crate) mod peer;

use crate::{
    Api, App,
    connections::{self, Access},
    denied,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    http::{HeaderMap, HeaderName, HeaderValue, Method, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

// Enabling or changing the Serve login must not strand existing projects.
pub const LOCAL: &str = "local";

#[derive(Clone)]
pub struct Operator(pub String);
#[derive(Clone, Copy)]
pub struct LocalConnection(pub bool);

pub async fn permitted(app: &App, login: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM members WHERE login=$1)
                        OR EXISTS(SELECT FROM project_invitations WHERE login=$1)",
    )
    .bind(login)
    .fetch_one(&app.db)
    .await
}

/// For the small pages shown instead of the app.
const PAGE_HEADERS: [(HeaderName, &str); 3] = [
    (header::CACHE_CONTROL, "no-store"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'",
    ),
    (header::REFERRER_POLICY, "no-referrer"),
];

fn unavailable(req: &Request) -> Api<Response> {
    if req.method() != Method::GET || req.uri().path() != "/" {
        return Err(denied());
    }
    Ok((
        StatusCode::FORBIDDEN,
        PAGE_HEADERS,
        Html(include_str!("access.html")),
    )
        .into_response())
}

// Browsers set Host from the URL, so a loopback name defeats DNS rebinding and
// the Origin check below still pins requests to the exact Host the visitor used.
// The port grants nothing on top, so `ssh -L 8080:127.0.0.1:PORT` works too.
// The name alone proves nothing: `local::visit` asks for the owner's token.
fn loopback(host: &str) -> bool {
    let name = host.split_once(':').map_or(host, |(name, _)| name);
    matches!(name, "127.0.0.1" | "localhost") && port(host)
}

/// No port, or one written as browsers do.
fn port(host: &str) -> bool {
    host.split_once(':').is_none_or(|(_, p)| {
        (1..=5).contains(&p.len())
            && p.bytes().all(|b| b.is_ascii_digit())
            && p.parse::<u16>().is_ok_and(|p| p > 0)
    })
}

// Serve forwards the Host the browser sent: the bare name on 443 and
// `name:port` on any other port. Only the paired address in that exact form
// passes, so the right name on another port is refused; Origin is pinned below.
fn paired(access: &Access, forwarded: &str) -> bool {
    access.address().as_deref() == Some(forwarded)
}

/// Devices carrying this tag are the owner's own clients.
pub const OPERATOR_TAG: &str = "tag:sf-operator";
/// How long a node lookup is reused: removing the tag locks a device out within this time.
pub const NODE_TTL: Duration = Duration::from_secs(20);
const FAILED_TTL: Duration = Duration::from_secs(5);

/// An operator device's visit; its live connections check it again.
#[derive(Clone, Copy)]
pub struct OperatorDevice(pub IpAddr);

/// The one tailnet address Serve names for a visit. A list, a second header
/// or anything that is not a bare address is refused.
fn visitor_address(headers: &HeaderMap) -> Option<IpAddr> {
    let mut values = headers.get_all("x-forwarded-for").iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok()?.parse().ok(),
        _ => None,
    }
}

/// Whether `tailscale whois` names a node of the paired tailnet (`domain`,
/// such as example.ts.net) that owns `ip` and carries the operator tag.
fn operator_node(whois: &Value, ip: IpAddr, domain: &str) -> bool {
    let node = &whois["Node"];
    let tagged = node["Tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|tag| tag == OPERATOR_TAG));
    let shared = !node["Sharer"].is_null() && node["Sharer"] != 0;
    let owns = node["Addresses"].as_array().is_some_and(|all| {
        all.iter().filter_map(Value::as_str).any(|prefix| {
            prefix.split_once('/').is_some_and(|(addr, bits)| {
                addr.parse() == Ok(ip) && (bits == "32" || bits == "128")
            })
        })
    });
    let home = node["Name"]
        .as_str()
        .and_then(|name| name.strip_suffix('.'))
        .and_then(|name| name.strip_suffix(domain))
        .and_then(|label| label.strip_suffix('.'))
        .is_some_and(|label| !label.is_empty() && !label.contains('.'));
    tagged && !shared && owns && home
}

/// Each lookup's outcome and when it expires.
type Lookups = HashMap<(IpAddr, String), (bool, Instant)>;
static NODES: LazyLock<Mutex<Lookups>> = LazyLock::new(Mutex::default);
static LOOKUPS: Semaphore = Semaphore::const_new(4);

/// Who a login-less Serve visit is: the owner when it comes from an
/// operator-tagged device of this tailnet, otherwise nobody.
///
/// Trust: Serve replaces any client X-Forwarded-For with the address of the
/// node the connection came from, and tailscaled maps that address to a node
/// by its WireGuard key. The node's tags come from the tailnet policy, which
/// strips tags from nodes shared in from other tailnets. A tailnet client
/// can therefore neither name another address nor give itself the tag.
/// Only a connection tailscaled itself made to the proxy port gets this far
/// (`peer`), and never a visit from this computer's own address (`local`).
pub async fn operator_device(access: &Access, ip: IpAddr) -> bool {
    let Some(domain) = access
        .host
        .as_deref()
        .and_then(|h| h.split_once('.'))
        .map(|(_, d)| d)
    else {
        return false;
    };
    if !access.operators {
        return false;
    }
    let key = (ip, domain.to_owned());
    if let Some((owner, until)) = NODES.lock().expect("node lookups").get(&key)
        && Instant::now() < *until
    {
        return *owner;
    }
    let Ok(_permit) = LOOKUPS.acquire().await else {
        return false;
    };
    let found = connections::tailscale(&["whois", "--json", &ip.to_string()]).await;
    let owner = found
        .as_ref()
        .is_ok_and(|whois| operator_node(whois, ip, domain));
    match &found {
        Ok(whois) => eprintln!(
            "Serve visit without a login from {} (tags: {}): {}",
            whois["Node"]["Name"].as_str().unwrap_or("an unnamed node"),
            whois["Node"]["Tags"].as_array().map_or("none".into(), |t| t
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")),
            if owner { "owner" } else { "no access" }
        ),
        Err(_) => {
            eprintln!("Serve visit without a login from {ip}: Tailscale lookup failed, no access")
        }
    }
    // A failed lookup is retried sooner so a passing Tailscale hiccup clears quickly.
    let now = Instant::now();
    let until = now + if found.is_ok() { NODE_TTL } else { FAILED_TTL };
    let mut nodes = NODES.lock().expect("node lookups");
    nodes.retain(|_, (_, until)| now < *until);
    nodes.insert(key, (owner, until));
    owner
}

// Only the Serve proxy port is a proxy target. Never elevate a forwarded
// login (or a forwarded request without one) to the loopback owner. On the
// proxy port nothing is local: a loopback Host without forwarded headers is
// not the paired address and is refused.
pub async fn identify(
    State((app, proxy)): State<(App, bool)>,
    mut req: Request,
    next: Next,
) -> Api<Response> {
    let mut device = None;
    let mut renew = None;
    let headers = req.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(denied)?;
    let (login, scheme, host) = if proxy {
        if !req
            .extensions()
            .get::<ConnectInfo<peer::Serve>>()
            .is_some_and(|ConnectInfo(peer)| peer.0)
        {
            return Err(denied());
        }
        let access = app.access();
        // Tailscale Serve keeps the Host the visitor used for a TCP target and
        // reports it in X-Forwarded-Host as well (an older Unix-socket route
        // sent Host "localhost"). Never accept more than one.
        let mut forwarded = headers.get_all("x-forwarded-host").iter();
        let host = match (forwarded.next(), forwarded.next()) {
            (None, _) => host,
            (Some(name), None) => name.to_str().map_err(|_| denied())?,
            _ => return Err(denied()),
        };
        if !paired(&access, host) {
            return Err(denied());
        }
        let Some(visitor) = visitor_address(headers) else {
            return unavailable(&req);
        };
        if let Some(answer) = local::own_visit(&req, visitor) {
            return answer;
        }
        let login = match headers.get("tailscale-user-login") {
            // Serve sends no login for a tagged device. Funnel visits never qualify.
            None => {
                if headers.contains_key("tailscale-funnel-request")
                    || !operator_device(&access, visitor).await
                {
                    return unavailable(&req);
                }
                device = Some(OperatorDevice(visitor));
                LOCAL.to_owned()
            }
            Some(value) => {
                let Ok(login) = value.to_str() else {
                    return unavailable(&req);
                };
                if login == LOCAL || (login != access.owner && !permitted(&app, login).await?) {
                    return unavailable(&req);
                }
                if login == access.owner {
                    LOCAL.to_owned()
                } else {
                    login.to_owned()
                }
            }
        };
        (login, "https", host)
    } else {
        if [
            "x-forwarded-for",
            "x-forwarded-host",
            "x-forwarded-proto",
            "forwarded",
            "tailscale-user-login",
        ]
        .iter()
        .any(|h| headers.contains_key(*h))
        {
            return Err(denied());
        }
        match local::visit(&req, host)? {
            local::Visit::Owner(cookie) => renew = cookie,
            local::Visit::Answer(answer) => return Ok(answer),
        }
        (LOCAL.to_owned(), "http", host)
    };
    if let Some(origin) = headers.get(header::ORIGIN)
        && *origin != format!("{scheme}://{host}")
    {
        return Err(denied());
    }
    if headers
        .get("sec-fetch-site")
        .is_some_and(|s| s == "cross-site")
        && headers
            .get("sec-fetch-mode")
            .is_none_or(|s| s != "navigate")
    {
        return Err(denied());
    }
    if req.method() == Method::POST
        && !headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(';').next() == Some("application/json"))
    {
        return Err(denied());
    }
    req.extensions_mut().insert(Operator(login));
    req.extensions_mut().insert(LocalConnection(!proxy));
    if let Some(device) = device {
        req.extensions_mut().insert(device);
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(cookie) = renew {
        h.insert(header::SET_COOKIE, cookie);
    }
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::{Access, loopback, operator_node, paired, visitor_address};
    use axum::http::{HeaderMap, HeaderValue};
    use serde_json::{Value, json};

    #[test]
    fn only_the_paired_address_exactly() {
        let at = |port| Access {
            owner: "tester@example.com".into(),
            host: Some("box.example.ts.net".into()),
            port,
            operators: false,
        };
        for (access, host) in [
            (at(None), "box.example.ts.net"),
            (at(Some(443)), "box.example.ts.net"),
            (at(Some(8443)), "box.example.ts.net:8443"),
        ] {
            assert!(paired(&access, host), "{host}");
        }
        for (access, host) in [
            (at(None), "box.example.ts.net:443"),
            (at(None), "box.example.ts.net:8443"),
            (at(None), "box.example.ts.net."),
            (at(None), "other.example.ts.net"),
            (at(Some(8443)), "box.example.ts.net"),
            (at(Some(8443)), "box.example.ts.net:443"),
            (at(Some(8443)), "box.example.ts.net:10443"),
            (at(Some(8443)), "box.example.ts.net:08443"),
            (at(Some(8443)), "other.example.ts.net:8443"),
            (at(Some(8443)), "localhost:8443"),
            (at(Some(8443)), ""),
        ] {
            assert!(!paired(&access, host), "{host}");
        }
        let unpaired = Access {
            host: None,
            ..at(Some(8443))
        };
        assert!(!paired(&unpaired, "localhost") && !paired(&unpaired, ""));
    }

    #[test]
    fn any_port_on_a_loopback_name_only() {
        for host in [
            "127.0.0.1:39170",
            "localhost:39170",
            "127.0.0.1:8080",
            "localhost:1",
            "127.0.0.1",
        ] {
            assert!(loopback(host), "{host}");
        }
        for host in [
            "evil.example:39170",
            "127.0.0.1.evil.example:8080",
            "127.0.0.2:39170",
            "[::1]:39170",
            "LOCALHOST:39170",
            "localhost:",
            "localhost:0",
            "localhost:65536",
            "localhost:+80",
            "localhost:8080:1",
            "localhost:080800",
            "",
        ] {
            assert!(!loopback(host), "{host}");
        }
    }

    fn node(name: &str, tags: &[&str], addresses: &[&str]) -> Value {
        json!({"Node":{"Name":name,"Tags":tags,"Addresses":addresses},
            "UserProfile":{"LoginName":"tagged-devices"}})
    }

    #[test]
    fn only_an_operator_tagged_node_of_this_tailnet_that_owns_the_address() {
        let (v4, v6) = (
            "100.64.0.7".parse().unwrap(),
            "fd7a:115c:a1e0::7".parse().unwrap(),
        );
        let addresses = ["100.64.0.7/32", "fd7a:115c:a1e0::7/128"];
        let laptop = node("laptop.example.ts.net.", &["tag:sf-operator"], &addresses);
        assert!(operator_node(&laptop, v4, "example.ts.net"));
        assert!(operator_node(&laptop, v6, "example.ts.net"));
        let both = node(
            "server.example.ts.net.",
            &["tag:sf-server", "tag:sf-operator"],
            &addresses,
        );
        assert!(operator_node(&both, v4, "example.ts.net"));
        let mut shared = laptop.clone();
        shared["Node"]["Sharer"] = json!(12345);
        let mut unshared = laptop.clone();
        unshared["Node"]["Sharer"] = json!(0);
        assert!(operator_node(&unshared, v4, "example.ts.net"));
        let refused = [
            (
                node("laptop.example.ts.net.", &["tag:sf-server"], &addresses),
                v4,
            ),
            (
                node("laptop.example.ts.net.", &["tag:sf-operators"], &addresses),
                v4,
            ),
            (
                node("laptop.example.ts.net.", &["TAG:SF-OPERATOR"], &addresses),
                v4,
            ),
            (node("laptop.example.ts.net.", &[], &addresses), v4),
            (
                json!({"Node":{"Name":"laptop.example.ts.net.","Addresses":addresses},
                "UserProfile":{"LoginName":"tester@example.com"}}),
                v4,
            ),
            // Another tailnet's node, or a name that only ends like this one.
            (
                node("laptop.other.ts.net.", &["tag:sf-operator"], &addresses),
                v4,
            ),
            (
                node(
                    "laptop.evil-example.ts.net.",
                    &["tag:sf-operator"],
                    &addresses,
                ),
                v4,
            ),
            (
                node("a.laptop.example.ts.net.", &["tag:sf-operator"], &addresses),
                v4,
            ),
            (
                node("example.ts.net.", &["tag:sf-operator"], &addresses),
                v4,
            ),
            (
                node(".example.ts.net.", &["tag:sf-operator"], &addresses),
                v4,
            ),
            (
                node("laptop.example.ts.net", &["tag:sf-operator"], &addresses),
                v4,
            ),
            // The node must own the address Serve named.
            (
                node(
                    "laptop.example.ts.net.",
                    &["tag:sf-operator"],
                    &["100.64.0.8/32"],
                ),
                v4,
            ),
            (
                node(
                    "laptop.example.ts.net.",
                    &["tag:sf-operator"],
                    &["100.64.0.0/10"],
                ),
                v4,
            ),
            (
                node(
                    "laptop.example.ts.net.",
                    &["tag:sf-operator"],
                    &["100.64.0.7"],
                ),
                v4,
            ),
            (
                node("laptop.example.ts.net.", &["tag:sf-operator"], &[]),
                v4,
            ),
            (shared, v4),
            (json!({}), v4),
            (json!(null), v4),
        ];
        for (whois, ip) in refused {
            assert!(!operator_node(&whois, ip, "example.ts.net"), "{whois}");
        }
    }

    #[test]
    fn exactly_one_bare_forwarded_address() {
        let headers = |values: &[&str]| {
            let mut map = HeaderMap::new();
            for v in values {
                map.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
            }
            map
        };
        assert_eq!(
            visitor_address(&headers(&["100.64.0.7"])),
            Some("100.64.0.7".parse().unwrap())
        );
        assert_eq!(
            visitor_address(&headers(&["fd7a:115c:a1e0::7"])),
            Some("fd7a:115c:a1e0::7".parse().unwrap())
        );
        for refused in [
            &[][..],
            &["100.64.0.7", "100.64.0.8"],
            &["100.64.0.7, 100.64.0.8"],
            &["100.64.0.7:443"],
            &[" 100.64.0.7"],
            &["laptop.example.ts.net"],
            &[""],
            &["unknown"],
        ] {
            assert_eq!(visitor_address(&headers(refused)), None, "{refused:?}");
        }
    }
}
