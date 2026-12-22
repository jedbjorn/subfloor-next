//! Server DevOps across projects: cancel the owner's own work by the handle
//! the host listed, and one bounded look at a project's repository through
//! fixed Git queries. No file contents, diffs or other members' text.
use super::*;
use std::path::Path;

/// Commits a repository read lists.
const COMMITS: usize = 5;

impl Session<'_> {
    pub(super) async fn cancel_work(&mut self, handle: &str, handles: &Handles) -> Api<()> {
        let work = handles
            .work
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, w)| w)
            .ok_or_else(|| bad("Choose work from the current server picture."))?;
        if !work.own {
            return Err(conflict(
                "Only the member who started this work can cancel it. Ask them in the project.",
            ));
        }
        drop(self.begin(None).await?);
        crate::api::cancel_run(self.app, LOCAL, work.run).await?;
        self.note(&format!(
            "Cancelled {handle} in {}. Running work stops at its next safe point.",
            json!(work.project)
        ))
        .await
    }

    pub(super) async fn read_repo(&mut self, k: &Known) -> Api<()> {
        let folder = v1::place(self.app, &k.path, v1::Use::Project)?;
        drop(self.begin(None).await?);
        let receipt = repository(&folder, &k.name).await;
        self.note(&receipt).await
    }
}

fn clean(text: &str, limit: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(limit)
        .collect();
    crate::vault::detect::seen(
        crate::vault::detect::At::new("devops", crate::vault::detect::Direction::Host),
        &text,
    );
    crate::vault::scrub::scrub_owned(text.trim().to_owned())
}

/// Branch, upstream distance, a count of changes and the last commit
/// subjects, from fixed read-only Git queries.
async fn repository(folder: &Path, name: &str) -> String {
    let status = v1::query(
        folder,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--no-renames",
            "--untracked-files=normal",
            "--ignore-submodules=all",
        ],
        4 * 1024 * 1024,
    )
    .await;
    let Some(status) = status else {
        return format!(
            "{} at {} isn't a Git repository Git could read.",
            json!(name),
            v1::shown(folder)
        );
    };
    let summary = Status::parse(&status);
    let mut receipt = format!(
        "Repository of {} at {}: {}.",
        json!(name),
        v1::shown(folder),
        summary.describe()
    );
    let log = v1::query(
        folder,
        &[
            "-c",
            "log.showSignature=false",
            "log",
            &format!("-n{COMMITS}"),
            "--no-color",
            "--format=%h%x09%cr%x09%s",
            "HEAD",
            "--",
        ],
        64 * 1024,
    )
    .await
    .unwrap_or_default();
    let commits: Vec<_> = log
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(format!(
                "- {} ({}): {}",
                clean(parts.next()?, 12),
                clean(parts.next()?, 24),
                clean(parts.next().unwrap_or_default(), 100)
            ))
        })
        .collect();
    if commits.is_empty() {
        receipt.push_str(" No commits yet.");
    } else {
        receipt.push_str("\nRecent commits:\n");
        receipt.push_str(&commits.join("\n"));
    }
    receipt
}

#[derive(Default, Debug, PartialEq)]
struct Status {
    branch: Option<String>,
    upstream: Option<String>,
    ahead: i64,
    behind: i64,
    changed: usize,
    untracked: usize,
    conflicted: usize,
}

impl Status {
    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for entry in text.split('\0') {
            if let Some(head) = entry.strip_prefix("# branch.head ") {
                s.branch = (head != "(detached)").then(|| clean(head, 80));
            } else if let Some(up) = entry.strip_prefix("# branch.upstream ") {
                s.upstream = Some(clean(up, 80));
            } else if let Some(ab) = entry.strip_prefix("# branch.ab ") {
                let mut parts = ab.split(' ');
                s.ahead = parts
                    .next()
                    .and_then(|a| a.trim_start_matches('+').parse().ok())
                    .unwrap_or(0);
                s.behind = parts
                    .next()
                    .and_then(|b| b.trim_start_matches('-').parse().ok())
                    .unwrap_or(0);
            } else if entry.starts_with("1 ") || entry.starts_with("2 ") {
                s.changed += 1;
            } else if entry.starts_with("u ") {
                s.conflicted += 1;
            } else if entry.starts_with("? ") {
                s.untracked += 1;
            }
        }
        s
    }

    fn describe(&self) -> String {
        let mut parts = vec![match &self.branch {
            Some(b) => format!("on {b}"),
            None => "detached HEAD".into(),
        }];
        match &self.upstream {
            Some(up) => parts.push(format!(
                "tracking {up}, {} ahead and {} behind",
                self.ahead, self.behind
            )),
            None => parts.push("no upstream".into()),
        }
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        parts.push(if self.changed + self.untracked + self.conflicted == 0 {
            "clean".into()
        } else {
            format!(
                "{}, {} and {}",
                plural(self.changed, "changed file", "changed files"),
                plural(self.untracked, "untracked file", "untracked files"),
                plural(self.conflicted, "conflict", "conflicts")
            )
        });
        parts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_counts_and_names_the_branch() {
        let text = "# branch.oid 0123\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
                    1 .M N... 100644 100644 100644 a b notes.txt\0? new.txt\0? other.txt\0u UU N... x\0";
        let s = Status::parse(text);
        assert_eq!(
            s.describe(),
            "on main, tracking origin/main, 2 ahead and 1 behind, 1 changed file, 2 untracked files and 1 conflict"
        );
        let detached = Status::parse("# branch.head (detached)\0");
        assert_eq!(detached.describe(), "detached HEAD, no upstream, clean");
        assert_eq!(clean("subject\twith\ncontrol", 100), "subject with control");
    }
}
