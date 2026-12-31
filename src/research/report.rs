//! The stored report: the agent's Markdown with the entries of its own source
//! list replaced by a list the host builds. What else stands there stays. Each source says whether the host saw
//! its URL during the run (a search result or an opened page) or only the
//! model reported it. `[n]` citations without a listed source are named.
//! Page bodies never reach this module.
use crate::vault::scrub;
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// The stored report, host source list included. A reader gets it in parts.
pub(crate) const MAX: usize = 1024 * 1024;
const MAX_TITLE: usize = 200;
const MAX_SOURCES: usize = 100;
pub(crate) const REPORTED: &str = "reported by the model";
const SHORTENED: &str = "\n\n*Report shortened to fit 1 MiB.*";

/// A URL the host saw during the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    pub url: String,
    pub title: String,
    /// The page itself was opened or fetched, not only listed in results.
    pub read: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Source {
    pub n: u32,
    pub title: String,
    pub url: String,
    /// The host saw this URL during the run.
    pub observed: bool,
    /// The host saw the page opened or fetched.
    pub read: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Built {
    pub report: String,
    pub sources: Vec<Source>,
    /// `[n]` used in the text with no listed source.
    pub unlisted: Vec<u32>,
}

/// Comparable form of a URL: http(s) only, no fragment, lower-case host
/// without `www.`, no trailing slash. None for anything else.
pub(crate) fn normal(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = url.path().trim_end_matches('/');
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    Some(format!("{host}{path}{query}"))
}

fn heading(line: &str) -> bool {
    let t = line.trim();
    let Some(rest) = t.strip_prefix('#') else {
        let bare = t.trim_matches(|c| c == '*' || c == ':').trim();
        return matches!(bare.to_ascii_lowercase().as_str(), "sources" | "references");
    };
    let name = rest.trim_start_matches('#').trim().trim_end_matches(':');
    matches!(name.to_ascii_lowercase().as_str(), "sources" | "references")
}

/// `1. text`, `1) text`, `[1] text` or `- [1] text`.
fn numbered(line: &str) -> Option<(u32, &str)> {
    let t = line.trim().trim_start_matches(['-', '*']).trim_start();
    let (n, rest) = if let Some(inner) = t.strip_prefix('[') {
        let (n, rest) = inner.split_once(']')?;
        (n, rest)
    } else {
        let end = t.find(|c: char| !c.is_ascii_digit())?;
        let (n, rest) = t.split_at(end);
        (n, rest.strip_prefix(['.', ')'])?)
    };
    if n.is_empty() || n.len() > 3 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((n.parse().ok()?, rest.trim()))
}

/// The first http(s) URL in a list entry, and the link text before it.
fn link(text: &str) -> Option<(String, Url)> {
    if let Some(open) = text.find('[')
        && let Some(close) = text[open..].find("](").map(|i| open + i)
        && let Some(end) = text[close + 2..].find(')').map(|i| close + 2 + i)
    {
        let url = text[close + 2..end].trim();
        if (url.starts_with("http://") || url.starts_with("https://"))
            && let Ok(url) = Url::parse(url)
        {
            return Some((text[open + 1..close].to_owned(), url));
        }
    }
    let start = text.find("https://").or_else(|| text.find("http://"))?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !"<>\"')]".contains(*c))
        .collect();
    let title = text[..start]
        .trim()
        .trim_end_matches([':', '-', '–', '—', '('])
        .trim();
    Some((title.to_owned(), Url::parse(&url).ok()?))
}

/// The report body and the model's numbered sources.
fn split(answer: &str) -> (String, Vec<(u32, String, Url)>) {
    let lines: Vec<&str> = answer.lines().collect();
    let Some(at) = lines.iter().rposition(|l| heading(l)) else {
        return (answer.trim_end().to_owned(), Vec::new());
    };
    let mut listed = Vec::new();
    let mut rest = Vec::new();
    for line in &lines[at + 1..] {
        if let Some((n, text)) = numbered(line)
            && let Some((title, url)) = link(text)
            && listed.len() < MAX_SOURCES
            && listed.iter().all(|(m, _, _)| *m != n)
        {
            listed.push((n, title, url));
        } else {
            rest.push(*line);
        }
    }
    let body = lines[..at].join("\n");
    let rest = rest.join("\n");
    let parts = [body.trim_end(), rest.trim_matches('\n').trim_end()];
    let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    (parts.join("\n\n"), listed)
}

/// Every `[n]` in the text that is not a Markdown link label.
fn citations(body: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while let Some(off) = body[i..].find('[') {
        let start = i + off + 1;
        i = start;
        let Some(len) = body[start..].find(']') else {
            break;
        };
        let inner = &body[start..start + len];
        let after = bytes.get(start + len + 1);
        // `[1, 3]` and `[2][4]` both count; `[text](url)` does not.
        if after != Some(&b'(') {
            for part in inner.split(',') {
                let p = part.trim();
                if (1..=3).contains(&p.len())
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(n) = p.parse::<u32>()
                    && n > 0
                    && !out.contains(&n)
                {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// Title text safe inside `[...]`: one line, no brackets or markup.
fn plain(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !"[]<>`*_|\\".contains(*c))
        .collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = line.len().min(MAX_TITLE);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].to_owned()
}

/// Build the stored report from the agent's answer and what the host saw.
pub(crate) fn build(answer: &str, seen: &[Seen]) -> Built {
    // The runner already scanned the raw answer in the research run's scope.
    let answer = scrub::scrub(answer);
    let (body, listed) = split(&answer);
    let mut sources = Vec::new();
    for (n, title, url) in listed {
        let key = normal(url.as_str());
        let hits: Vec<&Seen> = seen
            .iter()
            .filter(|s| key.is_some() && normal(&s.url) == key)
            .collect();
        let title = hits
            .iter()
            .map(|s| plain(&s.title))
            .find(|t| !t.is_empty())
            .unwrap_or_else(|| plain(&title));
        sources.push(Source {
            n,
            title: if title.is_empty() {
                url.host_str().unwrap_or("Source").to_owned()
            } else {
                title
            },
            url: scrub::scrub_owned(url.to_string()),
            observed: !hits.is_empty(),
            read: hits.iter().any(|s| s.read),
        });
    }
    sources.sort_by_key(|s| s.n);
    let unlisted: Vec<u32> = citations(&body)
        .into_iter()
        .filter(|n| sources.iter().all(|s| s.n != *n))
        .collect();
    let mut tail = String::from("\n\n## Sources\n");
    if sources.is_empty() {
        tail.push_str("\nNo sources were listed.\n");
    }
    for s in &sources {
        let label = if s.observed {
            String::new()
        } else {
            format!(" ({REPORTED})")
        };
        tail.push_str(&format!("\n{}. [{}]({}){label}", s.n, s.title, s.url));
    }
    if !unlisted.is_empty() {
        let list: Vec<String> = unlisted.iter().map(|n| format!("[{n}]")).collect();
        tail.push_str(&format!(
            "\n\nCited without a listed source: {}.",
            list.join(", ")
        ));
    }
    tail.push('\n');
    let room = MAX.saturating_sub(tail.len());
    let mut body = body;
    if body.len() > room {
        let mut end = room.saturating_sub(SHORTENED.len());
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        body.truncate(end);
        body.push_str(SHORTENED);
    }
    let mut report = body + &tail;
    if report.len() > MAX {
        // Only a huge source list can get here; keep the text valid.
        let mut end = MAX;
        while !report.is_char_boundary(end) {
            end -= 1;
        }
        report.truncate(end);
    }
    Built {
        report,
        sources,
        unlisted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(url: &str, title: &str, read: bool) -> Seen {
        Seen {
            url: url.into(),
            title: title.into(),
            read,
        }
    }

    #[test]
    fn urls_compare_without_scheme_www_slash_or_fragment() {
        assert_eq!(
            normal("https://www.Rust-Lang.org/learn/"),
            normal("http://rust-lang.org/learn#top")
        );
        assert_ne!(
            normal("https://a.example/x?v=1"),
            normal("https://a.example/x?v=2")
        );
        assert_eq!(normal("ftp://a.example/"), None);
        assert_eq!(normal("not a url"), None);
    }

    #[test]
    fn citations_are_checked_against_what_the_host_saw() {
        let answer = "Rust 1.100 shipped [1]. It adds X [2, 3]. Unsourced [7].\n\
            See [the book](https://doc.rust-lang.org/book/).\n\n\
            ## Sources\n\
            1. [Announcing Rust 1.100](https://blog.rust-lang.org/2026/11/27/Rust-1.100.0/) - Rust blog, 2026-11-27\n\
            2. [Release notes](https://www.rust-lang.org/learn/) - rust-lang.org\n\
            3) Made up: https://invented.example/page\n\
            garbage line\n\
            [4] [Ignored](javascript:alert(1))\n";
        let built = build(
            answer,
            &[
                seen(
                    "https://blog.rust-lang.org/2026/11/27/Rust-1.100.0/",
                    "Announcing Rust 1.100.0",
                    false,
                ),
                seen("https://rust-lang.org/learn", "Learn Rust", true),
            ],
        );
        let s: Vec<_> = built
            .sources
            .iter()
            .map(|s| (s.n, s.title.as_str(), s.observed, s.read))
            .collect();
        assert_eq!(
            s,
            [
                (1, "Announcing Rust 1.100.0", true, false),
                (2, "Learn Rust", true, true),
                (3, "Made up", false, false),
            ]
        );
        assert_eq!(built.unlisted, [7, 4]);
        assert!(built.report.starts_with("Rust 1.100 shipped [1]."));
        assert!(
            built
                .report
                .contains("\n3. [Made up](https://invented.example/page) (reported by the model)")
        );
        assert!(built.report.contains("Cited without a listed source: [7]"));
        // What is no source entry stays in the text, above the host's list.
        let (text, _) = built.report.split_once("## Sources").unwrap();
        assert!(text.contains("garbage line\n") && text.contains("[4] [Ignored]"));
        // Exactly one Sources section: the host's.
        assert_eq!(built.report.matches("## Sources").count(), 1);
    }

    #[test]
    fn no_list_and_unsafe_titles() {
        let built = build("Answer [1].", &[]);
        assert!(built.sources.is_empty() && built.unlisted == [1]);
        assert!(built.report.contains("No sources were listed."));
        let built = build(
            "A [1].\n\n**Sources:**\n- [1] [<img src=x>](https://a.example/p)\n",
            &[],
        );
        assert_eq!(built.sources[0].title, "img src=x");
        assert!(!built.report.contains('<'));
    }

    #[test]
    fn a_conclusion_below_the_sources_stays() {
        let built = build(
            "Findings [1].\n\n## Sources\n1. [A](https://a.example/)\n\n## Conclusion\nTake the first one.\n",
            &[],
        );
        assert_eq!(built.sources.len(), 1);
        assert!(
            built
                .report
                .starts_with("Findings [1].\n\n## Conclusion\nTake the first one.\n\n## Sources")
        );
        // More entries than the list holds stay as text.
        let list: String = (1..=MAX_SOURCES + 1)
            .map(|n| format!("{n}. [S{n}](https://a.example/{n})\n"))
            .collect();
        let built = build(&format!("Text.\n\n## Sources\n{list}"), &[]);
        assert_eq!(built.sources.len(), MAX_SOURCES);
        assert!(built.report.contains("[S101](https://a.example/101)"));
    }

    #[test]
    fn reports_fit_1_mib_and_drop_vault_values() {
        let secret = "sk-test-research-0123456789abcdef";
        let needles = scrub::Needles::new([secret]);
        let answer = format!(
            "{}\n\n## Sources\n1. [A](https://a.example/)\n",
            "x".repeat(MAX)
        );
        let built = build(&answer, &[]);
        assert!(built.report.len() <= MAX);
        assert!(built.report.contains(SHORTENED.trim()));
        assert!(
            built
                .report
                .ends_with("1. [A](https://a.example/) (reported by the model)\n")
        );
        // The process-wide scrubber is exercised by the integration test;
        // here only the needle form is checked.
        assert!(!needles.scrub(&format!("key {secret}")).contains(secret));
    }
}
