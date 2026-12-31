//! The stored report: the agent's Markdown and, below it, the sources it gave
//! with the `source` tool, as a list the host builds. Each source says whether the host saw
//! its URL during the run (a search result or an opened page) or only the
//! model reported it. `[n]` citations without a listed source are named.
//! Page bodies never reach this module.
use crate::vault::scrub;
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// The stored report, host source list included. A reader gets it in parts.
pub(crate) const MAX: usize = 1024 * 1024;
const MAX_TITLE: usize = 200;
pub(super) const MAX_SOURCES: usize = 100;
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

/// A source the agent gave for its `[n]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub n: u32,
    pub title: String,
    pub url: Url,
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

/// Build the stored report from the agent's answer, its sources and what the
/// host saw.
pub(crate) fn build(answer: &str, listed: &[Listed], seen: &[Seen]) -> Built {
    // The runner already scanned the raw answer in the research run's scope.
    let answer = scrub::scrub(answer);
    let body = answer.trim_end().to_owned();
    let mut sources = Vec::new();
    for Listed { n, title, url } in listed {
        let key = normal(url.as_str());
        let hits: Vec<&Seen> = seen
            .iter()
            .filter(|s| key.is_some() && normal(&s.url) == key)
            .collect();
        let title = hits
            .iter()
            .map(|s| plain(&s.title))
            .find(|t| !t.is_empty())
            .unwrap_or_else(|| plain(&scrub::scrub(title)));
        sources.push(Source {
            n: *n,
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

    fn listed(n: u32, title: &str, url: &str) -> Listed {
        Listed {
            n,
            title: title.into(),
            url: Url::parse(url).unwrap(),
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
            See [the book](https://doc.rust-lang.org/book/).\n";
        let built = build(
            answer,
            &[
                listed(
                    2,
                    "Release notes - rust-lang.org",
                    "https://www.rust-lang.org/learn/",
                ),
                listed(
                    1,
                    "Announcing Rust 1.100",
                    "https://blog.rust-lang.org/2026/11/27/Rust-1.100.0/",
                ),
                listed(3, "Made up", "https://invented.example/page"),
            ],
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
        assert_eq!(built.unlisted, [7]);
        assert!(built.report.starts_with("Rust 1.100 shipped [1]."));
        assert!(
            built
                .report
                .contains("\n3. [Made up](https://invented.example/page) (reported by the model)")
        );
        assert!(built.report.contains("Cited without a listed source: [7]"));
    }

    #[test]
    fn no_source_and_unsafe_titles() {
        let built = build("Answer [1].", &[], &[]);
        assert!(built.sources.is_empty() && built.unlisted == [1]);
        assert!(built.report.contains("No sources were listed."));
        let page = listed(1, "<img src=x>", "https://a.example/p");
        let built = build("A [1].", &[page], &[]);
        assert_eq!(built.sources[0].title, "img src=x");
        assert!(!built.report.contains('<'));
    }

    // A list in the report is text like any other: it lists nothing.
    #[test]
    fn sources_written_in_the_report_are_only_words() {
        let answer =
            "Findings [1].\n\n## Sources\n1. [A](https://a.example/)\n\n## Conclusion\nTake it.\n";
        let built = build(answer, &[], &[]);
        assert!(built.sources.is_empty() && built.unlisted == [1]);
        assert!(built.report.starts_with(answer.trim_end()));
    }

    #[test]
    fn reports_fit_1_mib_and_drop_vault_values() {
        let secret = "sk-test-research-0123456789abcdef";
        let needles = scrub::Needles::new([secret]);
        let page = listed(1, "A", "https://a.example/");
        let built = build(&"x".repeat(MAX), &[page], &[]);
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
