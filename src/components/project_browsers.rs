//! The browsers of the Playwright version a project's lockfile names, when
//! it is not the prepared one. Fetched at the check that needs them, from
//! the same hosts and with the same verification as the add-on's own, and
//! kept beside them: the add-on's pin, its line and its updates never see
//! them. A version no check used for a month is removed.
use super::{
    browser::{self, Prepared},
    catalog::{self, Component, Version},
    fetch::{Problem, Upstream},
};
use crate::runner::dev::Machine;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

/// One version at a time is fetched and handed out, server-wide.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const INSTALL: Duration = Duration::from_secs(20 * 60);
const UNUSED: Duration = Duration::from_secs(30 * 86400);

/// The version to fetch: the newest the lockfiles name, unless they name
/// none or the prepared one. A root lockfile speaks for the project; those
/// in its folders count when the root's names no Playwright.
pub fn wanted(prepared: Option<Version>, files: &[(String, String)]) -> Option<Version> {
    let named = |root: bool| -> BTreeSet<_> {
        files
            .iter()
            .filter(|(path, _)| !path.contains('/') || !root)
            .flat_map(|(path, text)| {
                let name = path.rsplit('/').next().unwrap_or(path);
                browser::lockfile_versions(name, text)
            })
            .collect()
    };
    let mut found = named(true);
    if found.is_empty() {
        found = named(false);
    }
    if prepared.is_some_and(|v| found.contains(&v)) {
        return None;
    }
    found.pop_last()
}

fn refused(version: Version, problem: Problem) -> anyhow::Error {
    match problem {
        Problem::Unreachable => anyhow::anyhow!(
            "Could not download the browsers of Playwright {version}. Check the server's internet access, then run the check again."
        ),
        Problem::Checksum | Problem::Invalid => anyhow::anyhow!(
            "Playwright {version}, which this project uses, has no browsers the server can verify. Use another Playwright version in the project."
        ),
    }
}

fn unprepared(version: Version) -> anyhow::Error {
    anyhow::anyhow!(
        "The browsers of Playwright {version} could not be prepared on this machine. Run the check again."
    )
}

/// Its own cache folder: nothing here touches the archives of a pin.
fn component(platform: &str) -> Result<Component> {
    let mut c = catalog::find(browser::ID, platform)
        .context("This machine has no Browser add-on.")?
        .clone();
    c.id = "playwright-projects".into();
    Ok(c)
}

/// Download what is missing. Returns the installer's header and files.
async fn fetched(
    state: &Path,
    c: &Component,
    version: Version,
    machine: uuid::Uuid,
) -> Result<(Value, Vec<(PathBuf, u64)>)> {
    let upstream = Upstream::new()?;
    // Once hashed, a version keeps its hashes.
    let earlier = browser::recorded(state, c, version).await;
    let pinned = earlier.as_ref().map(|m| (m.hash(), m.bytes().len() as u64));
    let got = browser::download(
        &upstream,
        state,
        c,
        version,
        pinned.as_ref().map(|(sha, size)| (sha.as_str(), *size)),
    )
    .await
    .map_err(|p| refused(version, p))?;
    let manifest = browser::manifest(state, c, version, &got.sha256)
        .await
        .ok_or_else(|| unprepared(version))?;
    let files = browser::cached_archives(state, c, &manifest)
        .await
        .ok_or_else(|| unprepared(version))?;
    Ok((browser::header(machine, &manifest, &got.sha256), files))
}

/// The archives are not needed once unpacked. Their hashes stay.
async fn tidy(files: &[(PathBuf, u64)]) {
    for (path, _) in files {
        let _ = tokio::fs::remove_file(path).await;
    }
}

fn installed(reply: &Value, version: Version) -> bool {
    reply["component"]["outcome"] == "installed"
        && reply["component"]["installed_version"] == version.to_string()
}

/// The unpacked copy, marked as used now.
fn ready(root: &Path, version: Version) -> Option<Prepared> {
    let prepared = browser::prepared_at(root).filter(|p| p.version == version)?;
    let _ = std::fs::File::options()
        .append(true)
        .open(prepared.folder.join(browser::MARKER))
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Some(prepared)
}

/// Local's copy of one version, fetched when it is not there.
pub async fn local(version: Version) -> Result<Prepared> {
    local_in(browser::state().context(browser::NOT_PREPARED)?, version).await
}

async fn local_in(state: &Path, version: Version) -> Result<Prepared> {
    let kept = state.join("components/browser-projects");
    let root = kept.join(version.to_string()).join(browser::PACK);
    // One that is there does not wait for another's download.
    if let Some(prepared) = ready(&root, version) {
        if let Ok(_one) = ONE.try_lock() {
            prune(&kept, version).await;
        }
        return Ok(prepared);
    }
    let _one = ONE.lock().await;
    if ready(&root, version).is_none() {
        let c = component("linux")?;
        let (header, files) = fetched(state, &c, version, uuid::Uuid::nil()).await?;
        let reply =
            tokio::time::timeout(INSTALL, browser::install_at(state, &root, header, &files)).await;
        match reply {
            Ok(Ok(v)) if installed(&v, version) => tidy(&files).await,
            Ok(Err(e)) => {
                eprintln!("Browsers of Playwright {version} on Local: {e:#}");
                bail!(unprepared(version))
            }
            _ => bail!(unprepared(version)),
        }
    }
    let prepared = ready(&root, version).ok_or_else(|| unprepared(version))?;
    prune(&kept, version).await;
    Ok(prepared)
}

/// Remove the versions no check used for a month.
async fn prune(kept: &Path, current: Version) {
    let Ok(mut entries) = tokio::fs::read_dir(kept).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == current.to_string() {
            continue;
        }
        let marker = entry.path().join(browser::PACK).join(&name);
        let used = tokio::fs::metadata(marker.join(browser::MARKER))
            .await
            .and_then(|m| m.modified());
        if used.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > UNUSED)) {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// Bring one version to a dev machine that lacks it. `probe` is its answer
/// just now; the caller keeps others off the machine meanwhile. Returns the
/// version the check must ask the runner for: none on a runner from before
/// 1.6.0, which keeps a single version and so has only this one now.
pub async fn remote(
    state: &Path,
    machine: &Machine,
    probe: &Value,
    version: Version,
) -> Result<Option<Version>> {
    let listed = probe["project_browsers"].as_array();
    if listed.is_some_and(|all| all.iter().any(|v| *v == json!(version.to_string()))) {
        return Ok(Some(version));
    }
    ensure!(browser::supported(probe), browser::RUNNER);
    let c = component(&machine.platform)?;
    let _one = ONE.lock().await;
    let (mut header, files) = fetched(state, &c, version, machine.id).await?;
    if listed.is_some() {
        header["project"] = json!(true);
    }
    match tokio::time::timeout(INSTALL, machine.install_component(state, header, &files)).await {
        Ok(Ok(v)) if v["busy"] == true || v["component"]["outcome"] == "busy" => {
            Err(crate::runner::dev::MachineBusy("The paired runner is busy.").into())
        }
        Ok(Ok(v)) if installed(&v, version) => {
            tidy(&files).await;
            Ok(listed.map(|_| version))
        }
        Ok(Err(e)) => {
            eprintln!("Browsers of Playwright {version} on {}: {e:#}", machine.id);
            Err(unprepared(version))
        }
        _ => Err(unprepared(version)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A download to another machine holds the lock for minutes.
    #[tokio::test]
    async fn prepared_browsers_do_not_wait_for_a_download() {
        use std::os::unix::fs::PermissionsExt;
        let state = tempfile::tempdir().unwrap();
        let version = Version::parse("1.57.0").unwrap();
        let folder = state
            .path()
            .join("components/browser-projects/1.57.0/browser/1.57.0");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("chrome"), "").unwrap();
        std::fs::set_permissions(
            folder.join("chrome"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let marker = json!({"id": browser::ID, "version": "1.57.0", "sha256": "c".repeat(64),
            "chrome": "chrome", "chrome_version": "143.0.7499.4"});
        std::fs::write(folder.join(browser::MARKER), marker.to_string()).unwrap();
        let _download = ONE.lock().await;
        let found = tokio::time::timeout(Duration::from_secs(30), local_in(state.path(), version));
        assert_eq!(found.await.expect("waited").unwrap().version, version);
    }

    #[test]
    fn the_newest_version_the_project_names_unless_it_is_prepared() {
        let lock = |version: &str| {
            json!({"packages":{"node_modules/playwright-core":{"version":version}}}).to_string()
        };
        let v = |s| Version::parse(s).unwrap();
        let root = vec![("package-lock.json".to_owned(), lock("1.55.0"))];
        assert_eq!(wanted(Some(v("1.66.1")), &root), Some(v("1.55.0")));
        assert_eq!(wanted(None, &root), Some(v("1.55.0")));
        assert_eq!(wanted(Some(v("1.55.0")), &root), None);
        assert_eq!(wanted(Some(v("1.66.1")), &[]), None);
        // A project whose app lives in a folder counts too, after its root.
        let web = ("web/package-lock.json".to_owned(), lock("1.60.0"));
        assert_eq!(
            wanted(Some(v("1.66.1")), std::slice::from_ref(&web)),
            Some(v("1.60.0"))
        );
        let both = [root[0].clone(), web];
        assert_eq!(wanted(Some(v("1.66.1")), &both), Some(v("1.55.0")));
        assert_eq!(wanted(Some(v("1.60.0")), &both), Some(v("1.55.0")));
    }
}
