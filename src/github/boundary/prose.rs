//! Files people read: Markdown and plain text. The host puts the stand-ins
//! into these itself, in the candidate and before review, so REV approves
//! what is pushed. In code, tests and settings a blind change can break
//! something: that is DEV's work. So is a licence, whose words are not ours
//! to change, and an admin's word inside a command, a link or a name.
use super::{Checker, Finding, What, private};
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::{Path, PathBuf},
};

/// Folders whose texts a test may compare to the letter.
const TESTS: &[&str] = &[
    "__snapshots__",
    "__tests__",
    "fixtures",
    "golden",
    "snapshots",
    "test",
    "testdata",
    "tests",
];

/// Files that say who holds which right.
const LEGAL: &[&str] = &[
    "authors",
    "contributors",
    "copying",
    "copyright",
    "licence",
    "license",
    "maintainers",
    "notice",
];

fn prose(place: &str) -> bool {
    let lower = place.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    if parts.iter().any(|dir| TESTS.contains(dir)) || LEGAL.iter().any(|w| name.starts_with(w)) {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, "md" | "markdown" | "rst" | "adoc")) => true,
        // Plain text that a program reads.
        Some((stem, "txt")) => !["requirements", "constraints", "cmakelists", "robots"]
            .iter()
            .any(|w| stem.contains(w)),
        Some(_) => false,
        None => matches!(name, "changelog" | "contributing" | "readme"),
    }
}

/// The text of a prose file in this worktree, if the host can change it.
async fn read(root: &Path, place: &str) -> Option<(PathBuf, String)> {
    if !prose(place) {
        return None;
    }
    let path = root.join(place);
    // Never through a link, out of the worktree.
    let real = tokio::fs::canonicalize(&path).await.ok()?;
    if real != tokio::fs::canonicalize(root).await.ok()?.join(place) || !real.is_file() {
        return None;
    }
    let text = String::from_utf8(tokio::fs::read(&real).await.ok()?).ok()?;
    Some((real, text))
}

/// Whether a word at `range` is code or part of a name there: a command in
/// backticks or a fence, a link, a path, a package. Other words may depend on
/// how it is spelled.
fn named(text: &str, fences: &[usize], range: &Range<usize>) -> bool {
    let (head, tail) = (&text[..range.start], &text[range.end..]);
    let joins = |c: char| c.is_alphanumeric() || "/\\@_-=:#~".contains(c);
    let next = tail.trim_start_matches(['.', ':']);
    let line = head.rfind('\n').map_or(0, |i| i + 1);
    head.ends_with(|c: char| joins(c) || c == '.')
        || tail.starts_with(|c: char| joins(c) && c != ':')
        || (next.len() < tail.len() && next.starts_with(joins))
        || head[line..].matches('`').count() % 2 == 1
        || fences.partition_point(|at| *at < range.start) % 2 == 1
}

/// Where each line starts that opens or closes a block of code.
fn fences(text: &str) -> Vec<usize> {
    let mut at = 0;
    let mut found = Vec::new();
    for line in text.split_inclusive('\n') {
        if ["```", "~~~"]
            .iter()
            .any(|f| line.trim_start().starts_with(f))
        {
            found.push(at);
        }
        at += line.len();
    }
    found
}

/// The findings the host replaces itself, then the others.
pub(super) async fn split(
    root: &Path,
    checker: &Checker,
    findings: Vec<Finding>,
) -> (Vec<Finding>, Vec<Finding>) {
    // By file: the line and digest of each detail there, and whether the
    // host can change every one of its kind on that line.
    let mut files = HashMap::<String, HashMap<(usize, String), bool>>::new();
    let (mut ours, mut left) = (Vec::new(), Vec::new());
    for finding in findings {
        let (Some(line), Some(digest), Some(_)) =
            (finding.line, &finding.digest, &finding.stand_in)
        else {
            left.push(finding);
            continue;
        };
        if !files.contains_key(&finding.place) {
            let found = match read(root, &finding.place).await {
                Some((_, text)) => able(checker, &finding.place, &text),
                None => HashMap::new(),
            };
            files.insert(finding.place.clone(), found);
        }
        if files[&finding.place].get(&(line, digest.clone())) == Some(&true) {
            ours.push(finding);
        } else {
            left.push(finding);
        }
    }
    (ours, left)
}

fn able(checker: &Checker, place: &str, text: &str) -> HashMap<(usize, String), bool> {
    let mut found = HashMap::new();
    let fences = fences(text);
    let (mut line, mut counted) = (1, 0);
    for hit in checker.matches(text, place) {
        line += text[counted..hit.range.start].matches('\n').count();
        counted = hit.range.start;
        let last = line + text[hit.range.clone()].matches('\n').count();
        let (What::Detail(kind, _), Some(digest)) = (&hit.what, hit.digest) else {
            continue;
        };
        let able = *kind != private::WORD || !named(text, &fences, &hit.range);
        for line in line..=last {
            *found.entry((line, digest.clone())).or_insert(true) &= able;
        }
    }
    found
}

/// Put the stand-ins into the lines the findings name. What was replaced.
pub(super) async fn replace(
    root: &Path,
    checker: &Checker,
    findings: Vec<Finding>,
) -> Result<Vec<Finding>> {
    let mut files: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
    for finding in findings {
        files
            .entry(finding.place.clone())
            .or_default()
            .push(finding);
    }
    let mut replaced = Vec::new();
    for (place, findings) in files {
        let Some((path, text)) = read(root, &place).await else {
            continue;
        };
        // Unchanged lines stay as GitHub has them.
        let stand_ins: HashMap<(usize, &str), &str> = findings
            .iter()
            .filter_map(|f| Some(((f.line?, f.digest.as_deref()?), f.stand_in.as_deref()?)))
            .collect();
        let mut out = String::with_capacity(text.len());
        let (mut done, mut line, mut counted) = (0, 1, 0);
        for hit in checker.matches(&text, &place) {
            line += text[counted..hit.range.start].matches('\n').count();
            counted = hit.range.start;
            let last = line + text[hit.range.clone()].matches('\n').count();
            let stand_in = hit
                .digest
                .as_deref()
                .and_then(|d| (line..=last).find_map(|n| stand_ins.get(&(n, d))));
            if let Some(stand_in) = stand_in.filter(|_| hit.range.start >= done) {
                out.push_str(&text[done..hit.range.start]);
                out.push_str(stand_in);
                done = hit.range.end;
            }
        }
        if done == 0 {
            continue;
        }
        out.push_str(&text[done..]);
        tokio::fs::write(&path, out).await?;
        replaced.extend(findings);
    }
    Ok(replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_people_read_is_the_hosts_to_change() {
        for place in ["README.md", "docs/Set-up.markdown", "notes.txt", "a/b.rst"] {
            assert!(prose(place), "{place}");
        }
        for place in [
            "src/main.rs",
            "config.toml",
            "Dockerfile",
            ".env.example",
            "requirements-dev.txt",
            "CMakeLists.txt",
            "tests/expected.txt",
            "src/__snapshots__/a.md",
            "page.mdx",
            "LICENSE",
            "LICENSE-MIT.md",
            "NOTICE.txt",
            "docs/COPYING",
        ] {
            assert!(!prose(place), "{place}");
        }
    }
}
