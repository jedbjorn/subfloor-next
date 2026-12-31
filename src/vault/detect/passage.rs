//! The line around one find, for the person who decides what it was. The
//! value never enters: a passage is put together from what stands before it
//! and holds its length alone. Nothing is masked here. A part is shown when
//! there is no doubt about it, and left out as `…` when there is any.
use super::{super::scrub, issuers};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE},
};
use std::{collections::HashSet, ops::Range};

/// The find sits between `before` and `after`. Its length is in characters.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Passage {
    before: String,
    length: usize,
    after: String,
}

/// A longer line is not shown.
const LINE: usize = 160;
/// Bytes read at most of the find's own line, on each side.
const REACH: usize = 2048;
/// Words shown at most before the name.
const WORDS: usize = 6;
/// A larger value (a key block cut off with its text) gets no passage.
const LARGE: usize = 64 << 10;
const LEFT_OUT: &str = "…";

/// Every secret the detectors know in `text`, vault values included, in
/// order and without overlaps.
pub(super) fn secrets(text: &str) -> Vec<Range<usize>> {
    let mut found: Vec<_> = super::detect(text).into_iter().map(|h| h.range).collect();
    found.extend(scrub::current().hits(text).into_iter().map(|(r, _)| r));
    found.extend(issuers::real(text, "").into_iter().map(|(_, r)| r));
    found.extend(issuers::like(text));
    found.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for r in found {
        match out.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// The passage around `hit`; `secrets` are those of the whole text.
pub(super) fn around(text: &str, hit: &Range<usize>, secrets: &[Range<usize>]) -> Option<Passage> {
    let value = text[hit.clone()].trim();
    // Inside another secret, even the name is a part of that one.
    let inside = |r: &Range<usize>| r.start < hit.start && hit.start < r.end;
    if value.is_empty() || value.len() > LARGE || secrets.iter().any(inside) {
        return None;
    }
    let forms = forms(value);
    let doubt = |line: Range<usize>| {
        let first = secrets.partition_point(|r| r.end <= line.start);
        secrets.get(first).is_some_and(|r| r.start < line.end)
            || doubtful(&text[line.clone()])
            || shares(&forms, &text[line])
    };

    let low = text.floor_char_boundary(hit.start.saturating_sub(REACH));
    let line = text[low..hit.start].rfind('\n').map(|i| low + i + 1);
    let above = line.filter(|at| *at > 1).map(|at| {
        let end = at - 1;
        let low = text.floor_char_boundary(end.saturating_sub(LINE + 1));
        let start = text[low..end].rfind('\n').map_or(low, |i| low + i + 1);
        start..end
    });
    let line = line.unwrap_or(low);
    let (name, key) = name(&text[line..hit.start]);
    let (name, key) = (line + name, line + key);
    if shares(&forms, &text[line..name]) {
        return None;
    }
    // A line that names a secret can have it on the next one.
    let asked = |at: usize| {
        let low = text.floor_char_boundary(at.saturating_sub(REACH));
        let before = text[low..at].trim_end();
        telling(before.rsplit('\n').next().unwrap_or_default())
    };

    let mut before = String::new();
    if let Some(above) = above.filter(|r| !text[r.clone()].trim().is_empty()) {
        let hidden = asked(above.start) || doubt(above.clone());
        before += if hidden {
            LEFT_OUT
        } else {
            text[above].trim_end()
        };
        before.push('\n');
    }
    let lead = &text[line..name];
    let hidden = !lead.trim().is_empty() && (asked(line) || doubt(line..name));
    let spaced = lead.is_empty() || lead.ends_with([' ', '\t', '"', '\'', '`', '{', '(', '[']);
    let glued = lead.split_whitespace().next_back().unwrap_or_default();
    let glued = !lead.ends_with(char::is_whitespace) && telling(glued);
    // The name in full, or the detector's own word for it, or nothing.
    let whole = &text[name..key];
    let clear = !glued
        && spaced
        && (!hidden || telling(&text[name..hit.start]))
        && !(mixed(whole) || shares(&forms, whole));
    if hidden || (!clear && name < hit.start) {
        before += LEFT_OUT;
        if hidden && clear && lead.ends_with(char::is_whitespace) {
            before.push(' ');
        }
    } else {
        let words: Vec<_> = lead.split_whitespace().collect();
        match words.len().checked_sub(WORDS) {
            Some(more) if more > 0 => {
                before += LEFT_OUT;
                before += &lead[super::offset(lead, words[more])..];
            }
            _ => before += lead,
        }
    }
    before += &text[if clear { name } else { key }..hit.start];

    let high = text.ceil_char_boundary((hit.end + REACH).min(text.len()));
    let end = text[hit.end..high].find('\n').map(|i| hit.end + i);
    let rest = text[hit.end..end.unwrap_or(high)].trim();
    let mut after = String::new();
    if !rest.is_empty() {
        after += LEFT_OUT;
    }
    if let Some(start) = end.map(|e| e + 1) {
        let high = text.ceil_char_boundary((start + LINE + 1).min(text.len()));
        let below = start..text[start..high].find('\n').map_or(high, |i| start + i);
        if !text[below.clone()].trim().is_empty() {
            after.push('\n');
            // A value that ends with its line may go on in this one.
            let wrapped = !rest.contains(char::is_alphabetic);
            after += if wrapped || telling(rest) || doubt(below.clone()) {
                LEFT_OUT
            } else {
                text[below].trim_end()
            };
        }
    }
    let shown = format!("{before}\n{after}");
    let tight = plain(&shown);
    let known = scrub::current().any(|needle| {
        let needle = plain(needle);
        !needle.is_empty() && tight.contains(&needle)
    });
    (!known && super::detect(&shown).is_empty()).then(|| Passage {
        before,
        length: value.chars().count(),
        after,
    })
}

impl Passage {
    /// Before it is sent: a value may have entered the vault since.
    pub(crate) fn scrub(place: &mut serde_json::Value) {
        for side in ["before", "after"] {
            if let Some(text) = place["passage"][side].as_str() {
                place["passage"][side] = scrub::scrub(text).into_owned().into();
            }
        }
    }
}

/// Where the name right before the find starts (`job_token` in
/// `--job_token="`), and the detector's own word at its end (`token`). Both
/// are the end of `lead` when there is none.
fn name(lead: &str) -> (usize, usize) {
    let quotes = [' ', '"', '\'', '\\'];
    let Some(left) = lead.trim_end_matches(quotes).strip_suffix(['=', ':']) else {
        return (lead.len(), lead.len());
    };
    let left = left.trim_end_matches(quotes);
    let name = left
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"_-.".contains(c))
        .next()
        .unwrap_or_default();
    if name.is_empty() {
        return (lead.len(), lead.len());
    }
    let lower = name.to_ascii_lowercase();
    let word = super::KEYS
        .iter()
        .filter(|k| lower.ends_with(**k))
        .map(|k| k.len())
        .max();
    (
        left.len() - name.len(),
        word.map_or(lead.len(), |n| left.len() - n),
    )
}

/// Words that say a secret is near, in any case and inside longer words. A
/// test that passed says nothing of the kind.
fn telling(text: &str) -> bool {
    let names = [
        "pass", "pwd", "pw", "secret", "token", "key", "auth", "bearer", "cred", "cookie",
    ];
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !["passed", "passes", "passing"].contains(word))
        .any(|word| names.iter().any(|name| word.contains(name)))
}

/// Twelve characters or more that are not one plain word.
fn mixed(word: &str) -> bool {
    word.chars().nth(11).is_some()
        && word.contains(char::is_alphanumeric)
        && word
            .chars()
            .any(|c| !c.is_alphabetic() && !"_-".contains(c))
}

/// Whether a line may hold a secret of its own.
fn doubtful(line: &str) -> bool {
    let line = line.trim_end_matches('\r');
    // Terminal codes, and characters that show as nothing or turn the text.
    let unseen = |c: char| {
        (c.is_control() && c != '\t')
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    line.len() > LINE
        || telling(line)
        || line.contains(unseen)
        || line.split_whitespace().any(suspect)
}

/// Whether one word could be a secret or a code: anything but plain words,
/// also joined to a path or a test name, and small numbers.
fn suspect(word: &str) -> bool {
    let word = word.trim_end_matches([':', ',', '.']);
    let digits = word.chars().filter(|c| c.is_numeric()).count();
    let joined = |c: char| c.is_alphabetic() || "_/.".contains(c);
    // Base64 without a digit still turns from small to capital letters.
    let coded = |run: &str| {
        let turn = |w: &&[u8]| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase();
        run.len() > 24 || (run.len() >= 8 && run.as_bytes().windows(2).filter(turn).count() > 1)
    };
    digits > 3
        || (digits > 0 && word.contains(char::is_alphabetic))
        || word.contains(|c| "!@#$%^&*\\".contains(c))
        || (word.chars().nth(11).is_some() && !word.chars().all(joined))
        || (word.len() > 2 && word.ends_with('=') && !word.starts_with('='))
        || word.split(|c: char| !c.is_ascii_alphabetic()).any(coded)
}

/// Letters and digits alone, in lower case: what is left of a value that was
/// wrapped, quoted, colored or numbered.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The ways a value can stand in a text, in lower case.
fn forms(value: &str) -> Vec<String> {
    let percent = |all: bool| -> String {
        let code = |b: u8| match b {
            b if !all && b.is_ascii_alphanumeric() => char::from(b).to_string(),
            b => format!("%{b:02x}"),
        };
        value.bytes().map(code).collect()
    };
    let mut forms = vec![
        value.to_owned(),
        plain(value),
        percent(false),
        percent(true),
    ];
    // Base64 of a text that holds the value after 0, 1 or 2 more bytes:
    // only the characters the value alone decides.
    for skip in 0..3 {
        let bytes = [&[0; 2][..skip], value.as_bytes()].concat();
        let first = [0, 2, 3][skip];
        let last = bytes.len() * 8 / 6;
        for engine in [&STANDARD, &URL_SAFE] {
            let code = engine.encode(&bytes);
            forms.push(code[first.min(last)..last].to_owned());
        }
    }
    forms.iter().map(|f| f.to_lowercase()).collect()
}

/// Whether `text` holds four characters in a row of any form.
fn shares(forms: &[String], text: &str) -> bool {
    let size = forms[0].len().clamp(1, 4);
    let (lower, plain) = (text.to_lowercase(), plain(text));
    let there: HashSet<&[u8]> = [&lower, &plain]
        .into_iter()
        .flat_map(|t| t.as_bytes().windows(size))
        .collect();
    forms
        .iter()
        .any(|form| form.as_bytes().windows(size).any(|w| there.contains(w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::detect::{PRIVATE_KEY, detect, shapes};

    /// Before and after of the find that is `value`. No four characters of it
    /// are left in any form, except in the detector's word right before it.
    fn view(text: &str, value: &str) -> Option<(String, String)> {
        let hit = detect(text)
            .into_iter()
            .find(|h| &text[h.range.clone()] == value)
            .expect("the value is found");
        let p = around(text, &hit.range, &secrets(text))?;
        assert_eq!(p.length, value.chars().count());
        let own = p.before.len() - p.before.rsplit('\n').next().unwrap().len();
        let (above, line) = p.before.split_at(own);
        let line = &line[..name(line).1];
        for part in [above, line, &p.after] {
            assert!(!shares(&forms(value), part), "a piece is left");
        }
        Some((p.before, p.after))
    }

    fn sample() -> String {
        ["Winter", "Garden", "4711"].concat()
    }

    fn is(text: &str, before: &str, after: &str) {
        let seen = view(text, &sample());
        assert_eq!(seen, Some((before.into(), after.into())));
    }

    #[test]
    fn the_name_stays_and_nothing_after_the_value_does() {
        let v = sample();
        is(&format!("password={v}"), "password=", "");
        is(
            &format!("one\ntwo\nrun it --password={v} --host db\nfour\nfive\n"),
            "two\nrun it --password=",
            "…\nfour",
        );
        is(
            &format!("say \"password\": \"{v}\" x"),
            "say \"password\": \"",
            "…",
        );
        is(
            &format!("a\r\ndb_password={v} x\r\nb c\r\nd"),
            "a\ndb_password=",
            "…\nb c",
        );
        is(&format!("password: {v} second third"), "password: ", "…");
        is(
            &format!("AssertionError: 5 passed job_token={v}"),
            "AssertionError: 5 passed job_token=",
            "",
        );
        // A few words only, and none when one of them is in doubt.
        is(
            &format!("a b c d e f g h job_token={v}"),
            "…c d e f g h job_token=",
            "",
        );
        is(&format!("a --pw word b job_token={v}"), "… job_token=", "");
        is(
            &format!("{} job_token={v}", "é ".repeat(3000)),
            "… job_token=",
            "",
        );
        is(
            &format!("x {{'pw':'word','job_token':'{v}'"),
            "…token':'",
            "…",
        );
        is(&format!("0815summerharbourtoken={v}"), "…token=", "");
        is(&format!("\u{1b}[31mpassword={v} \0"), "…31mpassword=", "…");
        // The name belongs to another secret, or the line repeats the value.
        for text in [
            format!("password=stage123token={v}"),
            format!("echo {v} password={v}"),
            format!("last 4711 password={v}"),
            format!("echo {} password={v}", STANDARD.encode(&v)),
            format!("echo W-i-n-t-e-r password={v}"),
        ] {
            assert_eq!(view(&text, &v), None, "{text}");
        }
    }

    #[test]
    fn a_neighbour_in_doubt_is_left_out() {
        let v = sample();
        let other = ["Summer", "Harbour", "0815"].concat();
        let issuer = format!("{}_{}", "ghp", "Ab3".repeat(12));
        let encoded = |text: &str| STANDARD.encode(text);
        for line in [
            // Names.
            format!("DB_PASS={other}"),
            "mysql --password word".into(),
            "<password>word</password>".into(),
            "set -x DB_PASSWORD word".into(),
            "-pw word".into(),
            "{\\\"api_key\\\":\\\"word\\\"}".into(),
            "Authorization: Basic word".into(),
            "postgres://app:word@db".into(),
            // Words and codes.
            other.clone(),
            "word-with-parts".into(),
            "summer08".into(),
            ["admin Tr0ub", "4d&3"].concat(),
            "mysql -u root -phunter2".into(),
            "admin hunter!".into(),
            "pin 4812".into(),
            "passed --pass word".into(),
            "passing_token word".into(),
            "a%2Fb".into(),
            encoded("ab cd"),
            encoded("harbour"),
            issuer,
            "un\u{200b}seen".into(),
            "\u{1b}[31mred".into(),
            "long ".repeat(40),
            // The value, whole, in part and in other forms.
            v.clone(),
            format!("echo {} | base64 -d", encoded(&v)),
            format!("x{}", &encoded(&format!("a{v}"))[4..9]),
            v[..5].into(),
            v.to_uppercase(),
            "last four 4711".into(),
            "Win | ter".into(),
            "Wi + nt".into(),
            "1 W 2 i 3 n t e r".into(),
            "nter Gard".into(),
        ] {
            is(&format!("{line}\npassword={v} x"), "…\npassword=", "…");
            is(&format!("password={v} x\n{line}"), "password=", "…\n…");
        }
        // Ordinary lines stay.
        for line in [
            "error: no route",
            "cat .env",
            "src/runner/drive/steps.rs",
            "AssertionError: not equal",
            "test_login_rejects_strangers ... ok",
            "5 passed, 120 skipped.",
            "all passing, one passes",
        ] {
            let before = format!("{line}\npassword=");
            is(&format!("{line}\npassword={v} x"), &before, "…");
            is(
                &format!("password={v} x\n{line}"),
                "password=",
                &format!("…\n{line}"),
            );
        }
        // Asked for on one line, given on the next.
        is(&format!("New password\nword\ntoken={v}"), "…\ntoken=", "");
        is(&format!("token={v} password:\nword"), "token=", "…\n…");
    }

    #[test]
    fn a_wrapped_value_hides_the_next_line() {
        let v = sample();
        for end in ["", " |", " +", "\"", " \\", "  12"] {
            for next in ["more words", "| more", "2 more"] {
                let text = format!("password={v}{end}\n{next}");
                let after = if end.is_empty() { "\n…" } else { "…\n…" };
                is(&text, "password=", after);
            }
        }
    }

    #[test]
    fn a_key_block_is_one_find_over_many_lines() {
        let block = |n| {
            format!(
                "-----BEGIN {0} KEY-----\n{1}\n-----END {0} KEY-----",
                "PRIVATE",
                "MIIBexample0\n".repeat(n)
            )
        };
        let text = format!("cat id\n{}\ndone", block(5));
        let (rule, range) = shapes(&text).remove(0);
        assert_eq!((rule, &text[range]), (PRIVATE_KEY, block(5).as_str()));
        let seen = view(&text, &block(5));
        assert_eq!(seen, Some(("cat id\n".into(), "\n…".into())));
        assert_eq!(view(&block(9000), &block(9000)), None);
    }
}
