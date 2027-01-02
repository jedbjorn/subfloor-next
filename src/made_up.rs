//! What is made up, in one place. The chat's password notice, the check before
//! GitHub and the replacing of private details all ask here.
//!
//! The one form to write is the word `example`: `server.example`,
//! `/home/example`, a mail address at `example.com`, `ghp_example0000`, and for
//! numbers the ranges kept for documentation (docs/delivery.md, Made-up data).
//! The longer lists below are older habits that pass as well.
//!
//! A name may have the word anywhere. A password, a token or a key is made up
//! only as a whole (`secret`): the word beside or inside a real one excuses
//! nothing. What the vault holds is never asked about here.
use std::net::IpAddr;

const EXAMPLE: &str = "example";
const PASSWORD: &str = "password";
/// What may stand beside the word in a made-up secret, and how much of it is
/// taken out with the word.
const MOST: usize = 16;
const FILLER: &[char] = &['0', '-', '_', '.', '/'];

/// Whether the whole value, without its issuer's prefix, is made up: the word
/// in any case, optionally `password`, zeros and separators, and at most one
/// number of up to four digits at the very end.
pub(crate) fn secret(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut digits_from = bytes.len();
    while digits_from > 0 && bytes[digits_from - 1].is_ascii_digit() {
        digits_from -= 1;
    }
    let digits = &bytes[digits_from..];
    let mut body_end = bytes.len();
    if let Some(first) = digits.iter().position(|b| *b != b'0') {
        let last = digits.iter().rposition(|b| *b != b'0').unwrap_or(first);
        if last - first + 1 > 4 {
            return false;
        }
        body_end = digits_from + first;
    }
    let mut at = 0;
    let mut found = false;
    let mut password = false;
    while at < body_end {
        let rest = &bytes[at..body_end];
        if FILLER.contains(&char::from(rest[0])) {
            at += 1;
        } else if rest.starts_with(EXAMPLE.as_bytes()) {
            at += EXAMPLE.len();
            found = true;
        } else if !password && rest.starts_with(PASSWORD.as_bytes()) {
            at += PASSWORD.len();
            password = true;
        } else {
            return false;
        }
    }
    found
}

/// Whether nothing but the word stands between the first and the last line of
/// a private key. `block` is all of it.
pub(crate) fn key_block(block: &str) -> bool {
    let inner = || {
        let (label, rest) = block.strip_prefix("-----BEGIN ")?.split_once("-----")?;
        let body = rest.strip_suffix(&format!("-----END {label}-----"))?;
        let plain = |b: u8| b.is_ascii_uppercase() || b == b' ';
        label.bytes().all(plain).then_some(body)
    };
    // Inside a string literal the line breaks are escaped.
    inner().is_some_and(|body| {
        let body = body.replace("\\r", "").replace("\\n", "\n");
        let mut lines = body
            .lines()
            .map(key_line)
            .filter(|l| !l.is_empty())
            .peekable();
        lines.peek().is_some() && lines.all(secret)
    })
}

/// One line of a key without the quotes and joins of the code around it.
pub(crate) fn key_line(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || "\"'`,+\\".contains(c))
}

/// `text` without the word (and `password` directly joined to it), for a real
/// secret it was written into. Zeros and separators beside the word can be of
/// either: once with each number of them.
pub(crate) fn without(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut done = 0;
    for (at, _) in lower.match_indices(EXAMPLE) {
        parts.push(&text[done..at]);
        done = at + EXAMPLE.len();
        if lower[done..].starts_with(PASSWORD) {
            done += PASSWORD.len();
        }
    }
    if parts.is_empty() {
        return Vec::new();
    }
    parts.push(&text[done..]);
    let last = parts.len() - 1;
    let filler = |c: &char| FILLER.contains(c);
    let most = |beside: &dyn Fn(&str) -> usize, from: &[&str]| {
        from.iter().map(|p| beside(p)).max().unwrap_or(0).min(MOST)
    };
    let after = |p: &str| p.chars().take_while(filler).count();
    let before = |p: &str| p.chars().rev().take_while(filler).count();
    let (most_after, most_before) = (most(&after, &parts[1..]), most(&before, &parts[..last]));
    let cut = |a: usize, b: usize| {
        let kept = parts.iter().enumerate().map(|(n, part)| {
            let from = if n > 0 { after(part).min(a) } else { 0 };
            let part = &part[from..];
            let to = if n < last { before(part).min(b) } else { 0 };
            &part[..part.len() - to]
        });
        kept.collect()
    };
    (0..=most_after)
        .flat_map(|a| (0..=most_before).map(move |b| (a, b)))
        .map(|(a, b)| cut(a, b))
        .collect()
}

/// Words examples are made of.
const WORDS: &[&str] = &[
    "changeme",
    "dummy",
    EXAMPLE,
    "fake",
    "placeholder",
    "sample",
    "xxxx",
    "your",
];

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

fn numbered(name: &str, stem: &str) -> bool {
    name.strip_prefix(stem).is_some_and(|n| {
        n.trim_start_matches('-')
            .bytes()
            .all(|b| b.is_ascii_digit())
    })
}

/// Whether one of the words examples are made of is in it.
pub(crate) fn named(name: &str) -> bool {
    WORDS.iter().any(|w| name.contains(w))
}

pub(crate) fn nobody(name: &str) -> bool {
    NOBODY.contains(&name) || numbered(name, "you") || numbered(name, "user") || named(name)
}

/// A person in everyone's examples.
pub(crate) fn someone(name: &str) -> bool {
    EXAMPLES.contains(&name)
}

pub(crate) fn nowhere(name: &str) -> bool {
    NOWHERE.contains(&name) || numbered(name, "my-server") || named(name)
}

pub(crate) fn tailnet(name: &str) -> bool {
    named(name)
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
pub(crate) fn mail(mail: &str) -> bool {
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
pub(crate) fn address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, d] = v4.octets();
            v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || (a, b, c) == (10, 0, 0)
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

/// The IANA range reserved for MAC addresses in documentation.
pub(crate) fn mac_address(mac: &str) -> bool {
    let hex = mac.to_ascii_lowercase().replace([':', '-', '.'], "");
    hex.len() == 12 && hex.starts_with("00005e0053") && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// One of the tailnet addresses everyone uses for an example. `o` is in
/// Tailscale's range.
pub(crate) fn tailnet_address(o: [u8; 4]) -> bool {
    o[1..3] == [64, 0]
        || o[1..3] == [127, 255]
        || o == [100, 100, 100, 100]
        || o == [100, 101, 102, 103]
        || (o[2] <= 1 && o[3] <= 9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_made_up_as_a_whole_only() {
        for value in [
            "example",
            "EXAMPLE0000",
            "example-example",
            "0000_example.example/00",
            "examplepassword1",
            "ExamplePassword12",
            "example-password-2",
            "example1",
            "example0002",
        ] {
            assert!(secret(value), "{value}");
        }
        for value in [
            "",
            "0000",
            "exampl",
            "password",
            "password1",
            "my-example",
            "exexampleample",
            "example\n",
            "ехample",
            "examplepassword12345",
            "example1a",
            "1example2",
            "example1example2",
            "examplepasswordhunter2",
        ] {
            assert!(!secret(value), "{value:?}");
        }
    }

    #[test]
    fn the_word_comes_out_with_what_joins_it() {
        assert!(without("nothing").is_empty());
        let ways = without("ab-Example00cdexample");
        assert_eq!(
            ways,
            ["ab-00cd", "ab00cd", "ab-0cd", "ab0cd", "ab-cd", "abcd"]
        );
        let ways = without("ab-ExamplePassword00cd");
        assert_eq!(
            ways,
            ["ab-00cd", "ab00cd", "ab-0cd", "ab0cd", "ab-cd", "abcd"]
        );
    }

    #[test]
    fn the_forms_in_the_docs_are_made_up() {
        for name in ["example", "example-2"] {
            assert!(nobody(name) && nowhere(name) && tailnet(name), "{name}");
        }
        for at in ["example.com", "example.org", "example.net", "shop.example"] {
            assert!(mail(&format!("casey@{at}")), "{at}");
        }
        for ip in [
            "192.0.2.7",
            "198.51.100.7",
            "203.0.113.7",
            "2001:db8::7",
            "10.0.0.7",
        ] {
            assert!(address(ip.parse().unwrap()), "{ip}");
        }
        for mac in ["00:00:5E:00:53:0A", "00-00-5e-00-53-0a", "0000.5e00.530a"] {
            assert!(mac_address(mac), "{mac}");
        }
        assert!(!mac_address("00:00:5E:00:54:0A"));
        assert!(tailnet_address([100, 64, 0, 200]) && !tailnet_address([100, 72, 31, 9]));
    }
}
