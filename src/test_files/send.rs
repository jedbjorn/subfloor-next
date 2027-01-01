//! Bringing a machine's copy of a project's test files up to date: it gets
//! only what is new or changed, by SHA-256, and drops what is gone.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Project, Set};
use crate::runner::{
    boxes::{self as transport, Outcome, Target},
    dev::Machine,
};

/// What a machine keeps free beside the test files it receives.
const SPARE: u64 = 512 << 20;
const SHORT: Duration = Duration::from_secs(120);

/// One send to a machine at a time: a second one waits, and finds it there.
async fn alone(machine: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
    static SENDING: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Default::default);
    let one = SENDING.lock().unwrap().entry(machine).or_default().clone();
    one.lock_owned().await
}

/// The last send into a paired machine's folder of a project: for which run,
/// of which list, and where it is.
struct Given {
    run: Option<Uuid>,
    list: String,
    path: String,
}

static GIVEN: LazyLock<Mutex<HashMap<(Uuid, Uuid), Given>>> = LazyLock::new(Default::default);

/// The list a machine gets: every file of the project, so that it keeps no
/// other, each marked with whether this work needs it.
fn list(set: &Set, send: &[String], checking: bool) -> Result<Vec<u8>> {
    let wanted: HashSet<&str> = set.wanted.iter().map(|f| f.path.as_str()).collect();
    let files: Vec<Value> = set
        .files
        .iter()
        .map(|f| json!([f.path, f.size, f.sha256, wanted.contains(f.path.as_str())]))
        .collect();
    Ok(serde_json::to_vec(
        &json!({"files":files,"send":send,"checking":checking}),
    )?)
}

/// Give a paired dev machine the files a checkout of `tree` in `repo` needs
/// and name the folder it reads them from. None: the project has none, and the
/// machine keeps none.
///
/// With `run`, an agent's command: what that run was last given stays unless
/// the files changed. Without, a check: the machine hashes every file.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn to_runner(
    state: &Path,
    machine: &Machine,
    name: &str,
    project: &Project,
    repo: &Path,
    tree: &str,
    supported: bool,
    run: Option<Uuid>,
) -> Result<Option<String>> {
    let failed = || {
        format!(
            "{name} did not get this project's test files. Check that its dev runner is current and the machine reachable."
        )
    };
    let _one = alone(machine.id).await;
    let key = (machine.id, project.id);
    let checking = run.is_none();
    let Some(set) = project.checks(repo, tree).await? else {
        GIVEN.lock().unwrap().remove(&key);
        if holds_copy(project, machine.id).await? {
            let none = serde_json::to_vec(&json!({"files":[],"send":[],"checking":checking}))?;
            machine
                .sync_files(state, project.id, none, &[])
                .await
                .with_context(failed)?;
            forget_copy(project, machine.id).await?;
        }
        return Ok(None);
    };
    ensure!(
        supported,
        "{name} cannot get this project's test files: its dev runner is too old. Replace subfloor-dev-runner on the dev account with this server's scripts/subfloor-dev-runner, then check the machine."
    );
    let asked = list(&set, &[], checking)?;
    let digest = super::hex(&Sha256::digest(&asked));
    if run.is_some()
        && let Some(given) = GIVEN.lock().unwrap().get(&key)
        && given.run == run
        && given.list == digest
    {
        return Ok(Some(given.path.clone()));
    }
    // What the folder holds is not known until this send has ended.
    GIVEN.lock().unwrap().remove(&key);
    let given = |path: &str| {
        let given = Given {
            run,
            list: digest.clone(),
            path: path.to_owned(),
        };
        GIVEN.lock().unwrap().insert(key, given);
    };
    // Recorded first: a copy cut off half way is still one to remove later.
    record_copy(project, machine.id).await?;
    let reply = machine
        .sync_files(state, project.id, asked, &[])
        .await
        .with_context(failed)?;
    if let Some(path) = ready(&reply) {
        given(&path);
        return Ok(Some(path));
    }
    ensure!(
        reply["room"] == true,
        "{name} has no room for this project's test files: {} to receive, {} free.",
        size(reply["needed"].as_u64().unwrap_or_default()),
        size(reply["free"].as_u64().unwrap_or_default())
    );
    let mut send = Vec::new();
    let mut objects = Vec::new();
    for sha256 in reply["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let file = set
            .files
            .iter()
            .find(|f| f.sha256 == sha256)
            .with_context(failed)?;
        send.push(sha256.to_owned());
        objects.push((project.object(sha256), u64::try_from(file.size)?));
    }
    let reply = machine
        .sync_files(state, project.id, list(&set, &send, checking)?, &objects)
        .await
        .with_context(failed)?;
    let path = ready(&reply).with_context(failed)?;
    given(&path);
    Ok(Some(path))
}

/// The native runner's empty list discards the project view and every
/// staged object under the runner slot. Preserve the active project's copy
/// when supplied, and keep records until the runner confirms removal.
pub(crate) async fn clear_windows(
    app: &crate::App,
    machine: &Machine,
    keep: Option<Uuid>,
) -> Result<()> {
    let _one = alone(machine.id).await;
    let copies = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT f.machine_id,f.project_id FROM test_file_copies f
         JOIN box_aliases a ON a.machine_id=f.machine_id
         WHERE a.box_id=(SELECT box_id FROM box_aliases WHERE machine_id=$1)
           AND f.project_id IS DISTINCT FROM $2",
    )
    .bind(machine.id)
    .bind(keep)
    .fetch_all(&app.db)
    .await?;
    for (id, project) in copies {
        ensure!(
            id == machine.id,
            "Another Windows runner on this guest still holds Test files."
        );
        GIVEN.lock().unwrap().remove(&(id, project));
        let none = serde_json::to_vec(&json!({"files":[],"send":[],"checking":true}))?;
        let reply = machine
            .sync_files(&app.cfg.state, project, none, &[])
            .await?;
        ensure!(
            reply["ready"] == true && reply["path"] == "" && reply["missing"] == json!([]),
            "The Windows runner could not confirm removal of its Test files."
        );
        forget_copy(&Project::of(app, project), id).await?;
    }
    Ok(())
}

async fn holds_copy(project: &Project, machine: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM test_file_copies WHERE project_id=$1 AND machine_id=$2)",
    )
    .bind(project.id)
    .bind(machine)
    .fetch_one(&project.db)
    .await
}

async fn record_copy(project: &Project, machine: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO test_file_copies(project_id,machine_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(project.id)
    .bind(machine)
    .execute(&project.db)
    .await?;
    Ok(())
}

async fn forget_copy(project: &Project, machine: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM test_file_copies WHERE project_id=$1 AND machine_id=$2")
        .bind(project.id)
        .bind(machine)
        .execute(&project.db)
        .await?;
    Ok(())
}

fn ready(reply: &Value) -> Option<String> {
    (reply["ready"] == true)
        .then(|| reply["path"].as_str().map(str::to_owned))
        .flatten()
}

fn size(bytes: u64) -> String {
    let megabytes = bytes.div_ceil(1 << 20);
    if megabytes < 1024 {
        format!("{megabytes} MB")
    } else {
        format!("{:.1} GB", megabytes as f64 / 1024.)
    }
}

/// A test box keeps its copy only for the lease. The host clears this
/// cache at handoff, including copies left by older versions.
fn box_folder(project: Uuid) -> String {
    format!(
        "$HOME/.cache/subfloor/test-files/{}",
        &project.simple().to_string()[..12]
    )
}

/// Each send can follow a guest command. Check the staging directories
/// again before reading, writing or removing files. Run in a subshell so
/// a failed check cannot hide the host's exit marker.
fn staging(folder: &str, body: &str) -> String {
    let staging = transport::STAGING;
    format!(
        r#"(
set -eu
{staging}
d="{folder}"
sf_dir "$d"
sf_dir "$d/s"
sf_dir "$d/files"
{body}
)"#
    )
}

const REMOVE: &str = r#"
if [ -d "$d" ]; then
    find "$d" -type d -exec chmod u+w {} +
    rm -rf -- "$d"
fi
"#;

/// Reads `sha256<tab>wanted<tab>path` lines: drops what the project no longer
/// has, hashes what this work needs and names what is missing. With nothing
/// missing, the folder `files` then holds exactly what is wanted, read-only.
/// Thousands of small files are usual: start no program per file but `ln`.
const CHECK: &str = r#"
mkdir -p "$d/s"
cd "$d"
rm -f -- list want have good gone
cat > list
tab=$(printf '\t')
sums() { if command -v sha256sum >/dev/null; then xargs sha256sum; else xargs shasum -a 256; fi; }
ls s | awk -F"$tab" 'names { if (!($0 in listed)) print; next } { listed[$1] = 1 }' list names=1 - > gone
while IFS= read -r name; do rm -f -- "s/$name"; done < gone
awk -F"$tab" '$2 == 1 && !seen[$1]++ { print $1 }' list > want
while read -r sha; do
    [ ! -L "s/$sha" ]
    if [ -f "s/$sha" ]; then echo "$sha"; fi
done < want > have
(cd s && sums < ../have 2>/dev/null) | awk '$1 == $2 { print $1 }' > good
awk 'all { if (!($1 in good)) print $1; next } { good[$1] = 1 }' good all=1 want > gone
if [ -s gone ]; then
    while read -r sha; do
        if [ -e "s/$sha" ]; then rm -f -- "s/$sha"; fi
        echo "missing $sha"
    done < gone
    df -Pk . | awk 'NR==2 {print "free " $4}'
    exit 0
fi
if [ -d files ]; then find files -type d -exec chmod u+w {} +; rm -rf files; fi
mkdir files
LC_ALL=C awk -F"$tab" '$2 == 1 && sub("/[^/]*$", "", $3) && !seen[$3]++ { print $3 }' list > want
while IFS= read -r folder; do mkdir -p "files/$folder"; done < want
while IFS=$tab read -r sha take name; do
    [ "$take" = 1 ] || continue
    ln "s/$sha" "files/$name"
done < list
find files -type d -exec chmod a-w {} +
echo ready
"#;

/// Reads `sha256 size` lines, each followed by the file's bytes. The check
/// that follows hashes them all, so a spoiled one is never used.
const RECEIVE: &str = r#"
cd "$d/s"
umask 222
while read -r sha size; do
    case "$sha" in *[!0-9a-f]*) exit 1;; esac
    [ "${#sha}" = 64 ] && [ ! -L "$sha" ] && [ ! -e "$sha" ] || exit 1
    head -c "$size" > "$sha"
done
"#;

/// Give the box of `machine` the files a checkout of `tree` in `repo` needs
/// and name the folder it reads them from. None: the project has none, and the
/// box keeps none. With `run`, an agent's command on the box it holds: what the
/// lease was given stays unless the files changed.
pub(crate) async fn to_box(
    machine: Uuid,
    target: &Target,
    project: &Project,
    repo: &Path,
    tree: &str,
    run: Option<Uuid>,
) -> Result<Option<String>> {
    let _one = alone(machine).await;
    let held = sqlx::query_scalar::<_, Option<String>>(
        "SELECT test_files FROM box_leases WHERE machine_id=$1 AND run_id=$2",
    )
    .bind(machine)
    .bind(run)
    .fetch_optional(&project.db)
    .await?
    .flatten();
    let given = sync_box(machine, target, project, repo, tree, held.as_deref()).await?;
    sqlx::query("UPDATE box_leases SET test_files=$3 WHERE machine_id=$1 AND run_id=$2")
        .bind(machine)
        .bind(run)
        .bind(given.as_ref().map(|g| g.holds.as_str()))
        .execute(&project.db)
        .await?;
    Ok(given.map(|g| g.path))
}

/// A test box's copy, as its shell names it.
struct OnBox {
    path: String,
    /// What it holds: unchanged, a later command need not sync again.
    holds: String,
}

async fn sync_box(
    machine: Uuid,
    target: &Target,
    project: &Project,
    repo: &Path,
    tree: &str,
    held: Option<&str>,
) -> Result<Option<OnBox>> {
    let name: String = sqlx::query_scalar("SELECT name FROM dev_machines WHERE id=$1")
        .bind(machine)
        .fetch_one(&project.db)
        .await?;
    let folder = box_folder(project.id);
    let Some(set) = project.checks(repo, tree).await? else {
        if holds_copy(project, machine).await? {
            let script = staging(&folder, REMOVE);
            let ran = transport::exec(target, &script, vec![], 4096, SHORT).await?;
            ensure!(
                ran.outcome == Outcome::Exited(0),
                "{name} did not remove the project's test files."
            );
            // Keep the staging record until handoff. A run that had private
            // inputs must not publish Fresh, even after removing them.
        }
        return Ok(None);
    };
    let path = format!("{folder}/files");
    let mut hash = Sha256::new();
    for file in &set.wanted {
        hash.update(format!("{}\t{}\n", file.sha256, file.path));
    }
    let holds = super::hex(&hash.finalize());
    if held == Some(holds.as_str()) {
        return Ok(Some(OnBox { path, holds }));
    }
    let wanted: HashSet<&str> = set.wanted.iter().map(|f| f.path.as_str()).collect();
    let list: String = set
        .files
        .iter()
        .map(|f| {
            let take = u8::from(wanted.contains(f.path.as_str()));
            format!("{}\t{take}\t{}\n", f.sha256, f.path)
        })
        .collect();
    let failed = || format!("{name} did not get this project's test files.");
    let check = staging(&folder, CHECK);
    let wait = Duration::from_secs(900);
    // Recorded first: a copy cut off half way is still one to remove later.
    record_copy(project, machine).await?;
    let ran = transport::exec(target, &check, list.clone().into_bytes(), 4 << 20, wait).await?;
    ensure!(ran.outcome == Outcome::Exited(0), failed());
    if ran.stdout.lines().any(|line| line == "ready") {
        return Ok(Some(OnBox { path, holds }));
    }
    let mut missing: Vec<&str> = ran
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("missing "))
        .collect();
    missing.sort_unstable();
    missing.dedup();
    let mut files = Vec::new();
    let mut needed = 0;
    for sha256 in missing {
        let file = set
            .files
            .iter()
            .find(|f| f.sha256 == sha256)
            .with_context(failed)?;
        let bytes = u64::try_from(file.size)?;
        needed += bytes;
        files.push((format!("{sha256} {bytes}\n"), project.object(sha256), bytes));
    }
    let free = ran
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("free "))
        .and_then(|kilobytes| kilobytes.trim().parse::<u64>().ok())
        .with_context(failed)?
        .saturating_mul(1024);
    ensure!(
        free > needed + SPARE,
        "{name} has no room for this project's test files: {} to receive, {} free.",
        size(needed),
        size(free)
    );
    let receive = staging(&folder, RECEIVE);
    let wait = Duration::from_secs(900 + (needed >> 20));
    let ran = transport::exec_files(target, &receive, &files, 4096, wait).await?;
    ensure!(ran.outcome == Outcome::Exited(0), failed());
    let ran = transport::exec(target, &check, list.into_bytes(), 4 << 20, wait).await?;
    ensure!(
        ran.outcome == Outcome::Exited(0) && ran.stdout.lines().any(|line| line == "ready"),
        failed()
    );
    Ok(Some(OnBox { path, holds }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, process::Command};

    #[test]
    fn guest_cannot_redirect_a_later_send_or_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let folder = box_folder(Uuid::nil());
        let run = |body| {
            Command::new("/bin/sh")
                .args(["-c", &staging(&folder, body)])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(run(CHECK));
        let dir = home.join(".cache/subfloor/test-files/000000000000");
        fs::remove_dir(dir.join("s")).unwrap();
        fs::write(home.join("part"), "keep").unwrap();
        symlink(&home, dir.join("s")).unwrap();
        for operation in [CHECK, RECEIVE, REMOVE] {
            assert!(!run(operation));
        }
        assert_eq!(fs::read(home.join("part")).unwrap(), b"keep");
    }

    #[test]
    fn a_box_gets_what_it_lacks_and_reuses_only_whole_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let folder = box_folder(Uuid::nil());
        let dir = home.join(".cache/subfloor/test-files/000000000000");
        let run = |body: &str, input: &str| {
            use std::io::Write;
            let mut child = Command::new("/bin/sh")
                .args(["-c", &staging(&folder, body)])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            // A script that refuses its input closes it early.
            let _ = stdin.write_all(input.as_bytes());
            drop(stdin);
            let out = child.wait_with_output().unwrap();
            (out.status.success(), String::from_utf8(out.stdout).unwrap())
        };
        let sha = |text: &str| crate::test_files::hex(&Sha256::digest(text));
        let (door, window, other) = (sha("door"), sha("window"), sha("other"));
        let missing = |said: &str| -> Vec<String> {
            said.lines()
                .filter_map(|l| l.strip_prefix("missing "))
                .map(str::to_owned)
                .collect()
        };
        // The same content twice, a file at the top and one nobody needs now.
        let list = format!(
            "{door}\t1\tmy fams/Door 1.rfa\n{door}\t1\tDoor.rfa\n{window}\t1\ta/b/Window.rfa\n{other}\t0\tother\n"
        );
        let (ok, said) = run(CHECK, &list);
        assert!(
            ok && said.contains("free ") && !said.contains("ready"),
            "{said}"
        );
        assert_eq!(missing(&said), [door.clone(), window.clone()]);
        // The connection ends inside the second file.
        assert!(run(RECEIVE, &format!("{door} 4\ndoor{window} 6\nwin")).0);
        assert_eq!(missing(&run(CHECK, &list).1), [window.clone()]);
        assert!(run(RECEIVE, &format!("{window} 6\nwindow")).0);
        assert_eq!(run(CHECK, &list), (true, "ready\n".into()));
        let read = |path: &str| fs::read_to_string(dir.join("files").join(path)).unwrap();
        assert_eq!(read("my fams/Door 1.rfa") + &read("Door.rfa"), "doordoor");
        assert_eq!(read("a/b/Window.rfa"), "window");
        assert!(!dir.join("files/other").exists());
        for path in ["files", "files/a/b", "files/a/b/Window.rfa"] {
            let kept = fs::metadata(dir.join(path)).unwrap().permissions();
            assert!(kept.readonly(), "{path}");
        }
        // A file changed on the box is asked for again; a dropped one goes.
        let changed = dir.join("s").join(&door);
        fs::remove_file(&changed).unwrap();
        fs::write(&changed, "changed").unwrap();
        let list = format!("{door}\t1\tDoor.rfa\n");
        assert_eq!(missing(&run(CHECK, &list).1), [door.clone()]);
        assert_eq!(fs::read_dir(dir.join("s")).unwrap().count(), 0);
        // Never written through, or read from, a name the guest made.
        fs::write(home.join("outside"), "door").unwrap();
        symlink(home.join("outside"), &changed).unwrap();
        assert!(!run(RECEIVE, &format!("{door} 4\nspoi")).0);
        assert!(!run(CHECK, &list).0);
        assert!(!run(RECEIVE, "../../outside 4\nspoi").0);
        assert_eq!(fs::read(home.join("outside")).unwrap(), b"door");
    }
}
