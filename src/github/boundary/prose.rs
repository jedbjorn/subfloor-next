//! Files people read: Markdown and plain text. The host puts the stand-ins
//! into these itself, in the candidate and before review, so REV approves
//! what is pushed. In code, tests and settings a blind change can break
//! something: that is DEV's work.
use super::{Checker, Finding};
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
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

fn prose(place: &str) -> bool {
    let lower = place.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    if parts.iter().any(|dir| TESTS.contains(dir)) {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, "md" | "markdown" | "rst" | "adoc")) => true,
        // Plain text that a program reads.
        Some((stem, "txt")) => !["requirements", "constraints", "cmakelists", "robots"]
            .iter()
            .any(|w| stem.contains(w)),
        Some(_) => false,
        None => matches!(
            name,
            "authors"
                | "changelog"
                | "contributing"
                | "contributors"
                | "license"
                | "notice"
                | "readme"
        ),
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

/// Whether the host replaces this one itself.
pub(super) async fn ours(root: &Path, finding: &Finding) -> bool {
    finding.stand_in.is_some()
        && finding.line.is_some()
        && read(root, &finding.place).await.is_some()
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
        let lines: HashSet<usize> = findings.iter().filter_map(|f| f.line).collect();
        let stand_ins: HashMap<&str, &str> = findings
            .iter()
            .filter_map(|f| Some((f.digest.as_deref()?, f.stand_in.as_deref()?)))
            .collect();
        let mut out = String::with_capacity(text.len());
        let (mut done, mut line, mut counted) = (0, 1, 0);
        for hit in checker.matches(&text, &place) {
            line += text[counted..hit.range.start].matches('\n').count();
            counted = hit.range.start;
            let last = line + text[hit.range.clone()].matches('\n').count();
            // Unchanged lines stay as GitHub has them.
            let added = (line..=last).any(|n| lines.contains(&n));
            let stand_in = hit.digest.as_deref().and_then(|d| stand_ins.get(d));
            if let Some(stand_in) = stand_in.filter(|_| added && hit.range.start >= done) {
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
        for place in [
            "README.md",
            "docs/Set-up.markdown",
            "notes.txt",
            "LICENSE",
            "a/b.rst",
        ] {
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
        ] {
            assert!(!prose(place), "{place}");
        }
    }
}
