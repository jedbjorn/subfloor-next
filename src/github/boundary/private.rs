//! Private details in what goes to a public repository: the people's email
//! addresses, home folders with an account name, the names and addresses of
//! this server and its machines, and the words a project's admins listed.
//!
//! What counts comes from what the server already knows (`Known`) and from
//! forms that cannot mean anything else, such as a tailnet name. A bare name
//! never counts by itself, only in a path, a login or an address. Every
//! detail has a stand-in that looks like a real example, and none of the
//! stand-ins counts as a detail.
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::IpAddr,
    ops::Range,
    sync::{Arc, OnceLock, RwLock},
};
use uuid::Uuid;

const EMAIL: &str = "email address";
const HOME: &str = "home folder";
const MACHINE: &str = "machine name";
const ADDRESS: &str = "network address";
pub(super) const WORD: &str = "private word";

/// What the server knows, in small letters. Never shown, logged or stored.
#[derive(Clone, Default)]
pub(crate) struct Known {
    pub emails: Vec<String>,
    /// Accounts with a home folder on this server.
    pub accounts: HashSet<String>,
    /// Host names of this server and its machines.
    pub hosts: Vec<String>,
    /// The first part of the tailnet's domain.
    pub tailnets: Vec<String>,
    pub addresses: HashSet<IpAddr>,
    /// The admins' words, each with its stand-in.
    pub words: Vec<(String, Option<String>)>,
    /// `owner/repo`, which is public by itself.
    pub repository: String,
}

/// One detail in one text.
pub(super) struct Hit {
    pub kind: &'static str,
    pub range: Range<usize>,
    /// The detail in one spelling, for its keyed digest.
    pub value: String,
    pub stand_in: String,
}

/// The stand-ins given so far: one value always gets the same one.
#[derive(Default)]
pub(super) struct StandIns {
    given: HashMap<String, usize>,
    count: HashMap<&'static str, usize>,
}

impl StandIns {
    /// Which one of its family a value is, from 1.
    fn number(&mut self, family: &'static str, value: &str) -> usize {
        let key = format!("{family}\0{value}");
        *self.given.entry(key).or_insert_with(|| {
            let count = self.count.entry(family).or_default();
            *count += 1;
            *count
        })
    }

    fn person(&mut self, name: &str) -> String {
        match self.number("person", name) {
            1 => "you".into(),
            n => format!("you{n}"),
        }
    }

    fn server(&mut self, name: &str) -> String {
        match self.number("server", name) {
            1 => "my-server".into(),
            n => format!("my-server-{n}"),
        }
    }

    fn address(&mut self, ip: IpAddr) -> String {
        let n = self.number("address", &ip.to_string()) + 9;
        match ip {
            IpAddr::V4(_) if n < 255 => format!("192.0.2.{n}"),
            IpAddr::V4(_) => format!("198.51.100.{}", n % 254 + 1),
            IpAddr::V6(_) => format!("2001:db8::{n:x}"),
        }
    }
}

/// Account names that say nothing about anyone: examples, and the users that
/// systems, images and CI make.
const NOBODY: &[&str] = &[
    "admin",
    "administrator",
    "agent",
    "all users",
    "app",
    "appuser",
    "arch",
    "azureuser",
    "bar",
    "baz",
    "build",
    "builder",
    "centos",
    "ci",
    "circleci",
    "codespace",
    "coder",
    "container",
    "containeradministrator",
    "containeruser",
    "debian",
    "default",
    "default user",
    "deploy",
    "deployer",
    "dev",
    "developer",
    "devuser",
    "docker",
    "ec2-user",
    "fedora",
    "fixture",
    "foo",
    "git",
    "gitpod",
    "guest",
    "home",
    "jenkins",
    "jovyan",
    "linuxbrew",
    "me",
    "myname",
    "myuser",
    "name",
    "node",
    "nonroot",
    "op",
    "opc",
    "operator",
    "owner",
    "pi",
    "public",
    "root",
    "runner",
    "runneradmin",
    "sandbox",
    "sf-test",
    "shared",
    "somebody",
    "someone",
    "steam",
    "test",
    "tester",
    "testuser",
    "travis",
    "ubuntu",
    "user",
    "username",
    "vagrant",
    "vscode",
    "www-data",
];
/// People in everyone's examples, unless this server has that account.
const EXAMPLES: &[&str] = &[
    "alice", "bob", "carol", "dave", "eve", "jane", "janedoe", "jdoe", "joe", "john", "johndoe",
    "mallory",
];
/// Host names that say nothing, also behind an `@` or in a URL.
const NOWHERE: &[&str] = &[
    "alpha",
    "api",
    "app",
    "archlinux",
    "beta",
    "box",
    "build",
    "builder",
    "ci",
    "container",
    "database",
    "db",
    "debian",
    "desktop",
    "dev",
    "docker",
    "example",
    "fedora",
    "gateway",
    "github",
    "gitlab",
    "home",
    "host",
    "hostname",
    "ip",
    "laptop",
    "latest",
    "linux",
    "local",
    "localhost",
    "mac",
    "machine",
    "main",
    "my-server",
    "myserver",
    "mysql",
    "next",
    "office",
    "pc",
    "postgres",
    "proxy",
    "raspberrypi",
    "redis",
    "router",
    "runner",
    "server",
    "stable",
    "subfloornext",
    "test",
    "ubuntu",
    "vm",
    "web",
    "windows",
    "www",
];
/// What a home folder holds. After `/home/<name>/` it tells a path from a
/// page of a web app.
const INSIDE: &[&str] = &[
    "applications",
    "bin",
    "code",
    "desktop",
    "dev",
    "develop",
    "development",
    "documents",
    "downloads",
    "git",
    "github",
    "go",
    "library",
    "movies",
    "music",
    "pictures",
    "projects",
    "repo",
    "repos",
    "scratch",
    "snap",
    "source",
    "src",
    "tmp",
    "venv",
    "videos",
    "work",
    "workspace",
    "workspaces",
];
const MADE_UP: &[&str] = &[
    "changeme",
    "dummy",
    "example",
    "fake",
    "placeholder",
    "sample",
    "xxxx",
    "your",
];

fn numbered(name: &str, stem: &str) -> bool {
    name.strip_prefix(stem).is_some_and(|n| {
        n.trim_start_matches('-')
            .bytes()
            .all(|b| b.is_ascii_digit())
    })
}

fn made_up(name: &str) -> bool {
    MADE_UP.iter().any(|w| name.contains(w))
}

fn nobody(name: &str) -> bool {
    NOBODY.contains(&name) || numbered(name, "you") || numbered(name, "user") || made_up(name)
}

fn nowhere(name: &str) -> bool {
    NOWHERE.contains(&name) || numbered(name, "my-server") || made_up(name)
}

fn made_up_tailnet(name: &str) -> bool {
    made_up(name)
        || name.len() == 1
        || name.contains("tailnet")
        || [
            "another",
            "bar",
            "domain",
            "evil",
            "foo",
            "name",
            "other",
            "tail0",
            "tail0000",
            "tail1234",
            "tail12345",
            "test",
        ]
        .contains(&name)
}

/// An address nobody can be reached at, or one meant to be public.
fn public_mail(mail: &str) -> bool {
    let Some((name, domain)) = mail.split_once('@') else {
        return true;
    };
    let ends = |tail: &str| domain == tail || domain.ends_with(&format!(".{tail}"));
    matches!(name, "noreply" | "no-reply" | "donotreply")
        || domain.contains("noreply")
        || [
            "example",
            "test",
            "invalid",
            "localhost",
            "example.com",
            "example.net",
            "example.org",
        ]
        .iter()
        .any(|tail| ends(tail))
}

/// An address that is an example, belongs to every computer or names a
/// whole network.
fn anyones(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, d] = v4.octets();
            v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                // A computer's own bridges, the same everywhere.
                || (v4.is_private() && d == 1)
                || (a, b) == (172, 17)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || (s[0] == 0x2001 && s[1] == 0xdb8)
                || s[..7] == [0xfe80, 0, 0, 0, 0, 0, 0]
        }
    }
}

/// In Tailscale's ranges, and not one of its fixed or usual example addresses.
fn tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100
                && (64..128).contains(&o[1])
                && o[1..3] != [64, 0]
                && o[1..3] != [127, 255]
                && o != [100, 100, 100, 100]
                && o != [100, 101, 102, 103]
                && !(o[2] <= 1 && o[3] <= 9)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[..3] == [0xfd7a, 0x115c, 0xa1e0] && s[3..7] != [0; 4]
        }
    }
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn after(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// Whether a host name ends here: a dot counts only when more follows it. An
/// underscore is no part of one, but Markdown's emphasis.
fn ends(text: &str, at: usize) -> bool {
    match after(text, at) {
        Some('.') => !after(text, at + 1).is_some_and(char::is_alphanumeric),
        Some(c) => !(c.is_alphanumeric() || c == '-'),
        None => true,
    }
}

/// Right after a line end or tab as code writes it: `"Hi\nname"`.
fn escaped(text: &str, at: usize) -> bool {
    ["\\n", "\\r", "\\t"]
        .iter()
        .any(|end| text[..at].ends_with(end))
}

/// The login in front of `@` at `at`, if there is one: its start.
fn login(text: &str, at: usize) -> Option<usize> {
    let head = text[..at].strip_suffix('@')?;
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| name_char(*c))
        .last()?
        .0;
    Some(start)
}

struct Found<'a> {
    known: &'a Known,
    text: &'a str,
    lower: &'a str,
    names: &'a mut StandIns,
    /// By where each starts.
    hits: BTreeMap<usize, Hit>,
}

impl Known {
    /// Whether this detail is one of this server's own, not only a home
    /// folder or an address as anyone could have written it.
    pub(super) fn ours(&self, hit: &Hit) -> bool {
        match hit.kind {
            HOME => hit
                .value
                .strip_prefix("home/")
                .is_some_and(|name| self.accounts.contains(name)),
            ADDRESS => self
                .addresses
                .iter()
                .any(|ip| hit.value.ends_with(&ip.to_string())),
            _ => true,
        }
    }

    /// Every private detail in `text`, in its order and never overlapping.
    pub(super) fn find(&self, text: &str, names: &mut StandIns) -> Vec<Hit> {
        // Same length, so ranges in one are ranges in the other.
        let lower = text.to_ascii_lowercase();
        let mut found = Found {
            known: self,
            text,
            lower: &lower,
            names,
            hits: BTreeMap::new(),
        };
        found.emails();
        found.tailnet_names();
        found.homes();
        found.addresses();
        found.hosts();
        found.words();
        found.hits.into_values().collect()
    }
}

impl Found<'_> {
    fn free(&self, range: &Range<usize>) -> bool {
        // They never overlap, so only the last one before this end can reach in.
        self.hits
            .range(..range.end)
            .next_back()
            .is_none_or(|(_, h)| h.range.end <= range.start)
            && !self.own(range)
    }

    /// Inside this repository's own name, or its owner's where that is meant.
    fn own(&self, range: &Range<usize>) -> bool {
        let name = &self.known.repository;
        let Some((owner, _)) = name.split_once('/') else {
            return false;
        };
        let (head, tail) = (&self.lower[..range.start], &self.lower[range.end..]);
        if self.lower[range.clone()] == *owner
            && !tail.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-')
            && ([
                "github.com/",
                "github.com:",
                "githubusercontent.com/",
                "ghcr.io/",
            ]
            .iter()
            .any(|site| head.ends_with(site))
                || head
                    .strip_suffix('@')
                    .is_some_and(|h| !h.ends_with(name_char))
                || tail.starts_with(".github.io"))
        {
            return true;
        }
        let from = self
            .lower
            .floor_char_boundary(range.start.saturating_sub(name.len()));
        let to = self.lower.len().min(range.end + name.len());
        let to = self.lower.ceil_char_boundary(to);
        self.lower[from..to]
            .match_indices(name)
            .any(|(at, _)| from + at <= range.start && range.end <= from + at + name.len())
    }

    fn add(&mut self, kind: &'static str, range: Range<usize>, value: String, stand_in: String) {
        let hit = Hit {
            kind,
            range,
            value,
            stand_in,
        };
        self.hits.insert(hit.range.start, hit);
    }

    fn emails(&mut self) {
        for mail in &self.known.emails {
            for (at, _) in self.lower.match_indices(mail.as_str()) {
                let range = at..at + mail.len();
                // After a dot or a plus it is still this person's address.
                let inside = before(self.text, at).is_some_and(char::is_alphanumeric);
                if (inside && !escaped(self.text, at))
                    || !ends(self.text, range.end)
                    || !self.free(&range)
                {
                    continue;
                }
                let stand_in = match self.names.number("email", mail) {
                    1 => "you@example.com".into(),
                    n => format!("you{n}@example.com"),
                };
                self.add(EMAIL, range, mail.clone(), stand_in);
            }
        }
    }

    /// A host with the login in front of it, which goes too.
    fn host(&mut self, range: Range<usize>, stand_in: String, kind: &'static str) {
        let start = login(self.text, range.start).unwrap_or(range.start);
        let whole = start..range.end;
        if !self.free(&whole) {
            return;
        }
        let stand_in = if start < range.start {
            let user = &self.lower[start..range.start - 1];
            if nobody(user) {
                format!("{}@{stand_in}", &self.text[start..range.start - 1])
            } else {
                format!("{}@{stand_in}", self.names.person(user))
            }
        } else {
            stand_in
        };
        self.add(kind, whole.clone(), self.lower[whole].to_owned(), stand_in);
    }

    fn tailnet_names(&mut self) {
        const DOMAIN: &str = ".ts.net";
        for (at, _) in self.lower.match_indices(DOMAIN) {
            let end = at + DOMAIN.len();
            let label = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.');
            let head = self.lower.as_bytes()[..at]
                .iter()
                .rposition(|b| !label(*b))
                .map_or(0, |i| i + 1);
            let name = self.lower[head..at].trim_start_matches(['.', '-']);
            let start = at - name.len();
            let last = name.rsplit('.').next().unwrap_or_default();
            if last.is_empty() || made_up_tailnet(last) || !ends(self.text, end) {
                continue;
            }
            let stand_in = match name.split_once('.') {
                Some((machine, _)) => {
                    let server = self.names.server(machine);
                    format!("{server}.example{DOMAIN}")
                }
                None => format!("example{DOMAIN}"),
            };
            self.host(start..end, stand_in, MACHINE);
        }
        for tailnet in &self.known.tailnets {
            for (at, _) in self.lower.match_indices(tailnet.as_str()) {
                let range = at..at + tailnet.len();
                if !before(self.text, at).is_some_and(name_char)
                    && ends(self.text, range.end)
                    && self.free(&range)
                {
                    self.add(MACHINE, range, tailnet.clone(), "my-tailnet".into());
                }
            }
        }
    }

    fn homes(&mut self) {
        for root in ["/home/", "/Users/"] {
            for (at, _) in self.text.match_indices(root) {
                self.home(at, root.len());
            }
        }
        // A backslash is often written twice.
        for root in ["\\users\\", "\\\\users\\\\"] {
            for (at, _) in self.lower.match_indices(root) {
                self.home(at, root.len());
            }
        }
        // The same as one name, as some tools call their folders.
        for account in &self.known.accounts {
            if nobody(account) {
                continue;
            }
            for root in ["-home-", "-users-"] {
                let folder = format!("{root}{account}");
                for (at, _) in self.lower.match_indices(&folder) {
                    let range = at..at + folder.len();
                    if before(self.text, at).is_some_and(char::is_alphanumeric)
                        || after(self.text, range.end).is_some_and(char::is_alphanumeric)
                        || !self.free(&range)
                    {
                        continue;
                    }
                    let stand_in =
                        self.text[at..at + root.len()].to_owned() + &self.names.person(account);
                    self.add(HOME, range, format!("home/{account}"), stand_in);
                }
            }
        }
    }

    /// The home folder whose root is `len` bytes at `at`.
    fn home(&mut self, at: usize, len: usize) {
        let (text, from) = (self.text, at + len);
        let head = &text[..at];
        let slash = if text[at..].starts_with('/') {
            '/'
        } else {
            '\\'
        };
        let drive = |s: &str| {
            let mut last = s.chars().rev();
            last.next() == Some(':')
                && last.next().is_some_and(|c| c.is_ascii_alphabetic())
                && !last.next().is_some_and(char::is_alphanumeric)
        };
        let windows = drive(head)
            || (head.len() >= 6 && {
                let from = head.floor_char_boundary(head.len() - 6);
                head[from..].starts_with("/mnt/")
            });
        if slash == '\\' && !windows {
            return;
        }
        let rest = &text[from..];
        let plain = rest.find(|c| !name_char(c)).unwrap_or(rest.len());
        let mut name = rest[..plain].trim_end_matches('.');
        if windows
            && let Some(end) = rest.find(slash)
            && rest[..end].split(' ').count() <= 3
            && rest[..end].chars().all(|c| name_char(c) || c == ' ')
        {
            // A Windows account can have spaces in its name.
            name = &rest[..end];
        }
        let plain = name.trim_end_matches('_');
        if self.known.accounts.contains(&plain.to_lowercase()) {
            name = plain;
        }
        let account = name.to_lowercase();
        if account.is_empty() || nobody(&account) {
            return;
        }
        if !self.known.accounts.contains(&account) {
            if EXAMPLES.contains(&account.as_str()) {
                return;
            }
            // An unknown name counts only where this must be a folder.
            let head = head.strip_suffix("/var").unwrap_or(head);
            let begins = head.ends_with("file://")
                || head.ends_with("\\n")
                || head.ends_with("\\t")
                || !head
                    .chars()
                    .next_back()
                    .is_some_and(|c| name_char(c) || "/~)}]>$%*".contains(c));
            let next = rest[name.len()..].strip_prefix('/').unwrap_or_default();
            let next = &next[..next.find(|c| !name_char(c)).unwrap_or(next.len())];
            let hidden = next.len() > 1 && next.starts_with('.') && !next.starts_with("..");
            let folder = hidden || INSIDE.contains(&next.to_ascii_lowercase().as_str());
            if !windows && !(begins && folder) {
                return;
            }
        }
        let range = at..from + name.len();
        if self.free(&range) {
            let stand_in = text[at..from].to_owned() + &self.names.person(&account);
            self.add(HOME, range, format!("home/{account}"), stand_in);
        }
    }

    fn addresses(&mut self) {
        let bytes = self.text.as_bytes();
        let part = |b: u8| b.is_ascii_hexdigit() || matches!(b, b':' | b'.');
        let mut at = 0;
        while at < bytes.len() {
            if !part(bytes[at]) {
                at += 1;
                continue;
            }
            let start = at;
            while at < bytes.len() && part(bytes[at]) {
                at += 1;
            }
            let whole = self.text[start..at].trim_end_matches(['.', ':']);
            let whole = match whole.strip_prefix(':') {
                Some(rest) if !rest.starts_with(':') => rest,
                _ => whole,
            };
            if whole.len() < 7 && !whole.contains("::") {
                continue;
            }
            // An IPv4 address can have a port, or a name and a colon before it.
            let Some((word, ip)) = std::iter::once(whole)
                .chain(whole.split(':').filter(|w| w.contains('.')))
                .find_map(|w| Some((w, w.parse::<IpAddr>().ok()?)))
            else {
                continue;
            };
            let start = word.as_ptr() as usize - self.text.as_ptr() as usize;
            let range = start..start + word.len();
            let known = self.known.addresses.contains(&ip) && !anyones(ip);
            let around = (before(self.text, start), after(self.text, range.end));
            let emphasis = around == (Some('_'), Some('_'));
            let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !emphasis && (part(around.0) || part(around.1)) {
                continue;
            }
            // Numbers in a drawing's path can look like one too.
            let alone = around.0 != Some('-') && around.1 != Some('-');
            if known || (alone && tailnet(ip) && !self.network(ip, range.end)) {
                let stand_in = self.names.address(ip);
                self.host(range, stand_in, ADDRESS);
            }
        }
    }

    /// A whole range such as `100.64.0.0/10`, not one address.
    fn network(&self, ip: IpAddr, end: usize) -> bool {
        let Some(bits) = self.text[end..].strip_prefix('/') else {
            return false;
        };
        let digits = bits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(bits.len());
        match (ip, bits[..digits].parse::<u32>()) {
            (IpAddr::V4(ip), Ok(bits @ 1..32)) => ip.to_bits() << bits == 0,
            (IpAddr::V6(ip), Ok(bits @ 1..128)) => ip.to_bits() << bits == 0,
            _ => false,
        }
    }

    fn hosts(&mut self) {
        for host in &self.known.hosts {
            if nowhere(host) {
                continue;
            }
            for (at, _) in self.lower.match_indices(host.as_str()) {
                let end = at + host.len();
                let local = [".local", ".lan", ".localdomain", ".home.arpa"]
                    .iter()
                    .any(|tail| {
                        self.lower[end..].starts_with(tail) && ends(self.text, end + tail.len())
                    });
                if before(self.text, at).is_some_and(name_char) || !(local || ends(self.text, end))
                {
                    continue;
                }
                let address = local
                    || host.contains('.')
                    || self.text[..at].ends_with("://")
                    || login(self.text, at).is_some();
                if address {
                    let mut stand_in = self.names.server(host);
                    if host.contains('.') {
                        stand_in += ".example.com";
                    }
                    self.host(at..end, stand_in, MACHINE);
                }
            }
        }
    }

    fn words(&mut self) {
        // Two words stay the same two at the end of a line. Same length again.
        let flat = self.lower.replace(['\n', '\t'], " ");
        for (word, stand_in) in &self.known.words {
            for (at, _) in flat.match_indices(word.as_str()) {
                let range = at..at + word.len();
                // A part of a longer word is another word, a part of a joined
                // name (`acmeClient`) is not.
                let joins = |a: Option<char>, b: Option<char>| match (a, b) {
                    (Some(a), Some(b)) => {
                        a.is_alphanumeric()
                            && b.is_alphanumeric()
                            && !(b.is_uppercase() && !a.is_uppercase())
                    }
                    _ => false,
                };
                if joins(before(self.text, at), after(self.text, at))
                    || joins(before(self.text, range.end), after(self.text, range.end))
                    || !self.free(&range)
                {
                    continue;
                }
                let stand_in = stand_in.clone().unwrap_or_else(|| "example".into());
                self.add(WORD, range, word.clone(), stand_in);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// What the server knows.

static ACCESS: OnceLock<Arc<RwLock<crate::connections::Access>>> = OnceLock::new();

/// Remember where this server's own address and owner are kept.
pub(crate) fn install(access: Arc<RwLock<crate::connections::Access>>) {
    let _ = ACCESS.set(access);
}

/// The accounts with a home folder on this computer.
fn accounts() -> HashSet<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let own = std::env::var("HOME").unwrap_or_default();
    passwd
        .lines()
        .filter_map(|line| line.split(':').nth(5))
        .chain([own.as_str()])
        .filter_map(|home| {
            let name = home
                .rsplit_once("/home/")
                .or_else(|| home.rsplit_once("/Users/"))?
                .1;
            let name = name.trim_end_matches('/');
            (!name.is_empty() && !name.contains('/')).then(|| name.to_lowercase())
        })
        .collect()
}

impl Known {
    /// A name or address of this server or one of its machines.
    fn machine(&mut self, name: &str) {
        let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
        if let Ok(ip) = name.parse() {
            self.addresses.insert(ip);
            return;
        }
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return;
        }
        if let Some(domain) = name.strip_suffix(".ts.net") {
            if let Some((_, tailnet)) = domain.rsplit_once('.')
                // One plain word is too common to count alone.
                && tailnet.contains(|c: char| c == '-' || c.is_ascii_digit())
                && !made_up_tailnet(tailnet)
            {
                self.tailnets.push(tailnet.to_owned());
            }
        } else {
            self.hosts.push(name.clone());
        }
        if let Some((short, _)) = name.split_once('.') {
            self.hosts.push(short.to_owned());
        }
    }

    /// What this computer says of itself.
    pub(super) fn here() -> Self {
        let mut known = Self {
            accounts: accounts(),
            addresses: crate::research::net::own_addresses(),
            ..Self::default()
        };
        known.machine(&std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default());
        known
    }

    /// Everything known now, for one project's repository.
    pub(super) async fn load(db: &PgPool, project: Uuid, repository: &str) -> sqlx::Result<Self> {
        let mut known = Self {
            repository: repository.to_ascii_lowercase(),
            ..Self::here()
        };
        let mut people: Vec<String> = sqlx::query_scalar("SELECT login FROM operators")
            .fetch_all(db)
            .await?;
        let access = ACCESS
            .get()
            .map(|a| a.read().expect("access settings").clone());
        if let Some(access) = access {
            people.push(access.owner);
            known.machine(access.host.as_deref().unwrap_or_default());
        }
        for (name, address, runner) in sqlx::query_as::<_, (String, String, String)>(
            "SELECT name,address,runner FROM dev_machines WHERE kind<>'local'",
        )
        .fetch_all(db)
        .await?
        {
            for name in [name, address, runner] {
                known.machine(&name);
            }
        }
        known.emails = people
            .iter()
            .map(|mail| mail.to_ascii_lowercase())
            .filter(|mail| !public_mail(mail))
            .collect();
        for list in [&mut known.emails, &mut known.hosts, &mut known.tailnets] {
            // The longest first: one name can begin with another.
            list.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
            list.dedup();
        }
        known.words = super::words::load(db, project).await?;
        Ok(known)
    }
}

#[cfg(test)]
pub(super) mod tests;
