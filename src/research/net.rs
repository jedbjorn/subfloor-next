//! The one public-only address policy for research traffic. Daemon fetch,
//! search adapters and the egress proxy all go through `Policy::resolve`,
//! and connect to exactly the address it returns (no second lookup).
//!
//! Why it is strict: the daemon treats any loopback request as the owner,
//! and the tailnet's Serve socket maps to the owner too. A research run that
//! could make us connect to loopback, a private or CGNAT (tailnet) address,
//! link-local metadata or one of the host's own addresses could act as the
//! owner or reach private services. Everything that is not plainly a
//! public unicast address is refused, and so is any name that resolves to
//! one.
use std::{
    collections::HashSet,
    fmt, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, OnceLock},
    time::Duration,
};

const LOOKUP: Duration = Duration::from_secs(5);
/// The daemon's default port, never reachable through the test hook even
/// before the daemon has told us its real port.
const DEFAULT_DAEMON_PORT: u16 = 39170;

/// Why an address was not handed out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The policy forbids the name or address.
    Blocked,
    /// The name did not resolve (no answer, lookup error or timeout).
    Unresolved,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refused::Blocked => "destination refused",
            Refused::Unresolved => "destination unresolved",
        })
    }
}

impl std::error::Error for Refused {}

// ---- addresses ----

fn public_v4_class(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0                                    // 0/8 "this network", unspecified
        || a == 10                              // RFC1918
        || a == 127                             // loopback
        || a >= 224                             // multicast, 240/4 reserved, broadcast
        || (a == 100 && (b & 0xc0) == 64)       // 100.64/10 CGNAT (tailnet)
        || (a == 169 && b == 254)               // link-local, cloud metadata
        || (a == 172 && (b & 0xf0) == 16)       // RFC1918
        || (a == 192 && b == 0 && c == 0)       // 192.0.0/24 IETF assignments
        || (a == 192 && b == 0 && c == 2)       // TEST-NET-1
        || (a == 192 && b == 88 && c == 99)     // 6to4 relay anycast
        || (a == 192 && b == 168)               // RFC1918
        || (a == 198 && (b & 0xfe) == 18)       // 198.18/15 benchmarking
        || (a == 198 && b == 51 && c == 100)    // TEST-NET-2
        || (a == 203 && b == 0 && c == 113)) // TEST-NET-3
}

/// The IPv4 address an IPv6 address stands for, when it is a form the
/// kernel or a translator may turn into IPv4: mapped (::ffff:0:0/96), NAT64
/// well-known prefix (64:ff9b::/96) and 6to4 (2002::/16).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let s = ip.segments();
    let low = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return Some(low(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return Some(low(s[1], s[2]));
    }
    None
}

fn public_v6_class(ip: Ipv6Addr) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return public_v4_class(v4);
    }
    let s = ip.segments();
    // Only global unicast (2000::/3). This refuses ::/128, ::1, the
    // deprecated IPv4-compatible ::/96, 64:ff9b:1::/48, 100::/64 discard,
    // fc00::/7 (Tailscale's fd7a:115c:a1e0::/48 included), fe80::/10,
    // fec0::/10 and ff00::/8 multicast, among others.
    if s[0] & 0xe000 != 0x2000 {
        return false;
    }
    !((s[0] == 0x2001 && s[1] < 0x0200)          // 2001::/23 IETF (Teredo, ORCHID, benchmarking)
        || (s[0] == 0x2001 && s[1] == 0x0db8)    // documentation
        || (s[0] == 0x3fff && s[1] & 0xf000 == 0)) // 3fff::/20 documentation
}

/// Addresses on this host's interfaces, read now (they change with DHCP,
/// VPNs and the tailnet). Includes each address's canonical IPv4 form.
pub(crate) fn own_addresses() -> HashSet<IpAddr> {
    let mut out = HashSet::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a linked list we free below; we only read
    // sockaddr fields matching the reported family.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let addr = (*cur).ifa_addr;
            if !addr.is_null() {
                match i32::from((*addr).sa_family) {
                    libc::AF_INET => {
                        let sin = &*(addr as *const libc::sockaddr_in);
                        out.insert(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                            sin.sin_addr.s_addr,
                        ))));
                    }
                    libc::AF_INET6 => {
                        let sin6 = &*(addr as *const libc::sockaddr_in6);
                        out.insert(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)));
                    }
                    _ => {}
                }
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

/// The address with any embedded IPv4 form taken out, for comparisons.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => embedded_v4(v6).map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// True only for a public unicast address that is not one of this host's
/// own. Mapped, NAT64 and 6to4 forms are judged by the IPv4 they carry.
pub(crate) fn public(ip: IpAddr) -> bool {
    let class = match ip {
        IpAddr::V4(v4) => public_v4_class(v4),
        IpAddr::V6(v6) => public_v6_class(v6),
    };
    class && {
        let ip = canonical(ip);
        !own_addresses().into_iter().any(|own| canonical(own) == ip)
    }
}

// ---- names ----

/// Suffixes that only ever name private or local things.
const PRIVATE_SUFFIXES: &[&str] = &[
    "localhost",
    "local",
    "localdomain",
    "internal",
    "lan",
    "home.arpa",
    "ts.net",
];

/// A destination host as written, after the strict parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    Ip(IpAddr),
    /// Lowercase ASCII, no trailing dot, at least two labels.
    Name(String),
}

impl Host {
    /// How the host is recorded in audits.
    pub(crate) fn label(&self) -> String {
        match self {
            Host::Ip(ip) => ip.to_string(),
            Host::Name(n) => n.clone(),
        }
    }

    /// As written in a Host header or authority (IPv6 bracketed).
    pub(crate) fn authority(&self) -> String {
        match self {
            Host::Ip(IpAddr::V6(v6)) => format!("[{v6}]"),
            other => other.label(),
        }
    }
}

/// Parse a host as it appears in an authority (`[v6]`, a dotted-quad IPv4,
/// or a DNS name). Only what `IpAddr::from_str` accepts is an address; any
/// other numeric-looking spelling (`127.1`, `0x7f.0.0.1`, `2130706433`,
/// `017700000001`) is refused rather than handed to a resolver that might
/// read it as an address. Non-ASCII names are refused (callers that take
/// URLs get IDNA-mapped ASCII from the URL parser first).
pub(crate) fn parse_host(raw: &str) -> Result<Host, Refused> {
    if let Some(inner) = raw.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or(Refused::Blocked)?;
        return inner
            .parse::<Ipv6Addr>()
            .map(|v6| Host::Ip(IpAddr::V6(v6)))
            .map_err(|_| Refused::Blocked);
    }
    if let Ok(v4) = raw.parse::<Ipv4Addr>() {
        return Ok(Host::Ip(IpAddr::V4(v4)));
    }
    name(raw).map(Host::Name)
}

/// The DNS name rules. Returns the normalised name.
pub(crate) fn name(raw: &str) -> Result<String, Refused> {
    let lower = raw.to_ascii_lowercase();
    let host = lower.strip_suffix('.').unwrap_or(&lower);
    if host.is_empty() || host.len() > 253 || !host.is_ascii() {
        return Err(Refused::Blocked);
    }
    let labels: Vec<&str> = host.split('.').collect();
    // Bare single-label names resolve through search domains to LAN hosts.
    if labels.len() < 2 {
        return Err(Refused::Blocked);
    }
    let ok_label = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if !labels.iter().all(ok_label) {
        return Err(Refused::Blocked);
    }
    // A numeric or hex last label makes the WHATWG URL parser and
    // inet_aton read the whole name as an IPv4 address.
    let last = labels[labels.len() - 1];
    if last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
        return Err(Refused::Blocked);
    }
    if PRIVATE_SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
    {
        return Err(Refused::Blocked);
    }
    Ok(host.to_owned())
}

// ---- policy ----

type FakeLookup = dyn Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync;

/// Where names are looked up. Production uses the system resolver.
#[derive(Clone, Default)]
enum Lookup {
    #[default]
    System,
    /// Tests only: answers without touching DNS.
    #[cfg_attr(not(test), allow(dead_code))]
    Fake(Arc<FakeLookup>),
}

/// The address policy plus the test hook.
#[derive(Clone, Default)]
pub(crate) struct Policy {
    /// Test hook: ports on the literal `127.0.0.1` that may be reached.
    loopback: Vec<u16>,
    lookup: Lookup,
}

/// Test hook. `SF_RESEARCH_LOOPBACK` lists exact `127.0.0.1:<port>` pairs,
/// comma separated, that research traffic may reach so tests can run fake
/// search providers, page servers and CONNECT targets. It is honoured only
/// for the literal address `127.0.0.1` written in a URL or CONNECT
/// authority (never for a name that resolves to loopback, never for other
/// loopback addresses or `::1`), only on the listed ports, and never for the
/// daemon's own port (or its default 39170). Without it, loopback is always
/// refused.
pub(crate) const HOOK_ENV: &str = "SF_RESEARCH_LOOPBACK";

/// Parse the hook's value; malformed entries are ignored.
pub(crate) fn parse_hook(raw: &str, daemon_ports: &[u16]) -> Vec<u16> {
    raw.split(',')
        .filter_map(|entry| {
            let port = entry.trim().strip_prefix("127.0.0.1:")?;
            let ok = (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit());
            let port = port.parse::<u16>().ok().filter(|_| ok)?;
            (port != 0 && port != DEFAULT_DAEMON_PORT && !daemon_ports.contains(&port))
                .then_some(port)
        })
        .collect()
}

fn daemon_ports() -> Vec<u16> {
    let mut ports = vec![DEFAULT_DAEMON_PORT];
    let live = crate::vault::proxy::daemon_port();
    if live != 0 {
        ports.push(live);
    }
    ports.extend(crate::connections::proxy_port());
    if let Some(p) = std::env::var("SF_PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
    {
        ports.push(p);
    }
    ports
}

/// The process-wide policy: strict, plus the hook from the environment.
pub(crate) fn policy() -> Arc<Policy> {
    static POLICY: OnceLock<Arc<Policy>> = OnceLock::new();
    POLICY
        .get_or_init(|| {
            let raw = std::env::var(HOOK_ENV).unwrap_or_default();
            Arc::new(Policy {
                loopback: parse_hook(&raw, &daemon_ports()),
                lookup: Lookup::System,
            })
        })
        .clone()
}

impl Policy {
    /// No hook: loopback always refused.
    pub(crate) fn strict() -> Self {
        Self::default()
    }

    /// The hook with an explicit port list (tests); the daemon's ports are
    /// removed exactly as from the environment.
    pub(crate) fn with_loopback(ports: &[u16], daemon_ports: &[u16]) -> Self {
        let raw: Vec<String> = ports.iter().map(|p| format!("127.0.0.1:{p}")).collect();
        Self {
            loopback: parse_hook(&raw.join(","), daemon_ports),
            lookup: Lookup::System,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_lookup(
        mut self,
        f: impl Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync + 'static,
    ) -> Self {
        self.lookup = Lookup::Fake(Arc::new(f));
        self
    }

    /// The hook admits this literal address and port.
    pub(crate) fn hooked(&self, host: &Host, port: u16) -> bool {
        let live = crate::vault::proxy::daemon_port();
        matches!(host, Host::Ip(IpAddr::V4(ip)) if *ip == Ipv4Addr::LOCALHOST)
            && self.loopback.contains(&port)
            && port != live
            && Some(port) != crate::connections::proxy_port()
    }

    /// The port is one of `standard`, or the hook admits it on 127.0.0.1.
    pub(crate) fn port_allowed(&self, host: &Host, port: u16, standard: &[u16]) -> bool {
        standard.contains(&port) || self.hooked(host, port)
    }

    /// Check a literal address. Names go through `resolve`.
    pub(crate) fn literal(&self, ip: IpAddr, port: u16) -> bool {
        self.hooked(&Host::Ip(ip), port) || public(ip)
    }

    /// Whether `raw` may be a member's own provider: HTTPS at a public
    /// address, so nobody reaches this server's own ports or its private
    /// networks by naming them as a provider. Names are checked again, with
    /// their answers, by `Pinned` at connect time.
    pub(crate) fn provider(&self, raw: &str) -> bool {
        let Ok(url) = reqwest::Url::parse(raw) else {
            return false;
        };
        let host = url.host_str().and_then(|h| parse_host(h).ok());
        let (Some(host), Some(port)) = (host, url.port_or_known_default()) else {
            return false;
        };
        match &host {
            Host::Ip(ip) => self.hooked(&host, port) || (url.scheme() == "https" && public(*ip)),
            Host::Name(_) => url.scheme() == "https",
        }
    }

    async fn answers(&self, name: &str) -> Result<Vec<IpAddr>, Refused> {
        match &self.lookup {
            Lookup::System => {
                let found = tokio::time::timeout(LOOKUP, tokio::net::lookup_host((name, 0)))
                    .await
                    .map_err(|_| Refused::Unresolved)?
                    .map_err(|_| Refused::Unresolved)?;
                Ok(found.map(|a| a.ip()).collect())
            }
            Lookup::Fake(f) => f(name).map_err(|_| Refused::Unresolved),
        }
    }

    /// Resolve `host` and return the one address to connect to.
    ///
    /// Every answer is checked, and if ANY answer is not public the name is
    /// refused outright instead of keeping the public ones. A public name
    /// has no reason to publish a private address beside its public ones;
    /// mixed answers are the shape of a rebinding or split-horizon trick,
    /// and refusing them means no code path can ever be handed the private
    /// answer later (for example by a retry that picks the next address).
    /// The caller connects to exactly the returned address, so a second
    /// lookup with a different answer cannot happen. IPv4 is preferred
    /// because many hosts lack a working IPv6 route.
    pub(crate) async fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, Refused> {
        let host = parse_host(host)?;
        self.resolve_host(&host, port).await
    }

    pub(crate) async fn resolve_host(&self, host: &Host, port: u16) -> Result<SocketAddr, Refused> {
        let name = match host {
            Host::Ip(ip) => {
                return self
                    .literal(*ip, port)
                    .then_some(SocketAddr::new(*ip, port))
                    .ok_or(Refused::Blocked);
            }
            Host::Name(n) => n,
        };
        let answers = self.answers(name).await?;
        if answers.is_empty() {
            return Err(Refused::Unresolved);
        }
        if !answers.iter().all(|ip| public(*ip)) {
            return Err(Refused::Blocked);
        }
        let pick = answers
            .iter()
            .find(|ip| ip.is_ipv4())
            .or(answers.first())
            .copied()
            .ok_or(Refused::Unresolved)?;
        Ok(SocketAddr::new(pick, port))
    }
}

/// reqwest's resolver for research clients: every name goes through the
/// policy and exactly one checked address is handed to the connector, so
/// the checked address is the connected address. (Literal IPs never reach
/// a resolver; callers check them with `Policy::literal` first.)
pub(crate) struct Pinned(pub(crate) Arc<Policy>);

impl reqwest::dns::Resolve for Pinned {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let policy = self.0.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            // Port 0: the connector fills in the URL's port.
            match policy.resolve(&host, 0).await {
                Ok(addr) => Ok(Box::new(std::iter::once(addr)) as reqwest::dns::Addrs),
                Err(e) => Err(Box::new(e) as Box<dyn std::error::Error + Send + Sync>),
            }
        })
    }
}

/// The policy's refusal somewhere in an error's source chain.
pub(crate) fn refusal(err: &(dyn std::error::Error + 'static)) -> Option<Refused> {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(r) = e.downcast_ref::<Refused>() {
            return Some(*r);
        }
        cur = e.source();
    }
    None
}

/// Ports for tests with the hook. Both hold theirs: one that is given free
/// again can be the next listener's, and then the hook admits the wrong one.
#[cfg(test)]
pub(crate) mod loopback {
    use tokio::net::{TcpListener, TcpSocket};

    /// A server's port, never the one the hook refuses by itself.
    pub(crate) async fn listen() -> (TcpListener, u16) {
        loop {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            if port != super::DEFAULT_DAEMON_PORT {
                return (l, port);
            }
        }
    }

    /// Nothing listens here, and nothing else can while the socket lives.
    pub(crate) fn closed() -> (TcpSocket, u16) {
        loop {
            let s = TcpSocket::new_v4().unwrap();
            s.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let port = s.local_addr().unwrap().port();
            if port != super::DEFAULT_DAEMON_PORT {
                return (s, port);
            }
        }
    }
}

#[cfg(test)]
mod tests;
