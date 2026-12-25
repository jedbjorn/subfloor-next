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
fn list(set: &Set, send: &[String]) -> Result<Vec<u8>> {
    let wanted: HashSet<&str> = set.wanted.iter().map(|f| f.path.as_str()).collect();
    let files: Vec<Value> = set
        .files
        .iter()
        .map(|f| json!([f.path, f.size, f.sha256, wanted.contains(f.path.as_str())]))
        .collect();
    Ok(serde_json::to_vec(&json!({"files":files,"send":send}))?)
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
    let Some(set) = project.checks(repo, tree).await? else {
        GIVEN.lock().unwrap().remove(&key);
        if holds_copy(project, machine.id).await? {
            let none = serde_json::to_vec(&json!({"files":[],"send":[]}))?;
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
    let asked = list(&set, &[])?;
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
        .sync_files(state, project.id, list(&set, &send)?, &objects)
        .await
        .with_context(failed)?;
    let path = ready(&reply).with_context(failed)?;
    given(&path);
    Ok(Some(path))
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

/// Where a test box keeps a project's test files: in the account's cache,
/// which the box's cleanup check leaves alone.
fn box_folder(project: Uuid) -> String {
    format!(
        "$HOME/.cache/subfloor/test-files/{}",
        &project.simple().to_string()[..12]
    )
}

/// Reads `sha256<tab>wanted<tab>path` lines: drops what the project no longer
/// has, hashes what this work needs and names what is missing. With nothing
/// missing, the folder `files` then holds exactly what is wanted, read-only.
const CHECK: &str = r#"set -eu
mkdir -p "$d/s"
cd "$d"
cat > list
tab=$(printf '\t')
for f in s/*; do
    [ -e "$f" ] || continue
    grep -q "^${f#s/}$tab" list || rm -f -- "$f"
done
missing=0
while IFS=$tab read -r sha take path; do
    [ "$take" = 1 ] || continue
    if [ -f "s/$sha" ] && [ "$(sha256sum < "s/$sha" | cut -c1-64)" = "$sha" ]; then continue; fi
    rm -f -- "s/$sha"
    echo "missing $sha"
    missing=1
done < list
if [ "$missing" = 1 ]; then
    df -Pk . | awk 'NR==2 {print "free " $4}'
    exit 0
fi
if [ -d files ]; then chmod -R u+w files; rm -rf files; fi
mkdir files
while IFS=$tab read -r sha take path; do
    [ "$take" = 1 ] || continue
    mkdir -p "files/$(dirname -- "$path")"
    ln "s/$sha" "files/$path"
done < list
find files -type d -exec chmod a-w {} +
echo ready
"#;

/// Reads `sha256 size` lines, each followed by the file's bytes.
const RECEIVE: &str = r#"set -eu
cd "$d/s"
while read -r sha size; do
    head -c "$size" > part
    [ "$(sha256sum < part | cut -c1-64)" = "$sha" ]
    chmod 444 part
    mv -f part "$sha"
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
            let script = format!(
                "d=\"{folder}\"; [ ! -d \"$d\" ] || {{ chmod -R u+w \"$d\" && rm -rf -- \"$d\"; }}"
            );
            let ran = transport::exec(target, &script, vec![], 4096, SHORT).await?;
            ensure!(
                ran.outcome == Outcome::Exited(0),
                "{name} did not remove the project's test files."
            );
            forget_copy(project, machine).await?;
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
    // In a subshell, so that its `exit` cannot hide the host's marker.
    let check = format!("(\nd=\"{folder}\"\n{CHECK})");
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
    let receive = format!("(\nd=\"{folder}\"\n{RECEIVE})");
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
