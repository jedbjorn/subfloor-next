//! The one list of issuer formats, read two ways. `loose` is the shape the
//! exposure notices use: a cheap look at one word, where a false hit costs a
//! line in Check in. `exact` is the issuer's real format (lengths, alphabet,
//! checksum or decoded content), for the GitHub boundary, where a false hit
//! would stop honest work. Placeholders, examples, publishable keys and
//! public keys never pass `exact`. No format here is an entropy guess.
use crate::made_up;
use base64::Engine as _;
use std::ops::Range;

pub(super) struct Issuer {
    prefix: &'static str,
    name: &'static str,
    /// Whether a word after the prefix counts for a notice. None: the format
    /// is checked at the GitHub boundary only.
    loose: Option<fn(&str) -> bool>,
    /// The bytes after the prefix that belong to a real key, if it is one.
    exact: fn(&str) -> Option<usize>,
}

const fn known(
    prefix: &'static str,
    name: &'static str,
    loose: fn(&str) -> bool,
    exact: fn(&str) -> Option<usize>,
) -> Issuer {
    Issuer {
        prefix,
        name,
        loose: Some(loose),
        exact,
    }
}

const fn boundary(
    prefix: &'static str,
    name: &'static str,
    exact: fn(&str) -> Option<usize>,
) -> Issuer {
    Issuer {
        prefix,
        name,
        loose: None,
        exact,
    }
}

const API_KEY: &str = "API key";
const GITHUB: &str = "GitHub token";
const SLACK: &str = "Slack token";
const GOOGLE: &str = "Google API key";
const JWT: &str = "JSON web token";
const AWS: &str = "AWS access key";

/// Longer prefixes come before the ones they start with.
const ISSUERS: &[Issuer] = &[
    known("AKIA", AWS, aws_word, aws),
    known("ASIA", AWS, aws_word, aws),
    known("ghp_", GITHUB, github_word, github),
    known("gho_", GITHUB, github_word, github),
    known("ghu_", GITHUB, github_word, github),
    known("ghs_", GITHUB, github_word, github),
    known("ghr_", GITHUB, github_word, github),
    known(
        "github_pat_",
        GITHUB,
        |w| w.len() >= 22 && w.bytes().all(url_safe),
        |r| {
            let word = run(r, url_safe);
            let (id, value) = word.split_once('_')?;
            (id.len() == 22 && value.len() == 59 && plain(id) && plain(value) && !fake(value))
                .then_some(word.len())
        },
    ),
    boundary("sk-ant-", "Anthropic key", |r| {
        let word = run(r, url_safe);
        let (kind, value) = word.split_once('-')?;
        (["api", "admin", "oat", "ort", "sid"]
            .iter()
            .any(|k| kind.starts_with(k))
            && value.len() >= 80
            && !fake(value))
        .then_some(word.len())
    }),
    boundary("sk-or-v1-", "OpenRouter key", |r| hex(r, 64)),
    known(
        "sk-",
        API_KEY,
        |w| w.len() >= 20 && w.bytes().all(url_safe) && w.bytes().any(|b| b.is_ascii_digit()),
        |r| {
            let word = run(r, url_safe);
            // OpenAI writes its own name, encoded, in the middle of each key.
            let openai = ["T3Blbk", "FJ"].concat();
            match word.split_once(&openai) {
                Some((a, b)) => {
                    (a.len() >= 20 && b.len() >= 20 && !fake(a) && !fake(b)).then_some(word.len())
                }
                None => hex(r, 32).filter(|n| *n == word.len()),
            }
        },
    ),
    known("xoxa-", SLACK, |w| w.len() >= 10, slack),
    known("xoxb-", SLACK, |w| w.len() >= 10, slack),
    known("xoxp-", SLACK, |w| w.len() >= 10, slack),
    known("xoxr-", SLACK, |w| w.len() >= 10, slack),
    known("xoxs-", SLACK, |w| w.len() >= 10, slack),
    known("xoxo-", SLACK, |w| w.len() >= 10, slack),
    boundary("hooks.slack.com/services/", "Slack webhook", |r| {
        let word = run(r, |b| b.is_ascii_alphanumeric() || b == b'/');
        let parts: Vec<_> = word.split('/').collect();
        let [team, hook, value] = parts[..] else {
            return None;
        };
        (team.starts_with('T') && hook.starts_with('B') && value.len() == 24 && !fake(value))
            .then_some(word.len())
    }),
    known(
        "AIza",
        GOOGLE,
        |w| w.len() == 35 && w.bytes().all(url_safe),
        |r| fixed(r, url_safe, 35),
    ),
    known("eyJ", JWT, jwt_word, jwt),
    boundary("sk_live_", "Stripe key", |r| at_least(r, alnum, 24)),
    boundary("rk_live_", "Stripe key", |r| at_least(r, alnum, 24)),
    boundary("glpat-", "GitLab token", |r| at_least(r, url_safe, 20)),
    boundary("hf_", "Hugging Face token", |r| {
        fixed(r, |b| b.is_ascii_alphabetic(), 34)
    }),
    boundary("npm_", "npm token", |r| {
        fixed(r, alnum, 36).filter(|n| checksum(&r[..*n]))
    }),
    boundary("pypi-AgEIcHlwaS5vcmc", "PyPI token", |r| {
        at_least(r, url_safe, 50)
    }),
    boundary("SG.", "SendGrid key", |r| {
        let word = run(r, |b| url_safe(b) || b == b'.');
        let (id, value) = word.trim_end_matches('.').split_once('.')?;
        (id.len() == 22 && value.len() == 43 && !fake(value)).then_some(66)
    }),
    boundary("dop_v1_", "DigitalOcean token", |r| hex(r, 64)),
    boundary("doo_v1_", "DigitalOcean token", |r| hex(r, 64)),
    boundary("dor_v1_", "DigitalOcean token", |r| hex(r, 64)),
    boundary("gsk_", "Groq key", |r| fixed(r, alnum, 52)),
    boundary("xai-", "xAI key", |r| fixed(r, alnum, 80)),
    boundary("pplx-", "Perplexity key", |r| fixed(r, alnum, 48)),
    boundary("tskey-", "Tailscale key", |r| {
        let word = run(r, url_safe);
        let parts: Vec<_> = word.split('-').collect();
        let [kind, id, value] = parts[..] else {
            return None;
        };
        (matches!(kind, "auth" | "api" | "client" | "scim" | "webhook")
            && id.len() >= 8
            && value.len() >= 20
            && !fake(value))
        .then_some(word.len())
    }),
    boundary("AGE-SECRET-KEY-1", "age key", |r| {
        fixed(r, |b| b.is_ascii_uppercase() || b.is_ascii_digit(), 58)
    }),
    boundary("GOCSPX-", "Google client secret", |r| {
        fixed(r, url_safe, 28)
    }),
    boundary("shpat_", "Shopify token", |r| hex(r, 32)),
    boundary("shpss_", "Shopify token", |r| hex(r, 32)),
    boundary("dckr_pat_", "Docker token", |r| fixed(r, url_safe, 27)),
    boundary("lin_api_", "Linear key", |r| fixed(r, alnum, 40)),
];

/// What those keys go on with before the part that is secret, and prefixes of
/// keys that are no secret.
const LONGER: &[&str] = &[
    "sk-proj-",
    "sk-svcacct-",
    "sk-admin-",
    "sk-ant-api03-",
    "sk-ant-admin01-",
    "sk-ant-oat01-",
    "sk_test_",
    "rk_test_",
    "pk_live_",
    "pk_test_",
    "tskey-auth-",
    "tskey-api-",
    "tskey-client-",
];

/// Whether all of `value` is made up, after an issuer's prefix or without one.
pub(super) fn made_up(value: &str) -> bool {
    let prefixes = ISSUERS
        .iter()
        .map(|i| i.prefix)
        .chain(LONGER.iter().copied());
    made_up::secret(value)
        || prefixes
            .filter_map(|p| value.strip_prefix(p))
            .any(made_up::secret)
}

/// What to write for a made-up secret of this kind.
pub(crate) fn form(kind: &str) -> String {
    if kind == super::PRIVATE_KEY {
        return "only the word example between its first and last line".into();
    }
    let issuer = ISSUERS.iter().find(|i| i.name == kind);
    issuer.map_or("", |i| i.prefix).to_owned() + "example0000"
}

/// Token-shaped words, in text order. The prefixes let us skip the other
/// words without splitting the whole input, which can include binaries.
pub(super) fn words(
    text: &str,
    separator: impl Fn(char) -> bool + Copy,
) -> Vec<(&'static str, Range<usize>)> {
    let punctuation = |c: char| ".!?".contains(c);
    let mut found = Vec::new();
    for issuer in ISSUERS {
        let Some(loose) = issuer.loose else { continue };
        for (start, _) in text.match_indices(issuer.prefix) {
            let head = text[..start].trim_end_matches(punctuation);
            if head.chars().next_back().is_some_and(|c| !separator(c)) {
                continue;
            }
            let word = text[start..]
                .split(separator)
                .next()
                .unwrap_or_default()
                .trim_end_matches(punctuation);
            if word.len() >= 16 && loose(&word[issuer.prefix.len()..]) {
                found.push((issuer.name, start..start + word.len()));
            }
        }
    }
    found.sort_unstable_by_key(|(_, range)| range.start);
    found
}

/// Real keys in `text` by their issuer's exact format, in text order.
/// `path` is the file the text comes from, when there is one.
pub(super) fn real(text: &str, path: &str) -> Vec<(&'static str, Range<usize>)> {
    let mut found = exact(text);
    let apart =
        |(_, a): &(&str, Range<usize>), b: &Range<usize>| a.end <= b.start || b.end <= a.start;
    // A real key with "example" written into it, or beside it in one word.
    let part = |b: u8| url_safe(b) || matches!(b, b'.' | b'/');
    let mut done = 0;
    for (at, _) in text.to_ascii_lowercase().match_indices("example") {
        if at < done {
            continue;
        }
        let head = text.as_bytes()[..at].iter().rposition(|b| !part(*b));
        let start = head.map_or(0, |i| i + 1);
        let word = run(&text[start..], part).trim_end_matches('.');
        done = start + word.len();
        // A longer word is a blob: it is read once, as it stands.
        if word.len() > 4 << 10 || !found.iter().all(|f| apart(f, &(start..done))) {
            continue;
        }
        let bare = made_up::without(word);
        // The shortest key has 20 characters.
        let keys = bare.iter().filter(|w| w.len() >= 20 && random(w));
        let key = keys.flat_map(|w| exact(w)).next();
        found.extend(key.map(|(kind, _)| (kind, start..done)));
    }
    found.retain(|(kind, range)| *kind != GOOGLE || !web_key(text, range, path));
    found.sort_by_key(|(_, r)| r.start);
    found
}

fn exact(text: &str) -> Vec<(&'static str, Range<usize>)> {
    let mut found: Vec<(&'static str, Range<usize>)> = Vec::new();
    for (at, _) in text.match_indices("-----BEGIN ") {
        if let Some(end) = private_key(&text[at..]) {
            found.push((super::PRIVATE_KEY, at..at + end));
        }
    }
    for issuer in ISSUERS {
        for (at, _) in text.match_indices(issuer.prefix) {
            if !starts(text, at) {
                continue;
            }
            let from = at + issuer.prefix.len();
            let Some(len) = (issuer.exact)(&text[from..]) else {
                continue;
            };
            let range = at..from + len;
            let inside = |(_, r): &(&str, Range<usize>)| r.start < range.end && range.start < r.end;
            if !found.iter().any(inside) {
                found.push((issuer.name, range));
            }
        }
    }
    found
}

/// Letters and digits mixed as no words, names or dates are.
fn random(key: &str) -> bool {
    let mixed = |w: &&[u8]| {
        let digits = w.iter().filter(|b| b.is_ascii_digit()).count();
        w.iter().all(|b| alnum(*b)) && (digits == 1 || w.iter().all(u8::is_ascii_uppercase))
    };
    key.as_bytes().windows(2).filter(mixed).count() >= 3
}

/// Everything that begins like a key of any issuer here, whole or cut off,
/// for text that is kept: taking out too much costs nothing there. A name
/// such as `npm_config_cache` has only small letters and stays.
pub(super) fn like(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for issuer in ISSUERS {
        for (at, _) in text.match_indices(issuer.prefix) {
            let from = at + issuer.prefix.len();
            let word = run(&text[from..], |b| url_safe(b) || matches!(b, b'.' | b'/'));
            let keyed = |b: u8| b.is_ascii_digit() || b.is_ascii_uppercase();
            if starts(text, at) && word.len() >= 8 && word.bytes().any(keyed) {
                found.push(at..from + word.len());
            }
        }
    }
    found
}

/// A key starts at the start of a word: never inside a longer word, a path
/// segment or a base64 body. An escaped `\n` or `\t` before it counts as a
/// break, since source files hold keys inside string literals.
fn starts(text: &str, at: usize) -> bool {
    let before = &text.as_bytes()[..at];
    match before {
        [.., b'\\', b'n' | b'r' | b't'] => true,
        [.., b] => !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+')),
        [] => true,
    }
}

fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn url_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn plain(text: &str) -> bool {
    text.bytes().all(alnum)
}

/// The leading bytes of `text` of one class.
fn run(text: &str, class: fn(u8) -> bool) -> &str {
    let end = text.bytes().position(|b| !class(b)).unwrap_or(text.len());
    &text[..end]
}

fn fixed(text: &str, class: fn(u8) -> bool, len: usize) -> Option<usize> {
    let word = run(text, class);
    (word.len() == len && !fake(word)).then_some(len)
}

fn at_least(text: &str, class: fn(u8) -> bool, len: usize) -> Option<usize> {
    let word = run(text, class);
    (word.len() >= len && word.len() <= 512 && !fake(word)).then_some(word.len())
}

fn hex(text: &str, len: usize) -> Option<usize> {
    let word = run(text, url_safe);
    (word.len() == len
        && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && distinct(word) >= 8
        && !marked(word)
        && !repeats(word))
    .then_some(len)
}

fn distinct(text: &str) -> usize {
    let mut seen = [false; 256];
    text.bytes().for_each(|b| seen[b as usize] = true);
    seen.iter().filter(|s| **s).count()
}

/// Words and runs nobody's random key contains, but examples do.
fn marked(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let runs = [
        "redacted", "notreal", "notareal", "0000000", "1234567", "abcdefg", "7654321", "deadbeef",
    ];
    made_up::named(&lower) || runs.iter().any(|w| lower.contains(w))
}

/// One short piece repeated to fill the length.
fn repeats(text: &str) -> bool {
    let b = text.as_bytes();
    (1..=b.len() / 3).any(|n| b.iter().zip(&b[n..]).all(|(x, y)| x == y))
}

/// A value made up to stand in for a key: a marker word, a repeated piece,
/// or too few different characters for the length.
fn fake(text: &str) -> bool {
    distinct(text) < (text.len() / 3).clamp(6, 12) || marked(text) || repeats(text)
}

fn aws_word(w: &str) -> bool {
    w.len() == 16
        && w.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn aws(rest: &str) -> Option<usize> {
    let word = run(rest, |b| url_safe(b) || matches!(b, b'+' | b'/'));
    // Access key IDs are base32: no 0, 1, 8 or 9.
    (word.len() == 16
        && word.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7'))
        && !fake(word))
    .then_some(16)
}

fn github_word(w: &str) -> bool {
    w.len() >= 36 && plain(w)
}

fn github(rest: &str) -> Option<usize> {
    let word = run(rest, alnum);
    let real = match word.len() {
        36 => checksum(word),
        // Refresh and longer installation tokens.
        40..=512 => true,
        _ => false,
    };
    (real && !fake(word)).then_some(word.len())
}

/// GitHub and npm end a token with the CRC-32 of the rest in base 62.
fn checksum(word: &str) -> bool {
    let (value, sum) = word.split_at(word.len() - 6);
    sum.as_bytes() == checksum_of(value)
}

fn checksum_of(value: &str) -> [u8; 6] {
    const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut crc = u32::MAX;
    for byte in value.bytes() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    let mut left = !crc;
    let mut wanted = [b'0'; 6];
    for slot in wanted.iter_mut().rev() {
        *slot = DIGITS[(left % 62) as usize];
        left /= 62;
    }
    wanted
}

fn slack(rest: &str) -> Option<usize> {
    let word = run(rest, url_safe);
    let parts: Vec<_> = word.split('-').collect();
    let (value, ids) = parts.split_last()?;
    let id = |s: &&str| (9..=14).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    ((1..=3).contains(&ids.len())
        && ids.iter().all(id)
        && (20..=64).contains(&value.len())
        && plain(value)
        && !fake(value))
    .then_some(word.len())
}

/// Google's browser keys (Firebase, Maps) are written into public pages by
/// design; the config they come in says so.
fn web_key(text: &str, range: &Range<usize>, path: &str) -> bool {
    let near = &text[text.floor_char_boundary(range.start.saturating_sub(400))
        ..text.ceil_char_boundary((range.end + 400).min(text.len()))];
    let near = near.to_ascii_lowercase();
    let path = path.to_ascii_lowercase();
    [
        "firebase",
        "authdomain",
        "messagingsenderid",
        "maps.googleapis",
        "mobilesdk",
        "reversed_client_id",
    ]
    .iter()
    .any(|w| near.contains(w))
        || [
            "firebase",
            "google-services.json",
            "googleservice-info.plist",
        ]
        .iter()
        .any(|w| path.contains(w))
}

fn jwt_word(rest: &str) -> bool {
    let parts: Vec<_> = rest.split('.').collect();
    parts.len() == 3
        && parts[0].len() + 3 >= 10
        && parts[1..].iter().all(|p| p.len() >= 10)
        && parts.iter().all(|p| p.bytes().all(url_safe))
}

/// A signed token that still works: it says when it ends and has not ended,
/// or it is a service role key. A project's `anon` key is public by design,
/// and one without an end or already ended is an example or a leftover.
fn jwt(rest: &str) -> Option<usize> {
    let word = run(rest, |b| url_safe(b) || b == b'.').trim_end_matches('.');
    let parts: Vec<_> = word.split('.').collect();
    let [head, body, signature] = parts[..] else {
        return None;
    };
    let json = |part: &str| -> Option<serde_json::Value> {
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(part)
            .ok()?;
        serde_json::from_slice(&raw).ok()
    };
    let head = json(&["eyJ", head].concat())?;
    let body = json(body)?;
    if head["alg"]
        .as_str()
        .is_none_or(|a| a.eq_ignore_ascii_case("none"))
        || signature.len() < 40
        || fake(signature)
        || body["sub"] == "1234567890"
        || matches!(body["role"].as_str(), Some("anon" | "publishable"))
    {
        return None;
    }
    const YEAR: i64 = 366 * 86_400;
    let now = crate::attention::now();
    let live = body["exp"]
        .as_i64()
        .is_some_and(|t| (now..now + 20 * YEAR).contains(&t));
    (live || body["role"] == "service_role").then_some(word.len())
}

/// The end of a private key block whose body really is one: it decodes, and
/// what it decodes to is a key container of the length it says it has.
/// `text` starts at `-----BEGIN `. A header in code, a shortened body or a
/// made-up one is not a key.
fn private_key(text: &str) -> Option<usize> {
    let head_end = 11 + text[11..].find("-----")? + 5;
    let head = text.get(11..head_end - 5)?;
    if head.len() > 40 || !(head.ends_with("PRIVATE KEY") || head.ends_with("PRIVATE KEY BLOCK")) {
        return None;
    }
    let stop = text[head_end..].find("-----END ").map(|i| head_end + i);
    let raw = &text[head_end..stop.unwrap_or(text.len())];
    // A key inside a string literal has its line breaks escaped.
    let raw = raw.replace("\\r", "\n").replace("\\n", "\n");
    let mut body = String::new();
    let mut locked = false;
    for line in raw.lines() {
        let line = made_up::key_line(line);
        if line.contains(':') {
            locked |= line.contains("ENCRYPTED");
            continue;
        }
        if line.starts_with('=') || line.is_empty() || made_up::secret(line) {
            continue;
        }
        // The word written into a real key can come with other characters. After
        // a key that was cut off, such a line is the text that follows it.
        let marked = stop.is_some() && made_up::named(&line.to_ascii_lowercase());
        let ours = |b| marked && matches!(b, b'-' | b'_' | b'.');
        if line
            .bytes()
            .all(|b| alnum(b) || matches!(b, b'+' | b'/' | b'=') || ours(b))
        {
            body.push_str(line);
        } else if stop.is_some() {
            return None;
        } else {
            break;
        }
    }
    let whole = stop.is_some();
    let short = body.len() <= 64 << 10;
    let bare = short.then(|| made_up::without(&body)).unwrap_or_default();
    let mut bodies = bare.iter().chain([&body]);
    if !bodies.any(|b| key_data(head, b, locked, whole)) {
        return None;
    }
    Some(match stop {
        Some(stop) => text[stop + 9..]
            .find("-----")
            .map_or(text.len(), |i| stop + 9 + i + 5),
        None => text.len(),
    })
}

fn key_data(head: &str, body: &str, locked: bool, whole: bool) -> bool {
    let body = body.trim_end_matches('=');
    if body.len() < 40 || distinct(body) < 16 || repeats(body) {
        return false;
    }
    let body = &body[..body.len() - usize::from(body.len() % 4 == 1)];
    let data = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::RequireNone),
    )
    .decode(body);
    let Ok(data) = data else {
        return false;
    };
    if head.contains("PGP") {
        data[0] & 0x80 != 0 && data.len() >= 64
    } else if data.starts_with(b"openssh-key-v1\0") {
        data.len() >= 100 || !whole
    } else if locked {
        data.len() >= 48
    } else {
        der(&data).is_some_and(|n| {
            if whole {
                n == data.len()
            } else {
                n >= data.len()
            }
        })
    }
}

/// The whole length an ASN.1 sequence says it has.
fn der(data: &[u8]) -> Option<usize> {
    match *data {
        [0x30, n, ..] if n < 0x80 => Some(2 + usize::from(n)),
        [0x30, 0x81, n, ..] => Some(3 + usize::from(n)),
        [0x30, 0x82, a, b, ..] => Some(4 + (usize::from(a) << 8 | usize::from(b))),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
