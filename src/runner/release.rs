//! What a release runs and reads: the project's own steps on a sandboxed
//! copy of one recorded commit, and that commit itself.
use super::{git, process, scratch::Scratch};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// One copy of the commit's files. The steps that share it follow each other.
pub(crate) struct Copy {
    dir: PathBuf,
    scratch: Scratch,
}

impl Copy {
    pub(crate) async fn new(repo: &Path, tree: &str) -> Result<Self> {
        let scratch = process::release_scratch()?;
        let dir = scratch.path().join("checkout");
        tokio::fs::create_dir(&dir).await?;
        let checkout = git::Checkout {
            path: repo.to_owned(),
            base: String::new(),
        };
        let flat = git::flat(&checkout, tree).await?;
        let (repo, tree) = flat
            .as_ref()
            .map_or((repo, tree), |f| (f.checkout.path.as_path(), &f.tree));
        git::task_copy(repo, tree, &dir).await?;
        Ok(Self { dir, scratch })
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// One step. `files` are the built files, read-only at `/release`, and
    /// `tests` the project's test files, for test steps only. So are the
    /// folder a step leaves its results in and the one with earlier results.
    /// A build makes what gets signed, so it cannot start sandboxes of its
    /// own. A test works on another copy and gets what a project's check
    /// gets: its suites start sandboxes and databases. Its /tmp is empty: what
    /// an earlier step left there, such as a lock, is not in its way.
    pub(crate) fn command(
        &self,
        script: &str,
        env: &[(&str, String)],
        files: Option<&Path>,
        tests: Option<&crate::test_files::Set>,
        results: Option<&Path>,
        earlier: Option<&Path>,
    ) -> Result<Command> {
        let mode = match files {
            Some(_) => {
                for path in ["tmp", "var/tmp"] {
                    super::scratch::remove(&self.scratch.path().join(path))?;
                }
                super::Sandbox::Tests
            }
            None => super::Sandbox::Release,
        };
        let mut cmd = super::sandbox(&self.dir, &self.scratch, mode)?;
        for (name, value) in env {
            cmd.args(["--setenv", name, value]);
        }
        if let Some(files) = files {
            cmd.arg("--ro-bind").arg(files).args([
                "/release",
                "--setenv",
                "RELEASE_FILES",
                "/release",
            ]);
        }
        for (how, from, to, name) in [
            ("--bind", results, "/release-results", "RELEASE_RESULTS"),
            ("--ro-bind", earlier, "/release-earlier", "RELEASE_EARLIER"),
        ] {
            if let Some(from) = from {
                cmd.arg(how).arg(from).args([to, "--setenv", name, to]);
            }
        }
        if let Some(tests) = tests {
            cmd.args(tests.sandbox_args());
        }
        cmd.args(["--", "/bin/sh", "-eu", "-c", script]);
        Ok(cmd)
    }
}

/// Unpack what can be unpacked in `files`, twice for an archive in an
/// archive, into `out`. No network, and nothing of the server in view.
pub(crate) fn unpack(files: &Path, out: &Path) -> Command {
    let mut cmd = process::command(Path::new("/usr/bin/bwrap"), Path::new("/"));
    cmd.args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
    ]);
    for path in ["/usr", "/bin", "/lib", "/lib64", "/etc/ld.so.cache"] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    cmd.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"])
        .arg("--ro-bind")
        .arg(files)
        .arg("/files")
        .arg("--bind")
        .arg(out)
        .args(["/out", "--chdir", "/out", "--", "/bin/sh", "-c"])
        .arg(include_str!("unpack.sh"));
    cmd
}

/// A file in a commit, if it is there and not huge.
pub(crate) async fn read(repo: &Path, commit: &str, path: &str) -> Result<Option<String>> {
    let mut cmd = git::git(repo);
    cmd.args(["cat-file", "blob", &format!("{commit}:{path}")]);
    let (status, out, _) =
        process::execute(&mut cmd, &[], |p| process::capture(p, 256 << 10)).await?;
    if !status.success() {
        return Ok(None);
    }
    ensure!(!out.truncated, "file too large");
    Ok(Some(String::from_utf8(out.bytes)?))
}

/// The checkout's own commit.
pub(crate) async fn head(repo: &Path) -> Result<String> {
    let mut cmd = git::git(repo);
    cmd.args(["rev-parse", "--verify", "HEAD^{commit}"]);
    Ok(process::output(&mut cmd, 4096).await?.trim().to_owned())
}

/// A full commit ID, its tree and its time.
pub(crate) async fn commit(repo: &Path, name: &str) -> Result<(String, String, i64)> {
    ensure!(!name.starts_with('-'), "not a commit");
    let mut cmd = git::git(repo);
    cmd.args(["show", "-s", "--no-show-signature", "--format=%H %T %ct"])
        .arg(format!("{name}^{{commit}}"))
        .arg("--");
    let text = process::output(&mut cmd, 4096).await?;
    let mut words = text.split_whitespace();
    let mut next = || words.next().context("no commit");
    Ok((next()?.to_owned(), next()?.to_owned(), next()?.parse()?))
}

/// The paths that differ between two commits, one on each line. Git quotes a
/// name with special characters.
pub(crate) async fn changed(repo: &Path, from: &str, to: &str) -> Result<String> {
    let mut cmd = git::git(repo);
    cmd.args(["diff-tree", "-r", "--no-renames", "--name-only"])
        .args([from, to, "--"]);
    process::output(&mut cmd, 4 << 20).await
}

/// What was merged into the default branch after `from`, up to `to`: a line
/// for each commit on it, newest first.
pub(crate) async fn merged(repo: &Path, from: &str, to: &str) -> Result<String> {
    let mut cmd = git::git(repo);
    cmd.args(["log", "--first-parent", "--format=%h %s", "--max-count=300"])
        .arg(format!("{from}..{to}"))
        .arg("--");
    process::output(&mut cmd, 256 << 10).await
}

/// Whether the commit's own files hold this text, in any case.
pub(crate) async fn mentions(repo: &Path, commit: &str, text: &str) -> Result<bool> {
    let mut cmd = git::git(repo);
    cmd.args(["grep", "-q", "-i", "-a", "-F", "-e", text, commit, "--"]);
    let (status, _, _) = process::execute(&mut cmd, &[], |p| process::capture(p, 1024)).await?;
    Ok(status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_test_step_finds_nothing_of_an_earlier_one_in_tmp() {
        let scratch = process::release_scratch().unwrap();
        let dir = scratch.path().join("checkout");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(".git"), "").unwrap();
        let copy = Copy { dir, scratch };
        let files = tempfile::tempdir().unwrap();
        // The checkout stays: later steps use what earlier ones built.
        let script = "test -z \"$(ls -A /tmp /var/tmp | grep left)\"
            mkdir /tmp/left /var/tmp/left; touch /tmp/left/lock; chmod 500 /tmp/left
            echo step >> built; wc -l < built";
        for step in ["1", "2"] {
            let mut cmd = copy
                .command(script, &[], Some(files.path()), None, None, None)
                .unwrap();
            let out = process::output(&mut cmd, 4096).await.unwrap();
            assert_eq!(out.trim(), step);
        }
    }
}
