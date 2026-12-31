//! What a test step leaves for the next try of the same version. The step
//! writes files into a folder it is told (`RELEASE_RESULTS`), and they stay
//! with the release as `results/<step>`, passed or failed. The next try gets
//! those of the last one that has any (`RELEASE_EARLIER`), with two files of
//! the server's: `commit`, the one they belong to, and `changed`, the paths
//! that differ between it and the commit under test. What still counts is
//! the project's to decide.
use super::{
    plan::{Plan, Step},
    worker::{Work, folder},
};
use crate::{runner::release, vault::scrub::scrub};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use sqlx::types::Json;
use std::{
    fs,
    io::Read,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// One step's results together.
pub(crate) const MOST: usize = 1 << 20;
const COMMIT: &str = "commit";
const CHANGED: &str = "changed";
/// One line about the results, for people and for REV's live drive.
const SUMMARY: &str = "summary";
/// A release started with `--all-tests` gets no results of an earlier try.
const ALL: &str = "all-tests";
/// Begins each line in which a test box hands over a file.
const LINE: &str = "sf-result ";

/// Files by name, or None when there was more than is kept.
pub(crate) type Left = Option<Vec<(String, Vec<u8>)>>;

fn named(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && ![COMMIT, CHANGED].contains(&name)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The files in a folder a step on this server wrote. No link is followed.
pub(super) fn read(dir: &Path) -> Result<Left> {
    let (mut found, mut room) = (Vec::new(), MOST);
    for entry in fs::read_dir(dir)?.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !named(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        let mut bytes = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())?
            .take(room as u64 + 1)
            .read_to_end(&mut bytes)?;
        let Some(left) = room.checked_sub(bytes.len()) else {
            return Ok(None);
        };
        room = left;
        found.push((name, bytes));
    }
    Ok(Some(found))
}

/// What a step on a test box runs last: every file of `$RELEASE_RESULTS`, as
/// one line each, for `received`.
pub(crate) fn hand_over() -> String {
    format!(
        r#"cd "$RELEASE_RESULTS" && {{ sf_room={MOST}; for sf_file in *; do
case "$sf_file" in *[!A-Za-z0-9._-]*) continue;; esac
[ -f "$sf_file" ] && [ ! -L "$sf_file" ] || continue
sf_room=$((sf_room - $(wc -c <"$sf_file")))
[ "$sf_room" -ge 0 ] || {{ echo '{LINE}'; break; }}
printf '{LINE}%s ' "$sf_file"; base64 <"$sf_file" | tr -d '\n'; echo
done; }}"#
    )
}

pub(crate) fn received(text: &str) -> Left {
    let mut found = Vec::new();
    for line in text.lines().filter_map(|l| l.strip_prefix(LINE)) {
        let (name, body) = line.split_once(' ')?;
        if named(name) {
            found.push((name.to_owned(), STANDARD.decode(body).ok()?));
        }
    }
    (found.iter().map(|(_, b)| b.len()).sum::<usize>() <= MOST).then_some(found)
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// An empty folder in place of what was there.
pub(super) fn fresh(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        fs::remove_dir_all(path)?;
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

fn place(release: &Path, index: i32) -> PathBuf {
    release.join("results").join(index.to_string())
}

/// Keep what one step left: text only, without the vault's values.
fn store(release: &Path, index: i32, commit: &str, files: &[(String, Vec<u8>)]) -> Result<()> {
    let to = place(release, index);
    fresh(&to)?;
    for (name, bytes) in files {
        if let Ok(text) = std::str::from_utf8(bytes) {
            write(&to.join(name), &scrub(text))?;
        }
    }
    // Last: without it the rest does not count.
    write(&to.join(COMMIT), commit)?;
    Ok(())
}

/// What a step left takes the place of what its last run left, also when that
/// is nothing: an old summary must not speak for the new run. False when it
/// was too much to keep.
fn replace(release: &Path, index: i32, commit: &str, left: Result<Left>) -> Result<bool> {
    let old = place(release, index);
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
    let Some(files) = left? else {
        return Ok(false);
    };
    if !files.is_empty() {
        store(release, index, commit, &files)?;
    }
    Ok(true)
}

/// Where in an earlier plan the same step was.
fn same(plan: &Plan, index: i32, step: &Step) -> Option<i32> {
    let mut at = (0..).zip(&plan.test).filter(|(_, s)| *s == step);
    let first = at.next()?.0;
    Some(at.map(|(i, _)| i).find(|i| *i == index).unwrap_or(first))
}

/// Remember that this release takes nothing over.
pub(super) fn run_all(release: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(release)?;
    write(&release.join(ALL), "")
}

/// What the steps say about their results.
pub(super) fn summaries(release: &Path, plan: &Plan) -> String {
    let mut said = String::new();
    for (index, step) in (0..).zip(&plan.test) {
        if let Ok(text) = fs::read_to_string(place(release, index).join(SUMMARY)) {
            let line: String = text.trim().chars().take(500).collect();
            if !line.is_empty() {
                said += &format!("- {}: {}\n", step.name, line.replace('\n', " "));
            }
        }
    }
    said
}

impl Work {
    /// Never fails a release: without results the next try runs everything.
    pub(super) fn keep(&self, index: i32, left: Result<Left>) {
        let commit = self.row.commit_id.as_deref().unwrap_or_default();
        match replace(&folder(&self.app, self.row.id), index, commit, left) {
            Ok(true) => {}
            Ok(false) => {
                self.log("\nThe step left more results than the 1 MB that is kept, so none are.\n")
            }
            Err(e) => eprintln!("Could not keep a release's test results: {e:#}"),
        }
    }

    /// A folder with what the last try left of this step, if there is any.
    pub(super) async fn earlier(&self, index: i32, step: &Step) -> Option<PathBuf> {
        match self.find_earlier(index, step).await {
            Ok(found) => found,
            Err(e) => {
                eprintln!("Could not read a release's earlier test results: {e:#}");
                None
            }
        }
    }

    async fn find_earlier(&self, index: i32, step: &Step) -> Result<Option<PathBuf>> {
        let own = folder(&self.app, self.row.id);
        // This release's own come first: it goes on after a failure.
        let mut places = vec![place(&own, index)];
        if !own.join(ALL).exists() {
            let tries = sqlx::query_as::<_, (Uuid, Json<Plan>)>(
                "SELECT o.id,o.steps FROM releases o JOIN releases v ON v.id=$1
                 WHERE o.project_id=v.project_id AND o.version=v.version AND o.repository=v.repository
                    AND o.id<>v.id AND o.created_at<v.created_at AND o.status IN ('failed','cancelled')
                    AND o.steps IS NOT NULL ORDER BY o.created_at DESC LIMIT 10",
            )
            .bind(self.row.id)
            .fetch_all(&self.app.db)
            .await?;
            for (id, Json(plan)) in tries {
                if let Some(at) = same(&plan, index, step) {
                    places.push(place(&folder(&self.app, id), at));
                }
            }
        }
        let Some((from, before)) = places
            .into_iter()
            .find_map(|p| fs::read_to_string(p.join(COMMIT)).ok().map(|c| (p, c)))
        else {
            return Ok(None);
        };
        let commit = self.row.commit_id.as_deref().context("no commit")?;
        let changed = release::changed(Path::new(&self.row.path), &before, commit).await?;
        let to = own.join("earlier").join(index.to_string());
        fresh(&to)?;
        for entry in fs::read_dir(&from)?.flatten() {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
        write(&to.join(CHANGED), &changed)?;
        Ok(Some(to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> Vec<(String, String)> {
        let mut found: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                let name = e.file_name().into_string().unwrap();
                (name, fs::read_to_string(e.path()).unwrap())
            })
            .collect();
        found.sort();
        found
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("suites.jsonl", &b"{}\n"[..]),
            ("picture", b"\xff\xd8"),
            ("commit", b"mine"),
            ("changed", b""),
            (".hidden", b"x"),
            ("with space", b"x"),
        ] {
            fs::write(dir.path().join(name), body).unwrap();
        }
        fs::create_dir(dir.path().join("folder")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link")).unwrap();
        dir
    }

    #[test]
    fn both_ways_keep_the_same_text_files() {
        let dir = fixture();
        let ran = std::process::Command::new("sh")
            .args(["-euc", &hand_over()])
            .env("RELEASE_RESULTS", dir.path())
            .output()
            .unwrap();
        assert!(ran.status.success());
        let said = String::from_utf8(ran.stdout).unwrap();
        for left in [
            read(dir.path()).unwrap(),
            received(&format!("a warning\n{said}")),
        ] {
            let release = tempfile::tempdir().unwrap();
            store(release.path(), 3, "abc", &left.unwrap()).unwrap();
            assert_eq!(
                files(&release.path().join("results/3")),
                [
                    ("commit".into(), "abc".into()),
                    ("suites.jsonl".into(), "{}\n".into())
                ]
            );
        }
    }

    #[test]
    fn too_much_is_not_kept_in_part() {
        let dir = fixture();
        fs::write(dir.path().join("large"), vec![b'x'; MOST]).unwrap();
        assert!(read(dir.path()).unwrap().is_none());
        let ran = std::process::Command::new("sh")
            .args(["-euc", &hand_over()])
            .env("RELEASE_RESULTS", dir.path())
            .output()
            .unwrap();
        assert!(received(&String::from_utf8(ran.stdout).unwrap()).is_none());
        // A line cut by a lost connection is no result.
        assert!(received("sf-result suites.jsonl e30").is_none());
        assert!(received("").unwrap().is_empty());
    }

    #[test]
    fn only_the_same_step_takes_results_over() {
        let plan = |tests: &str| {
            Plan::read(&format!(
                r#"{{"build":[{{"name":"b","run":"b"}}],"files":["f"],"test":[{tests}]}}"#
            ))
            .unwrap()
        };
        let (one, two) = (r#"{"name":"A","run":"a"}"#, r#"{"name":"B","run":"b"}"#);
        let before = plan(&format!("{one},{two},{two}"));
        let now = plan(&format!("{two},{one}"));
        assert_eq!(same(&before, 0, &now.test[0]), Some(1));
        assert_eq!(same(&before, 2, &now.test[0]), Some(2));
        assert_eq!(same(&before, 1, &now.test[1]), Some(0));
        let other = plan(r#"{"name":"A","run":"a --jobs 3"}"#);
        assert_eq!(same(&before, 0, &other.test[0]), None);
    }

    #[test]
    fn the_steps_say_their_results_in_a_line() {
        let release = tempfile::tempdir().unwrap();
        let plan = Plan::read(
            r#"{"build":[{"name":"b","run":"b"}],"files":["f"],"test":[{"name":"One","run":"a"},{"name":"All suites","run":"b"}]}"#,
        )
        .unwrap();
        store(
            release.path(),
            1,
            "abc",
            &[("summary".into(), b"3 of 3 passed.\n".to_vec())],
        )
        .unwrap();
        assert_eq!(
            summaries(release.path(), &plan),
            "- All suites: 3 of 3 passed.\n"
        );
        // A later run that leaves nothing, too much or an error says nothing.
        for left in [
            Ok(Some(Vec::new())),
            Ok(None),
            Err(anyhow::anyhow!("unreadable")),
        ] {
            let failed = vec![("summary".to_owned(), b"Failed twice: one.".to_vec())];
            assert!(replace(release.path(), 1, "abc", Ok(Some(failed))).unwrap());
            assert!(summaries(release.path(), &plan).contains("Failed twice"));
            let _ = replace(release.path(), 1, "abc", left);
            assert_eq!(summaries(release.path(), &plan), "");
        }
    }
}
