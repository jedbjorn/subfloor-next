//! Concrete details a release audit can ask a model to judge.
use super::super::{BARE_HOST, URL_HOST};
use super::{
    ADDRESS, EMAIL, Found, HOME, Known, MACHINE, StandIns, addresses, after, before, hex_runs,
    login, name_char,
};
use crate::{made_up, vault::detect};
use std::{collections::BTreeMap, net::IpAddr, ops::Range};

type Detail = (&'static str, Range<usize>);
const USER: &[&str] = &["user", "username", "user id", "uid"];
const PASSWORD: &[&str] = &["password", "pwd"];

pub(in crate::github::boundary) fn concrete(text: &str, author: bool) -> Vec<Detail> {
    let lower = text.to_ascii_lowercase();
    let mut out = detect::shapes(text);
    out.extend(addresses(text).filter_map(|(ip, range)| {
        let short_v6 = range.len() <= 6 && text[range.clone()].starts_with("::");
        (!made_up::address(ip) && (!short_v6 || readable_edges(text, range.start, range.end)))
            .then_some((ADDRESS, range))
    }));

    let mut homes = Found {
        known: &Known::default(),
        text,
        lower: &lower,
        names: &mut StandIns::default(),
        hits: BTreeMap::new(),
    };
    homes.homes(true);
    for (_, hit) in homes.hits {
        let path = &text[hit.range.clone()];
        let root = path.trim_start_matches(['/', '\\']);
        let account =
            root[root.find(['/', '\\']).unwrap_or(root.len())..].trim_start_matches(['/', '\\']);
        let start = hit.range.end - account.len();
        out.push((HOME, hit.range.clone()));
        if start < hit.range.end {
            out.push(("account", start..hit.range.end));
        }
    }

    let authorities = urls(text, &lower, &mut out);
    bare_hosts(text, &lower, &authorities, &mut out);
    logins(text, &lower, &authorities, &mut out);
    connection_options(text, &lower, &mut out);
    numbers(text, &mut out);
    if author && let Some((name, _)) = lower.rsplit_once(" <") {
        let name = name.trim();
        if !name.is_empty() && !made_up::nobody(name) && !made_up::someone(name) {
            let start = name.as_ptr() as usize - lower.as_ptr() as usize;
            out.push(("author name", start..start + name.len()));
        }
    }
    out.sort_unstable_by_key(|(_, r)| (r.start, r.end));
    out.dedup_by(|a, b| a.1 == b.1);
    out
}

fn host_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '.')
}

fn domain(host: &str) -> bool {
    let Some((head, tail)) = host.rsplit_once('.') else {
        return false;
    };
    !head.is_empty()
        && tail.chars().count() >= 2
        && tail.chars().any(char::is_alphabetic)
        && host
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

fn bare_domain(host: &str) -> bool {
    let Some((head, tail)) = host.rsplit_once('.') else {
        return false;
    };
    // Bare words in code need a stronger signal than a URL or login.
    const PUBLIC: &[&str] = &[
        "ai", "au", "be", "biz", "br", "ca", "ch", "cloud", "cn", "com", "de", "dk", "edu", "es",
        "eu", "fi", "fr", "gov", "io", "jp", "mil", "mx", "net", "nl", "nz", "org", "pl", "pt",
        "se", "tech", "uk", "xyz", "za",
    ];
    const PRIVATE: &[&str] = &[
        "internal",
        "intranet",
        "local",
        "lan",
        "corp",
        "home",
        "localdomain",
        "private",
    ];
    (PUBLIC.contains(&tail) || PRIVATE.contains(&tail) || tail == "arpa" && head.ends_with(".home"))
        && domain(host)
}

fn host_example(host: &str) -> bool {
    made_up::nowhere(host) || made_up::mail(&format!("value@{host}"))
}

fn account(lower: &str, start: usize, end: usize, out: &mut Vec<Detail>) {
    if start < end && !made_up::nobody(&lower[start..end]) {
        out.push(("account", start..end));
    }
}

fn in_authority(urls: &[Range<usize>], start: usize) -> bool {
    let i = urls.partition_point(|url| url.end <= start);
    urls.get(i).is_some_and(|url| url.start <= start)
}

// Short strings can occur at random in machine code. A NUL is also a string
// terminator, so a readable string in a binary can still supply a value.
fn readable_edges(text: &str, start: usize, end: usize) -> bool {
    let garbled = |c: char| c == '\u{fffd}' || c.is_control() && c != '\0' && !c.is_whitespace();
    !before(text, start).is_some_and(garbled) && !after(text, end).is_some_and(garbled)
}

fn bare_hosts(text: &str, lower: &str, urls: &[Range<usize>], out: &mut Vec<Detail>) {
    let mut done = 0;
    for (dot, _) in lower.match_indices('.') {
        if dot < done {
            continue;
        }
        let start = lower[done..dot]
            .rfind(|c| !host_char(c))
            .map_or(done, |i| lower.ceil_char_boundary(done + i + 1));
        done = lower[dot + 1..]
            .find(|c| !host_char(c))
            .map_or(lower.len(), |i| dot + 1 + i);
        let host = lower[start..done].trim_end_matches('.');
        let end = start + host.len();
        if bare_domain(host)
            && !host.starts_with('.')
            && !host
                .split_once('.')
                .is_some_and(|(first, _)| matches!(first, "self" | "this" | "super"))
            && !matches!(before(text, start), Some('_'))
            && !matches!(after(text, end), Some('(' | '_'))
            && !in_authority(urls, start)
            && login(lower, start).is_none()
            && !host_example(host)
            && readable_edges(text, start, end)
        {
            out.push((BARE_HOST, start..end));
        }
    }
}

fn logins(text: &str, lower: &str, urls: &[Range<usize>], out: &mut Vec<Detail>) {
    for (at, _) in lower.match_indices('@') {
        let start = at + 1;
        if in_authority(urls, start) {
            continue;
        }
        let Some(user) = login(lower, start) else {
            continue;
        };
        let host = lower[start..]
            .split(|c| !host_char(c))
            .next()
            .unwrap_or_default()
            .trim_end_matches('.');
        if host.is_empty() || host.starts_with('.') {
            continue;
        }
        let end = start + host.len();
        let qualified = domain(host) && !mac_form(host, '.', 3, 4);
        let scp = text[end..].starts_with(':');
        if !qualified && !scp && !readable_edges(text, user, end) {
            continue;
        }
        let remote = scp || !qualified;
        if !host_example(host) && host.parse::<IpAddr>().is_err() {
            out.push((MACHINE, start..end));
        }
        if remote {
            account(lower, user, at, out);
        } else {
            let local = |c: char| name_char(c) || "!#$%&'*+/=?^`{|}~".contains(c);
            let head = &lower[..at];
            let from = head
                .rfind(|c| !local(c))
                .map_or(0, |at| lower.ceil_char_boundary(at + 1));
            if from < at && !made_up::mail(&lower[from..end]) {
                out.push((EMAIL, from..end));
            }
        }
    }
}

fn urls(text: &str, lower: &str, out: &mut Vec<Detail>) -> Vec<Range<usize>> {
    let mut authorities = Vec::new();
    for (colon, _) in text.match_indices("://") {
        let head = &text[..colon];
        let start = head
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
            .map_or(0, |at| text.ceil_char_boundary(at + 1));
        if !text[start..colon].starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let rest = &text[colon + 3..];
        let tail = rest
            .split(|c: char| c.is_whitespace() || "\"'<>`{}()".contains(c))
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ',', ';']);
        let authority = tail.split(['/', '?', '#']).next().unwrap_or_default();
        let from = colon + 3;
        let end = from + authority.len();
        if authorities
            .last()
            .is_some_and(|previous: &Range<usize>| previous.end > from)
        {
            continue;
        }
        authorities.push(from..end);
        let (credentials, hostport) = authority.rsplit_once('@').unwrap_or(("", authority));
        let host = hostport
            .split(':')
            .next()
            .unwrap_or_default()
            .trim_end_matches('.');
        if !host.is_empty()
            && host.chars().all(host_char)
            && host.parse::<IpAddr>().is_err()
            && !host_example(&host.to_ascii_lowercase())
        {
            let at = from + authority.len() - hostport.len();
            out.push((URL_HOST, at..at + host.len()));
        }
        let mut login = !credentials.is_empty();
        let mut example = true;
        if login {
            let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
            example = (user.is_empty() || made_up::nobody(&user.to_ascii_lowercase()))
                && (password.is_empty() || made_up::secret(password));
            account(lower, from, from + user.len(), out);
        }
        if let Some((_, query)) = tail.split_once('?') {
            let query = query.split('#').next().unwrap_or_default();
            for pair in query.split('&') {
                let Some((key, value)) = pair.split_once('=').filter(|(_, v)| !v.is_empty()) else {
                    continue;
                };
                let key = key.to_ascii_lowercase();
                if USER.contains(&key.as_str()) {
                    login = true;
                    example &= made_up::nobody(&value.to_ascii_lowercase());
                    let at = value.as_ptr() as usize - text.as_ptr() as usize;
                    account(lower, at, at + value.len(), out);
                } else if PASSWORD.contains(&key.as_str()) {
                    login = true;
                    example &= made_up::secret(value);
                }
            }
        }
        if login && !(example && host_example(&host.to_ascii_lowercase())) {
            out.push(("connection string", start..from + tail.len()));
        }
    }
    authorities
}

// Also cover the key=value form used by databases and ODBC. Require a
// destination or database alongside the credentials to distinguish an
// ordinary password assignment from a connection string.
fn connection_options(text: &str, lower: &str, out: &mut Vec<Detail>) {
    const DESTINATION: &[&str] = &[
        "host",
        "hostname",
        "server",
        "data source",
        "database",
        "dbname",
        "initial catalog",
    ];
    const KEYS: &[&str] = &[
        "initial catalog",
        "data source",
        "user id",
        "database",
        "hostname",
        "username",
        "password",
        "server",
        "dbname",
        "host",
        "user",
        "uid",
        "pwd",
    ];
    for line in lower.lines().filter(|line| line.contains('=')) {
        let start = line.as_ptr() as usize - lower.as_ptr() as usize;
        let mut destination = false;
        let mut credentials = false;
        let mut concrete = false;
        let mut span = line.len()..0;
        for (eq, _) in line.match_indices('=') {
            let head = line[..eq].trim_end();
            let Some(key) = KEYS.iter().find(|key| {
                head.strip_suffix(**key)
                    .is_some_and(|left| !left.ends_with(name_char))
            }) else {
                continue;
            };
            let word = line[eq + 1..].trim_start();
            let quote = word.chars().next().filter(|c| matches!(c, '\'' | '"'));
            let body = if quote.is_some() { &word[1..] } else { word };
            let value = match quote {
                Some(quote) => body.split(quote).next(),
                None => body
                    .split(|c: char| c.is_whitespace() || matches!(c, ';' | ',' | '"' | '\''))
                    .next(),
            }
            .unwrap_or_default();
            if value.is_empty() || value.starts_with(['$', '{', '<']) {
                continue;
            }
            let at = value.as_ptr() as usize - lower.as_ptr() as usize;
            let made_up = if USER.contains(key) {
                credentials = true;
                account(lower, at, at + value.len(), out);
                made_up::nobody(value)
            } else if PASSWORD.contains(key) {
                credentials = true;
                let original = &text[at..at + value.len()];
                made_up::secret(original)
            } else if DESTINATION.contains(key) {
                destination = true;
                if matches!(*key, "host" | "hostname" | "server" | "data source")
                    && value.chars().all(host_char)
                    && value.parse::<IpAddr>().is_err()
                    && !host_example(value)
                {
                    out.push((MACHINE, at..at + value.len()));
                }
                host_example(value)
            } else {
                continue;
            };
            concrete |= !made_up;
            span.start = span.start.min(head.len() - key.len());
            span.end = span.end.max(
                at - start
                    + value.len()
                    + usize::from(quote.is_some_and(|q| body[value.len()..].starts_with(q))),
            );
        }
        if destination && credentials && concrete {
            out.push(("connection string", start + span.start..start + span.end));
        }
    }
}

fn mac_form(word: &str, sep: char, groups: usize, width: usize) -> bool {
    if word.len() != groups * (width + 1) - 1 {
        return false;
    }
    let mut parts = word.split(sep);
    (&mut parts)
        .take(groups)
        .all(|p| p.len() == width && p.bytes().all(|b| b.is_ascii_hexdigit()))
        && word.bytes().filter(|&b| b == sep as u8).count() == groups - 1
}

fn numbers(text: &str, out: &mut Vec<Detail>) {
    // MACs with colons, hyphens or the three dotted groups used by switches.
    for word in hex_runs(text, true) {
        let word = word.trim_matches([':', '-', '.']);
        let mac = match word.as_bytes() {
            [_, _, b':', ..] if word.len() == 17 => mac_form(word, ':', 6, 2),
            [_, _, b'-', ..] if word.len() == 17 => mac_form(word, '-', 6, 2),
            [_, _, _, _, b'.', ..] if word.len() == 14 => mac_form(word, '.', 3, 4),
            _ => false,
        };
        if mac && !made_up::mac_address(word) {
            let at = word.as_ptr() as usize - text.as_ptr() as usize;
            if !before(text, at).is_some_and(char::is_alphanumeric)
                && !after(text, at + word.len()).is_some_and(char::is_alphanumeric)
            {
                out.push(("MAC address", at..at + word.len()));
            }
        }
    }
    for (at, _) in text.match_indices('+') {
        if before(text, at).is_some_and(|c| c.is_alphanumeric() || c == '+') {
            continue;
        }
        let rest = &text[at + 1..];
        if !rest.starts_with(|c: char| ('1'..='9').contains(&c)) {
            continue;
        }
        let mut digits = 0;
        let mut end = 0;
        for (n, c) in rest.char_indices().take(32) {
            if c.is_ascii_digit() {
                digits += 1;
                end = n + 1;
            } else if !matches!(c, ' ' | '-' | '(' | ')' | '.') {
                break;
            }
        }
        if (7..=15).contains(&digits) && !after(rest, end).is_some_and(char::is_alphanumeric) {
            out.push(("phone number", at..at + 1 + end));
        }
    }
}
