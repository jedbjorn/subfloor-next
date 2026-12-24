//! The Browser add-on: Playwright's own browser builds (Chrome for Testing,
//! its headless shell and ffmpeg), pinned per platform and Subfloor release.
//! The server downloads every archive once, keeps it only when it matches
//! the pin, and delivers it: unpacked on Local, over the runner on a
//! dev account, and as one verified tarball onto a test box. A check on
//! Linux sees the same folder at the same path on every target. Machines need no
//! internet access and Playwright itself never downloads a browser.
use super::{
    catalog::{self, Component, Manifest, Version},
    fetch::{self, Fetched, PLAYWRIGHT, Problem, Upstream},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};
use uuid::Uuid;

pub const ID: &str = "playwright-browsers";
pub const PACK: &str = "browser";
/// Where a check finds the browsers, on every Linux target.
pub const MOUNT: &str = "/opt/subfloor/browser";
pub(super) const MARKER: &str = ".subfloor-component.json";
const MAX_TARBALL: u64 = 32 << 20;
const MAX_JSON: u64 = 1 << 20;

// ---------- Fixed messages ----------

pub const NOT_IN_BUILD: &str = "The Browser add-on is not available in this build yet.";
pub const LIBRARIES: &str = "Chrome needs nss, atk, cups, libdrm, mesa (gbm), libxkbcommon, pango and alsa-lib on this machine; ask DevOps to install them.";
pub const NO_START: &str =
    "Chrome did not start on this machine. Install its pending system updates, then test again.";
pub const RUNNER: &str = "This machine's dev runner cannot prepare the browsers. Replace it with this server's scripts/subfloor-dev-runner. A Mac needs Apple silicon.";
pub const NOT_PREPARED: &str =
    "The browsers on this machine are still being prepared. Try again in a few minutes.";
pub const PREPARING: &str = "The browsers are being prepared. Check again in a few minutes.";
pub const BOX_READY: &str = "Playwright's browsers are in /opt/subfloor/browser; every command there gets PLAYWRIGHT_BROWSERS_PATH and SF_CHROME.";
pub const BOX_FAILED: &str =
    "The browsers could not be prepared on this box. Commands here run without them.";
pub const FIRST_USE: &str =
    "Hashed on its first download: Playwright publishes no checksums for its browsers.";

static STATE: OnceLock<PathBuf> = OnceLock::new();

/// The server's state folder, for Local's unpacked browsers.
pub fn init(state: &Path) {
    let _ = STATE.set(state.to_path_buf());
}

pub(super) fn state() -> Option<&'static Path> {
    STATE.get().map(PathBuf::as_path)
}

/// The Linux builds: Local and the test boxes.
pub fn component() -> Option<&'static Component> {
    catalog::find(ID, "linux")
}

/// What a failed setup test asks for.
pub fn failed(platform: &str) -> &'static str {
    if platform == "linux" {
        LIBRARIES
    } else {
        NO_START
    }
}

/// Whether the machine's runner says it can take this platform's builds.
pub fn supported(observation: &Value) -> bool {
    observation["pack_versions"][PACK].is_number()
}

/// Local's browsers: `$SF_STATE/components/browser/<version>`.
pub fn local_root(state: &Path) -> PathBuf {
    state.join("components").join(PACK)
}

// ---------- What is prepared on a machine ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    id: String,
    version: String,
    sha256: String,
    chrome: String,
    chrome_version: String,
}

/// One complete, unpacked version, as its installer recorded it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub version: Version,
    pub sha256: String,
    /// Chrome's executable, relative to the version's folder.
    pub chrome: String,
    pub chrome_version: String,
    pub folder: PathBuf,
}

fn relative(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.split('/').all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.as_bytes()[0].is_ascii_alphanumeric()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

/// The same rule the runner applies to its own folder.
pub fn prepared_at(root: &Path) -> Option<Prepared> {
    let mut found: Vec<Prepared> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = Version::parse(&name)?;
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            if !meta.is_dir() {
                return None;
            }
            let text = std::fs::read(entry.path().join(MARKER)).ok()?;
            let m: Marker = serde_json::from_slice(&text).ok()?;
            let chrome = entry.path().join(&m.chrome);
            let exe = std::fs::symlink_metadata(&chrome).ok()?;
            use std::os::unix::fs::PermissionsExt;
            (m.id == ID
                && m.version == name
                && catalog::sha256_hex(&m.sha256)
                && relative(&m.chrome)
                && catalog::dotted(&m.chrome_version)
                && exe.is_file()
                && exe.permissions().mode() & 0o100 != 0)
                .then(|| Prepared {
                    version,
                    sha256: m.sha256,
                    chrome: m.chrome,
                    chrome_version: m.chrome_version,
                    folder: entry.path(),
                })
        })
        .collect();
    found.sort_by_key(|p| p.version);
    found.pop()
}

/// Local's prepared browsers, if any.
pub fn local() -> Option<Prepared> {
    prepared_at(&local_root(STATE.get()?))
}

/// What a check receives, with the browsers at `mount`.
pub fn env(mount: &str, version: Version, chrome: &str) -> [(&'static str, String); 4] {
    [
        ("PLAYWRIGHT_BROWSERS_PATH", mount.to_owned()),
        ("PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD", "1".to_owned()),
        ("SF_CHROME", format!("{mount}/{chrome}")),
        ("SF_PLAYWRIGHT_VERSION", version.to_string()),
    ]
}

/// The Local sandbox's bind and variables, when the check uses the add-on.
/// The folder is mounted read-only at the path every Linux target uses.
/// `project`: the browsers of the project's own Playwright, instead of the
/// prepared ones.
pub fn sandbox_args(packs: &[String], project: Option<Prepared>) -> Result<Vec<OsString>> {
    if !packs.iter().any(|p| p == PACK) {
        return Ok(Vec::new());
    }
    Ok(binds(&project.or_else(local).context(NOT_PREPARED)?))
}

fn binds(p: &Prepared) -> Vec<OsString> {
    let mount = format!("{MOUNT}/{}", p.version);
    let mut args: Vec<OsString> = vec![
        "--ro-bind".into(),
        p.folder.clone().into(),
        mount.clone().into(),
        // Chrome renders with the machine's fonts, as in Live drive and on
        // a dev runner; without their configuration a check's screenshots
        // fall back to another face.
        "--ro-bind-try".into(),
        "/etc/fonts".into(),
        "/etc/fonts".into(),
    ];
    for (key, value) in env(&mount, p.version, &p.chrome) {
        args.extend(["--setenv".into(), key.into(), value.into()]);
    }
    args
}

// ---------- The project's own Playwright ----------

/// Lockfiles at the repository root that name an exact Playwright version.
pub const LOCKFILES: [&str; 5] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
];

/// Every exact `playwright-core` version a lockfile names. Mechanical: the
/// text is never shown, only compared.
pub fn lockfile_versions(name: &str, text: &str) -> BTreeSet<Version> {
    let mut found = BTreeSet::new();
    if matches!(name, "package-lock.json" | "npm-shrinkwrap.json") {
        if let Ok(lock) = serde_json::from_str::<Value>(text) {
            for (key, entry) in lock["packages"].as_object().into_iter().flatten() {
                if key == "node_modules/playwright-core"
                    || key.ends_with("/node_modules/playwright-core")
                {
                    found.extend(entry["version"].as_str().and_then(Version::parse));
                }
            }
            found.extend(
                lock["dependencies"]["playwright-core"]["version"]
                    .as_str()
                    .and_then(Version::parse),
            );
        }
        return found;
    }
    // pnpm, bun and Yarn 2+ write `playwright-core@<version>`; Yarn 1 writes
    // a range in the entry's key and the version on its own line.
    const KEY: &str = "playwright-core@";
    let mut entry = false;
    for line in text.lines() {
        let mut rest = line;
        while let Some(at) = rest.find(KEY) {
            rest = &rest[at + KEY.len()..];
            let spec = rest.strip_prefix("npm:").unwrap_or(rest);
            let end = spec
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(spec.len());
            let next = spec[end..].chars().next();
            if !matches!(next, Some(c) if c.is_ascii_alphanumeric() || c == '-' || c == '+') {
                found.extend(Version::parse(&spec[..end]));
            }
        }
        if !line.starts_with([' ', '\t']) {
            entry = line.contains(KEY);
        } else if entry && let Some(v) = line.trim().strip_prefix("version ") {
            found.extend(Version::parse(v.trim_matches('"')));
        }
    }
    found
}

// ---------- The pin's manifest ----------

pub fn manifest_path(state: &Path, c: &Component, version: Version) -> PathBuf {
    fetch::cache_path(state, c, version)
}

pub fn archive_path(state: &Path, c: &Component, version: Version, name: &str) -> PathBuf {
    manifest_path(state, c, version).with_file_name(format!("{name}.zip"))
}

/// The manifest a pin names: the bundled one, or an adopted one from the
/// cache whose bytes still hash to the pin.
pub async fn manifest(
    state: &Path,
    c: &Component,
    version: Version,
    sha256: &str,
) -> Option<Manifest> {
    if let Some(m) = c.manifest()
        && m.hash() == sha256
    {
        return Some(m);
    }
    let bytes = tokio::fs::read(manifest_path(state, c, version))
        .await
        .ok()?;
    if fetch::hex(&Sha256::digest(&bytes)) != sha256 {
        return None;
    }
    let m: Manifest = serde_json::from_slice(&bytes).ok()?;
    (m.valid(c.max_size) && m.version == version.to_string()).then_some(m)
}

/// Whether the pin is the bundled one with values still to be recorded.
/// The manifest of a version fetched before, by its own word: the folder is
/// the server's.
pub(super) async fn recorded(state: &Path, c: &Component, version: Version) -> Option<Manifest> {
    let bytes = tokio::fs::read(manifest_path(state, c, version))
        .await
        .ok()?;
    let m: Manifest = serde_json::from_slice(&bytes).ok()?;
    (m.valid(c.max_size) && !m.placeholder() && m.version == version.to_string()).then_some(m)
}

pub fn unavailable(c: &Component, pin_sha256: &str) -> bool {
    c.manifest()
        .is_some_and(|m| m.placeholder() && m.hash() == pin_sha256)
}

/// Each archive of the manifest from the cache, only when it matches.
pub async fn cached_archives(
    state: &Path,
    c: &Component,
    m: &Manifest,
) -> Option<Vec<(PathBuf, u64)>> {
    let version = Version::parse(&m.version)?;
    let mut files = Vec::new();
    for a in &m.archives {
        let path = archive_path(state, c, version, &a.name);
        if !verified(&path, &a.sha256, a.size).await {
            return None;
        }
        files.push((path, a.size));
    }
    Some(files)
}

async fn verified(path: &Path, sha256: &str, size: u64) -> bool {
    let Ok(meta) = tokio::fs::symlink_metadata(path).await else {
        return false;
    };
    if !meta.is_file() || meta.len() != size {
        return false;
    }
    let file = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(file)?, &mut hash)?;
        Ok(fetch::hex(&hash.finalize()))
    })
    .await
    .ok()
    .and_then(Result::ok)
    .is_some_and(|computed| computed == sha256)
}

// ---------- npm: the live list and one version's builds ----------

/// npm's dist-tags: full releases only, so pre-release tags never show.
pub fn dist_tags(body: &[u8]) -> Result<Vec<Version>, Problem> {
    let tags: BTreeMap<String, Value> =
        serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    let mut versions: Vec<_> = tags
        .values()
        .filter_map(Value::as_str)
        .filter_map(Version::parse)
        .collect();
    versions.sort();
    versions.dedup();
    Ok(versions)
}

pub async fn releases(up: &Upstream, package: &str) -> Result<Vec<Version>, Problem> {
    let url = up.url(
        "registry.npmjs.org",
        &format!("/-/package/{package}/dist-tags"),
    );
    dist_tags(&up.bytes(url, 64 * 1024, PLAYWRIGHT).await?)
}

/// One version's npm record: its integrity and its tarball, which must be
/// the registry's own path for this package and version.
pub fn version_record(
    body: &[u8],
    package: &str,
    version: Version,
) -> Result<(String, String), Problem> {
    let doc: Value = serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    let integrity = doc["dist"]["integrity"]
        .as_str()
        .filter(|s| catalog::integrity(s))
        .ok_or(Problem::Invalid)?;
    let expected = format!("/{package}/-/{package}-{version}.tgz");
    let tarball = doc["dist"]["tarball"].as_str().ok_or(Problem::Invalid)?;
    let path = reqwest::Url::parse(tarball)
        .ok()
        .filter(|u| {
            u.scheme() == "https"
                && u.host_str() == Some("registry.npmjs.org")
                && u.query().is_none()
        })
        .map(|u| u.path().to_owned());
    if doc["name"] != package
        || doc["version"] != version.to_string()
        || path != Some(expected.clone())
    {
        return Err(Problem::Invalid);
    }
    Ok((integrity.to_owned(), expected))
}

pub fn sha512_matches(bytes: &[u8], integrity: &str) -> bool {
    integrity
        .strip_prefix("sha512-")
        .is_some_and(|expected| STANDARD.encode(Sha512::digest(bytes)) == expected)
}

/// `browsers.json` from the package: build name → (revision, browser version).
pub fn browsers(body: &[u8]) -> Result<BTreeMap<String, (String, String)>, Problem> {
    #[derive(Deserialize)]
    struct Entry {
        name: String,
        revision: String,
        #[serde(default, rename = "browserVersion")]
        browser_version: String,
    }
    #[derive(Deserialize)]
    struct File {
        browsers: Vec<Entry>,
    }
    let file: File = serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    let mut out = BTreeMap::new();
    for e in file.browsers {
        let digits =
            (1..=10).contains(&e.revision.len()) && e.revision.bytes().all(|b| b.is_ascii_digit());
        if digits && (e.browser_version.is_empty() || catalog::dotted(&e.browser_version)) {
            out.insert(e.name, (e.revision, e.browser_version));
        }
    }
    Ok(out)
}

/// Read `package/browsers.json` out of the verified package, with a fixed
/// program and nothing from the package on its command line.
async fn read_browsers(tarball: &Path) -> Result<Vec<u8>, Problem> {
    const READ: &str = "import sys, tarfile\nwith tarfile.open(sys.argv[1], 'r:gz') as t:\n    m = t.getmember('package/browsers.json')\n    if not m.isfile() or m.size > 65536:\n        sys.exit(1)\n    sys.stdout.buffer.write(t.extractfile(m).read())\n";
    let mut cmd = crate::runner::process::command(Path::new("/usr/bin/python3"), Path::new("/"));
    cmd.args(["-I", "-S", "-c", READ]).arg(tarball);
    let text = tokio::time::timeout(
        Duration::from_secs(60),
        crate::runner::process::output(&mut cmd, 65536),
    )
    .await
    .map_err(|_| Problem::Invalid)?
    .map_err(|_| Problem::Invalid)?;
    Ok(text.into_bytes())
}

/// Where a version's builds are and how they unpack. The templates are for
/// Playwright 1.58 and later. 1.57 has the same builds at another address,
/// and older ones Playwright's own Chromium instead of Chrome for Testing.
fn layout(
    platform: &str,
    version: Version,
    archives: &[catalog::Archive],
    chrome: &str,
) -> (Vec<catalog::Archive>, String) {
    let mut archives = archives.to_vec();
    if version >= Version(1, 58, 0) {
        return (archives, chrome.to_owned());
    }
    let (suffix, program) = match platform {
        "windows" => ("win64", "chrome-win/chrome.exe"),
        "macos" => (
            "mac-arm64",
            "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
        ),
        _ => ("linux", "chrome-linux/chrome"),
    };
    for a in &mut archives {
        if matches!(a.name.as_str(), "chromium" | "chromium-headless-shell") {
            a.path = format!(
                "/dbazure/download/playwright/builds/chromium/{{revision}}/{}-{suffix}.zip",
                a.name
            );
        }
    }
    let program = if version >= Version(1, 57, 0) {
        chrome
    } else {
        program
    };
    (archives, program.to_owned())
}

/// Download and verify one version's browser builds into the cache. The
/// bundled version's hashes come from the pin list. A later version is
/// laid out from the same templates and hashed on this first download;
/// `pinned` (a pin recorded earlier) must then match the result.
pub async fn download(
    up: &Upstream,
    state: &Path,
    c: &Component,
    version: Version,
    pinned: Option<(&str, u64)>,
) -> Result<Fetched, Problem> {
    let catalog::Source::Playwright {
        package,
        archives,
        chrome,
        ..
    } = &c.source
    else {
        return Err(Problem::Invalid);
    };
    let (archives, chrome) = layout(&c.platform, version, archives, chrome);
    let target = manifest_path(state, c, version);
    let folder = target.parent().expect("cache folder").to_path_buf();
    fetch::private_dirs(state, &folder)
        .await
        .map_err(|_| Problem::Unreachable)?;
    let bundled = c.manifest().filter(|m| m.version == version.to_string());
    // A pin recorded earlier names its manifest; its hashes are the ones to match.
    let recorded = match pinned {
        Some((sha256, _)) => manifest(state, c, version, sha256).await,
        None => None,
    };
    let mut manifest = match (bundled, recorded) {
        (_, Some(m)) if !m.placeholder() => m,
        (_, Some(_)) => return Err(Problem::Invalid),
        (Some(m), None) if pinned.is_none_or(|(sha, _)| sha == m.hash()) => {
            if m.placeholder() {
                return Err(Problem::Invalid);
            }
            m
        }
        _ => {
            // The package names the builds: its own integrity is checked first.
            let record = up
                .bytes(
                    up.url("registry.npmjs.org", &format!("/{package}/{version}")),
                    MAX_JSON,
                    PLAYWRIGHT,
                )
                .await?;
            let (integrity, path) = version_record(&record, package, version)?;
            let tgz = folder.join(format!(".package-{}", Uuid::new_v4()));
            let saved = up
                .save(
                    up.url("registry.npmjs.org", &path),
                    MAX_TARBALL,
                    &tgz,
                    PLAYWRIGHT,
                )
                .await;
            let checked = match saved {
                Ok(_) => match tokio::fs::read(&tgz).await {
                    Ok(bytes) if sha512_matches(&bytes, &integrity) => read_browsers(&tgz).await,
                    Ok(_) => Err(Problem::Checksum),
                    Err(_) => Err(Problem::Unreachable),
                },
                Err(p) => Err(p),
            };
            let _ = tokio::fs::remove_file(&tgz).await;
            let builds = browsers(&checked?)?;
            let built: Vec<_> = archives
                .iter()
                // Older versions have no separate headless build.
                .filter(|a| a.name == "chromium" || builds.contains_key(&a.name))
                .map(|a| {
                    let (revision, browser_version) =
                        builds.get(&a.name).ok_or(Problem::Invalid)?;
                    if a.path.contains("{browser_version}") && browser_version.is_empty() {
                        return Err(Problem::Invalid);
                    }
                    Ok(a.built(revision, browser_version, 0, catalog::PLACEHOLDER))
                })
                .collect::<Result<_, _>>()?;
            let dir = built
                .iter()
                .find(|a| a.name == "chromium")
                .map(|a| a.dir.clone())
                .ok_or(Problem::Invalid)?;
            Manifest {
                version: version.to_string(),
                integrity,
                chrome: format!("{dir}/{chrome}"),
                archives: built,
            }
        }
    };
    // Each archive: the recorded hash must match; a first download records it.
    let mut left = c.max_size;
    for a in &mut manifest.archives {
        let path = archive_path(state, c, version, &a.name);
        let first = a.sha256 == catalog::PLACEHOLDER;
        if !first && verified(&path, &a.sha256, a.size).await {
            left = left.saturating_sub(a.size);
            continue;
        }
        let cap = if first { left } else { a.size.min(left) };
        let partial = folder.join(format!(".partial-{}", Uuid::new_v4()));
        let url = up.url(&a.host, &a.path);
        let result = up.save(url, cap, &partial, PLAYWRIGHT).await;
        let verdict = match result {
            Ok((sha, size)) if first => {
                a.sha256 = sha;
                a.size = size;
                Ok(())
            }
            Ok((sha, size)) if sha == a.sha256 && size == a.size => Ok(()),
            Ok(_) => Err(Problem::Checksum),
            Err(p) => Err(p),
        };
        if let Err(p) = verdict {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(p);
        }
        if tokio::fs::rename(&partial, &path).await.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(Problem::Unreachable);
        }
        left = left.saturating_sub(a.size);
    }
    if !manifest.valid(c.max_size) || manifest.placeholder() {
        return Err(Problem::Invalid);
    }
    let bytes = manifest.bytes();
    let sha256 = manifest.hash();
    if pinned.is_some_and(|(sha, size)| sha != sha256 || size != bytes.len() as u64) {
        return Err(Problem::Checksum);
    }
    let partial = folder.join(format!(".partial-{}", Uuid::new_v4()));
    let written = tokio::fs::write(&partial, &bytes).await.is_ok()
        && tokio::fs::rename(&partial, &target).await.is_ok();
    if !written {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(Problem::Unreachable);
    }
    Ok(Fetched {
        path: target,
        sha256,
        size: bytes.len() as u64,
    })
}

// ---------- Delivery ----------

/// The runner's `component` header: each archive's size and SHA-256, in the
/// order the bytes follow.
pub fn header(machine: Uuid, m: &Manifest, pin_sha256: &str) -> Value {
    let archives: Vec<_> = m
        .archives
        .iter()
        .map(|a| json!({"name": a.name, "dir": a.dir, "size": a.size, "sha256": a.sha256}))
        .collect();
    json!({"protocol": 1, "operation": "component", "machine": machine, "id": ID,
        "version": m.version, "sha256": pin_sha256, "size": m.total(), "signer": "",
        "archives": archives, "chrome": m.chrome, "chrome_version": m.chrome_version()})
}

/// Unpack on the server itself, with the runner's own verified unpack.
pub async fn install_local(state: &Path, header: Value, files: &[(PathBuf, u64)]) -> Result<Value> {
    install_at(state, &local_root(state), header, files).await
}

/// The same into another folder of that name. It keeps one version there.
pub(super) async fn install_at(
    state: &Path,
    root: &Path,
    header: Value,
    files: &[(PathBuf, u64)],
) -> Result<Value> {
    let parent = root.parent().context("components folder")?;
    fetch::private_dirs(state, parent).await?;
    let mut cmd = crate::runner::process::command(Path::new("/usr/bin/python3"), parent);
    cmd.args([
        "-I",
        "-c",
        include_str!("../../scripts/subfloor-dev-runner"),
        "--browser-local",
    ])
    .arg(root);
    let mut line = serde_json::to_vec(&header)?;
    line.push(b'\n');
    let (status, out, sent) = crate::runner::process::stream(&mut cmd, line, files, 4096).await?;
    ensure!(
        status.success() && sent && !out.truncated,
        "The local unpack did not finish"
    );
    let value: Value = serde_json::from_slice(&out.bytes)?;
    ensure!(
        value["component"]["id"] == ID && value["component"]["version"] == header["version"],
        "Mismatched unpack response"
    );
    Ok(value)
}

/// A test box gets one gzip tarball of the unpacked folder, made once per
/// version from Local's verified copy, and checks its SHA-256 before use.
pub async fn box_tarball(
    state: &Path,
    c: &Component,
    p: &Prepared,
) -> Result<(PathBuf, String, u64)> {
    let path = manifest_path(state, c, p.version).with_file_name("box.tar.gz");
    let sums = path.with_file_name("box.tar.gz.sha256");
    if let (Ok(meta), Ok(sum)) = (
        tokio::fs::symlink_metadata(&path).await,
        tokio::fs::read_to_string(&sums).await,
    ) && meta.is_file()
        && let Some((sha, source)) = sum.trim().split_once(' ')
        && source == p.sha256
        && verified(&path, sha, meta.len()).await
    {
        return Ok((path, sha.to_owned(), meta.len()));
    }
    let partial = path.with_file_name(format!(".partial-{}", Uuid::new_v4()));
    let mut cmd = crate::runner::process::command(Path::new("/usr/bin/tar"), &p.folder);
    cmd.args([
        "--sort=name",
        "--owner=0",
        "--group=0",
        "--numeric-owner",
        "--mtime=@0",
        "-czf",
    ])
    .arg(&partial)
    .args(["-C"])
    .arg(&p.folder)
    .arg(".");
    let made = tokio::time::timeout(
        Duration::from_secs(900),
        crate::runner::process::output(&mut cmd, 4096),
    )
    .await;
    if !matches!(made, Ok(Ok(_))) {
        let _ = tokio::fs::remove_file(&partial).await;
        anyhow::bail!("Cannot pack the browsers for a test box");
    }
    let file = partial.clone();
    let sha = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(file)?, &mut hash)?;
        Ok(fetch::hex(&hash.finalize()))
    })
    .await??;
    tokio::fs::rename(&partial, &path).await?;
    tokio::fs::write(&sums, format!("{sha} {}\n", p.sha256)).await?;
    let size = tokio::fs::metadata(&path).await?.len();
    Ok((path, sha, size))
}

/// The box-side check that this pin's browsers are already there (a
/// rolling box keeps them between leases). Prints `present`.
pub fn box_present(version: Version, pin_sha256: &str) -> String {
    assert!(catalog::sha256_hex(pin_sha256));
    format!(
        "( m=\"${{SF_BOX_ROOT:-}}{MOUNT}/{version}/{MARKER}\"; \
         if [ -f \"$m\" ] && grep -qF {pin_sha256} \"$m\"; then echo present; fi )"
    )
}

/// Chrome on the box: prints `ok`, then `missing` when ldd finds a library
/// Chrome needs is absent. Nothing is installed from a package manager.
pub fn box_check(version: Version, chrome: &str) -> String {
    assert!(relative(chrome));
    format!(
        "( set -e; d=\"${{SF_BOX_ROOT:-}}{MOUNT}/{version}\"; test -x \"$d/{chrome}\"; echo ok; \
         for f in \"$d/{chrome}\" \"$d\"/chromium_headless_shell-*/*/chrome-headless-shell; do \
           [ -e \"$f\" ] || continue; if ldd \"$f\" 2>/dev/null | grep -q 'not found'; then echo missing; break; fi; \
         done )"
    )
}

/// The box-side install, as the box account with sudo: receive the tarball,
/// check its SHA-256, unpack into `/opt/subfloor/browser/<version>`, keep
/// only that version, then the same check as `box_check`. Every value is
/// the host's own, never typed.
pub fn box_install(version: Version, sha256: &str, chrome: &str) -> String {
    assert!(catalog::sha256_hex(sha256));
    format!(
        "( set -e; R=\"${{SF_BOX_ROOT:-}}\"; S=''; [ \"$(id -u)\" = 0 ] || S='sudo -n'; \
         d=\"$R{MOUNT}\"; t=\"$d/.incoming\"; $S mkdir -p \"$d\"; $S rm -rf \"$t\"; $S mkdir -m 755 \"$t\"; \
         $S sh -c 'cat > \"$1\"' sh \"$t/box.tar.gz\"; \
         test \"$($S sha256sum \"$t/box.tar.gz\" | cut -d' ' -f1)\" = {sha256}; \
         $S mkdir -m 755 \"$t/{version}\"; $S tar -xzf \"$t/box.tar.gz\" -C \"$t/{version}\" --no-same-owner; \
         $S rm -rf \"$d/{version}\"; $S mv \"$t/{version}\" \"$d/{version}\"; $S rm -rf \"$t\"; \
         for old in \"$d\"/*; do [ -e \"$old\" ] || continue; [ \"$old\" = \"$d/{version}\" ] || $S rm -rf \"$old\"; done ) && {}",
        box_check(version, chrome)
    )
}

/// The variables an agent's box command receives: host-written exports
/// in front of its own quoted words.
pub fn box_env(version: Version, chrome: &str) -> String {
    assert!(relative(chrome));
    let mount = format!("\"${{SF_BOX_ROOT:-}}\"{MOUNT}/{version}");
    format!(
        "export PLAYWRIGHT_BROWSERS_PATH={mount} PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
         SF_CHROME={mount}/{chrome} SF_PLAYWRIGHT_VERSION={version}; "
    )
}

/// The pack layer's identity on a box or a Ready image: each component of
/// the project's packs with its pinned version and hash. A changed pin
/// changes the hash, so a Ready image built with the old one is stale.
pub fn packs_hash(packs: &[String], pins: &[(String, String, String, String)]) -> String {
    let mut lines: Vec<_> = pins
        .iter()
        .filter(|(_, pack, _, _)| packs.contains(pack))
        .map(|(id, _, version, sha)| format!("{id} {version} {sha}\n"))
        .collect();
    lines.sort();
    fetch::hex(&Sha256::digest(lines.concat()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockfiles_name_exact_versions_only() {
        let npm = r#"{"lockfileVersion":3,"packages":{"":{"devDependencies":{"@playwright/test":"^1.57.0"}},
            "node_modules/@playwright/test":{"version":"1.57.0"},
            "node_modules/playwright-core":{"version":"1.57.0"},
            "packages/web/node_modules/playwright-core":{"version":"1.56.1"}}}"#;
        let v = |s| Version::parse(s).unwrap();
        assert_eq!(
            lockfile_versions("package-lock.json", npm),
            BTreeSet::from([v("1.57.0"), v("1.56.1")])
        );
        let old =
            r#"{"lockfileVersion":1,"dependencies":{"playwright-core":{"version":"1.40.0"}}}"#;
        assert_eq!(
            lockfile_versions("package-lock.json", old),
            BTreeSet::from([v("1.40.0")])
        );
        let pnpm = "packages:\n\n  playwright-core@1.57.0:\n    resolution: {integrity: sha512-x}\n  '@playwright/test@1.57.0':\n    dependencies:\n      playwright: 1.57.0\n  playwright@1.57.0-beta-1:\n";
        assert_eq!(
            lockfile_versions("pnpm-lock.yaml", pnpm),
            BTreeSet::from([v("1.57.0")])
        );
        let yarn1 = "\"playwright-core@^1.57.0\", playwright-core@1.57.0:\n  version \"1.57.0\"\n  resolved \"x\"\n\nother@1.0.0:\n  version \"9.9.9\"\n";
        assert_eq!(
            lockfile_versions("yarn.lock", yarn1),
            BTreeSet::from([v("1.57.0")])
        );
        let berry = "\"playwright-core@npm:1.58.0\":\n  version: 1.58.0\n";
        assert_eq!(
            lockfile_versions("yarn.lock", berry),
            BTreeSet::from([v("1.58.0")])
        );
        let bun = r#"{ "packages": { "playwright-core": ["playwright-core@1.57.0", "", {}, "sha512-x"] } }"#;
        assert_eq!(
            lockfile_versions("bun.lock", bun),
            BTreeSet::from([v("1.57.0")])
        );
        assert!(lockfile_versions("yarn.lock", "playwright-core@1.57.0-alpha:\n").is_empty());
        assert!(lockfile_versions("package-lock.json", "not json").is_empty());
    }

    #[test]
    fn older_versions_have_their_own_builds() {
        for (platform, suffix, old) in [
            ("linux", "linux", "chrome-linux/chrome"),
            ("windows", "win64", "chrome-win/chrome.exe"),
            (
                "macos",
                "mac-arm64",
                "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
            ),
        ] {
            let c = catalog::find(ID, platform).unwrap();
            let catalog::Source::Playwright {
                archives, chrome, ..
            } = &c.source
            else {
                unreachable!()
            };
            let at = |version| {
                let (found, program) = layout(platform, version, archives, chrome);
                (found[0].path.clone(), found[1].path.clone(), program)
            };
            let current = at(Version(1, 58, 0));
            assert!(current.0.starts_with("/builds/cft/") && current.2 == *chrome);
            let folder = "/dbazure/download/playwright/builds/chromium/{revision}";
            let paths = (
                format!("{folder}/chromium-{suffix}.zip"),
                format!("{folder}/chromium-headless-shell-{suffix}.zip"),
            );
            assert_eq!(
                at(Version(1, 57, 0)),
                (paths.0.clone(), paths.1.clone(), chrome.clone())
            );
            assert_eq!(at(Version(1, 56, 1)), (paths.0, paths.1, old.to_owned()));
        }
    }

    #[test]
    fn npm_records_are_read_strictly() {
        assert_eq!(
            dist_tags(br#"{"latest":"1.57.0","next":"1.58.0-alpha-2025","beta":"1.58.0-beta-1","old":"1.56.1"}"#)
                .unwrap(),
            vec![Version(1, 56, 1), Version(1, 57, 0)]
        );
        assert_eq!(dist_tags(b"[]"), Err(Problem::Invalid));
        let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(b"package")));
        let record = |name: &str, version: &str, tarball: &str| {
            json!({"name": name, "version": version,
                   "dist": {"integrity": integrity, "tarball": tarball}})
            .to_string()
        };
        let v = Version(1, 57, 0);
        let good = record(
            "playwright-core",
            "1.57.0",
            "https://registry.npmjs.org/playwright-core/-/playwright-core-1.57.0.tgz",
        );
        assert_eq!(
            version_record(good.as_bytes(), "playwright-core", v),
            Ok((
                integrity.clone(),
                "/playwright-core/-/playwright-core-1.57.0.tgz".into()
            ))
        );
        for bad in [
            record(
                "playwright-core",
                "1.57.0",
                "https://evil.example/playwright-core/-/playwright-core-1.57.0.tgz",
            ),
            record(
                "playwright-core",
                "1.57.0",
                "http://registry.npmjs.org/playwright-core/-/playwright-core-1.57.0.tgz",
            ),
            record(
                "playwright-core",
                "1.57.0",
                "https://registry.npmjs.org/other/-/other-1.57.0.tgz",
            ),
            record(
                "playwright-core",
                "1.56.0",
                "https://registry.npmjs.org/playwright-core/-/playwright-core-1.57.0.tgz",
            ),
            record(
                "playwright",
                "1.57.0",
                "https://registry.npmjs.org/playwright-core/-/playwright-core-1.57.0.tgz",
            ),
        ] {
            assert_eq!(
                version_record(bad.as_bytes(), "playwright-core", v),
                Err(Problem::Invalid),
                "{bad}"
            );
        }
        assert!(sha512_matches(b"package", &integrity));
        assert!(!sha512_matches(b"other", &integrity));
        let listed = browsers(br#"{"comment":"x","browsers":[{"name":"chromium","revision":"1200","browserVersion":"143.0.7499.4"},
            {"name":"ffmpeg","revision":"1011"},{"name":"webkit","revision":"../x"}]}"#).unwrap();
        assert_eq!(
            listed,
            BTreeMap::from([
                ("chromium".into(), ("1200".into(), "143.0.7499.4".into())),
                ("ffmpeg".into(), ("1011".into(), String::new()))
            ])
        );
    }

    #[test]
    fn a_placeholder_pin_is_unavailable_and_a_recorded_one_is_not() {
        use catalog::tests::{PLACEHOLDER_PINS, filled};
        let placeholder = catalog::parse(PLACEHOLDER_PINS).unwrap().remove(0);
        assert!(unavailable(&placeholder, &placeholder.sha256));
        // An adopted pin is never the bundled placeholder.
        assert!(!unavailable(&placeholder, &"a".repeat(64)));
        let recorded = catalog::parse(&filled(PLACEHOLDER_PINS)).unwrap().remove(0);
        assert!(!unavailable(&recorded, &recorded.sha256));
    }

    #[test]
    fn a_later_version_is_laid_out_from_the_same_templates() {
        // Trust on first use: a version the owner adopts gets the bundled
        // pin's hosts and paths with its own revision and browser version.
        let c = catalog::parse(&catalog::tests::filled(catalog::tests::PLACEHOLDER_PINS))
            .unwrap()
            .remove(0);
        let catalog::Source::Playwright { archives, .. } = &c.source else {
            panic!("a Playwright source");
        };
        let built: Vec<_> = archives
            .iter()
            .map(|a| a.built("1300", "170.0.8000.1", 0, catalog::PLACEHOLDER))
            .map(|b| (b.host, b.path, b.dir))
            .collect();
        assert_eq!(
            built,
            [
                (
                    "cdn.playwright.dev".to_owned(),
                    "/builds/cft/170.0.8000.1/linux64/chrome-linux64.zip".to_owned(),
                    "chromium-1300".to_owned()
                ),
                (
                    "cdn.playwright.dev".to_owned(),
                    "/builds/cft/170.0.8000.1/linux64/chrome-headless-shell-linux64.zip".to_owned(),
                    "chromium_headless_shell-1300".to_owned()
                ),
                (
                    "cdn.playwright.dev".to_owned(),
                    "/dbazure/download/playwright/builds/ffmpeg/1300/ffmpeg-linux.zip".to_owned(),
                    "ffmpeg-1300".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_local_check_sees_the_browsers_read_only_and_the_fonts() {
        let p = Prepared {
            version: Version(1, 66, 1),
            sha256: "c".repeat(64),
            chrome: "chromium-1260/chrome-linux64/chrome".into(),
            chrome_version: "161.0.8219.4".into(),
            folder: PathBuf::from("/state/components/browser/1.66.1"),
        };
        let args: Vec<_> = binds(&p)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let has = |words: &[&str]| args.windows(words.len()).any(|w| w == words);
        assert!(has(&[
            "--ro-bind",
            "/state/components/browser/1.66.1",
            "/opt/subfloor/browser/1.66.1"
        ]));
        assert!(has(&["--ro-bind-try", "/etc/fonts", "/etc/fonts"]));
        assert!(has(&[
            "--setenv",
            "SF_CHROME",
            "/opt/subfloor/browser/1.66.1/chromium-1260/chrome-linux64/chrome"
        ]));
        assert!(!args.iter().any(|a| a == "--bind"), "never writable");
    }

    #[test]
    fn checks_and_boxes_get_the_same_variables() {
        let v = Version(1, 57, 0);
        let vars = env(
            "/opt/subfloor/browser/1.57.0",
            v,
            "chromium-1200/chrome-linux64/chrome",
        );
        assert_eq!(
            vars.clone().map(|(k, _)| k),
            [
                "PLAYWRIGHT_BROWSERS_PATH",
                "PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD",
                "SF_CHROME",
                "SF_PLAYWRIGHT_VERSION"
            ]
        );
        assert_eq!(
            vars[2].1,
            "/opt/subfloor/browser/1.57.0/chromium-1200/chrome-linux64/chrome"
        );
        assert_eq!(
            box_env(v, "chromium-1200/chrome-linux64/chrome"),
            "export PLAYWRIGHT_BROWSERS_PATH=\"${SF_BOX_ROOT:-}\"/opt/subfloor/browser/1.57.0 \
             PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
             SF_CHROME=\"${SF_BOX_ROOT:-}\"/opt/subfloor/browser/1.57.0/chromium-1200/chrome-linux64/chrome \
             SF_PLAYWRIGHT_VERSION=1.57.0; "
        );
        let command = box_install(v, &"a".repeat(64), "chromium-1200/chrome-linux64/chrome");
        assert!(command.contains("/opt/subfloor/browser") && command.contains(&"a".repeat(64)));
        assert!(box_present(v, &"b".repeat(64)).contains(".subfloor-component.json"));
        assert!(
            !relative("../etc") && !relative("/abs") && !relative("a//b") && relative("a/b-1.c")
        );
    }

    #[test]
    fn the_pack_layer_hash_follows_the_pins() {
        let pins = vec![
            (
                "playwright-browsers".to_owned(),
                "browser".to_owned(),
                "1.57.0".to_owned(),
                "a".repeat(64),
            ),
            (
                "dos-win-mcp".to_owned(),
                "windows".to_owned(),
                "0.5.0".to_owned(),
                "b".repeat(64),
            ),
        ];
        let browser = vec!["browser".to_owned(), "linux".to_owned()];
        let one = packs_hash(&browser, &pins);
        assert_eq!(one, packs_hash(&browser, &pins));
        assert_ne!(one, packs_hash(&["linux".to_owned()], &pins));
        let mut moved = pins.clone();
        moved[0].2 = "1.58.0".into();
        assert_ne!(one, packs_hash(&browser, &moved));
        let mut other = pins.clone();
        other[1].2 = "0.6.0".into();
        assert_eq!(
            one,
            packs_hash(&browser, &other),
            "only the project's packs count"
        );
    }

    #[test]
    fn prepared_folders_are_read_strictly() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert_eq!(prepared_at(root), None);
        let folder = root.join("1.57.0");
        let chrome = folder.join("chromium-1200/chrome-linux64/chrome");
        std::fs::create_dir_all(chrome.parent().unwrap()).unwrap();
        std::fs::write(&chrome, "").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&chrome, std::fs::Permissions::from_mode(0o755)).unwrap();
        let marker = |version: &str, chrome: &str| {
            json!({"id": ID, "version": version, "sha256": "c".repeat(64), "chrome": chrome,
                   "chrome_version": "143.0.7499.4"})
            .to_string()
        };
        std::fs::write(
            folder.join(MARKER),
            marker("1.57.0", "chromium-1200/chrome-linux64/chrome"),
        )
        .unwrap();
        let found = prepared_at(root).unwrap();
        assert_eq!(
            (found.version, found.chrome_version.as_str()),
            (Version(1, 57, 0), "143.0.7499.4")
        );
        std::fs::write(
            folder.join(MARKER),
            marker("1.58.0", "chromium-1200/chrome-linux64/chrome"),
        )
        .unwrap();
        assert_eq!(prepared_at(root), None, "the folder names the version");
        std::fs::write(folder.join(MARKER), marker("1.57.0", "../../bin/sh")).unwrap();
        assert_eq!(prepared_at(root), None);
        std::fs::write(
            folder.join(MARKER),
            marker("1.57.0", "chromium-1200/chrome-linux64/chrome"),
        )
        .unwrap();
        std::fs::set_permissions(&chrome, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(prepared_at(root), None, "Chrome must be executable");
    }
}
