//! The server's only download path for components. Requests go to an
//! allow-list of exact hosts per source, redirects only to that source's
//! own list, every body has a size cap, and an installer is kept only when
//! the release's checksum file, GitHub's asset digest and the server's own
//! SHA-256 agree (and the pin's, when one is recorded). Playwright's
//! browser builds have their own path in `browser.rs` over the same GET.
//! Nothing fetched here is ever shown to an operator: problems are fixed
//! codes.
use super::catalog::{Component, PLAYWRIGHT_ARCHIVE_HOST, Source, Version, sha256_hex};
use reqwest::{StatusCode, Url, header};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

/// Where a source's requests may start and where they may be redirected.
/// A redirect rule is `(from host, to host, path prefix)`: one hop from the
/// first host to a path under the prefix on the second.
#[derive(Clone, Copy)]
pub struct Hosts {
    start: &'static [&'static str],
    redirect: &'static [(&'static str, &'static str, &'static str)],
}

/// GitHub: API and release pages, redirected only to its two asset hosts.
pub const GITHUB: Hosts = Hosts {
    start: &["api.github.com", "github.com"],
    redirect: &[
        ("api.github.com", "objects.githubusercontent.com", "/"),
        (
            "api.github.com",
            "release-assets.githubusercontent.com",
            "/",
        ),
        ("github.com", "objects.githubusercontent.com", "/"),
        ("github.com", "release-assets.githubusercontent.com", "/"),
    ],
};

/// Playwright: npm's registry (no redirect) and the archive host, which
/// sends Chrome for Testing to Google's public bucket for it and ffmpeg to
/// Playwright's Microsoft host. Nothing else.
pub const PLAYWRIGHT: Hosts = Hosts {
    start: &["registry.npmjs.org", PLAYWRIGHT_ARCHIVE_HOST],
    redirect: &[
        (
            PLAYWRIGHT_ARCHIVE_HOST,
            "storage.googleapis.com",
            "/chrome-for-testing-public/",
        ),
        (
            PLAYWRIGHT_ARCHIVE_HOST,
            "playwright.download.prss.microsoft.com",
            "/",
        ),
    ],
};
pub(crate) const MAX_JSON: u64 = 1 << 20;
pub(crate) const MAX_SUMS: u64 = 16 * 1024;
const MAX_HOPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The release host could not be reached or answered with an error.
    Unreachable,
    /// The checksums disagree with each other or with the pin.
    Checksum,
    /// The release is malformed, too large, lacks a file or redirects off the list.
    Invalid,
}

impl Problem {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Checksum => "checksum",
            Self::Invalid => "invalid",
        }
    }
}

/// Production: exact HTTPS hosts. Tests: one loopback origin stands in for
/// every host (SF_COMPONENTS_UPSTREAM=http://127.0.0.1:<port>).
fn start_allowed(url: &Url, origin: Option<&str>, hosts: Hosts) -> bool {
    plain(url)
        && match origin {
            Some(o) => url.origin().ascii_serialization() == o,
            None => https(url).is_some_and(|h| hosts.start.contains(&h)),
        }
}

/// One hop from `from` (already allowed) to `to`.
fn redirect_allowed(from: &Url, to: &Url, origin: Option<&str>, hosts: Hosts) -> bool {
    plain(to)
        && match origin {
            Some(o) => to.origin().ascii_serialization() == o,
            None => https(from).zip(https(to)).is_some_and(|(from, host)| {
                hosts
                    .redirect
                    .iter()
                    .any(|&(f, t, prefix)| f == from && t == host && to.path().starts_with(prefix))
            }),
        }
}

/// The host of a plain HTTPS URL on the default port.
fn https(url: &Url) -> Option<&str> {
    (url.scheme() == "https" && url.port().is_none())
        .then(|| url.host_str())
        .flatten()
}

fn plain(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none() && url.fragment().is_none()
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Full releases only: drafts, pre-releases and odd tags are never offered.
pub fn releases(body: &[u8]) -> Result<Vec<Version>, Problem> {
    let listed: Vec<Listed> = serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    Ok(listed
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Version::from_tag(&r.tag_name))
        .collect())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// GitHub's record of the uploaded file: its size and SHA-256.
pub fn asset(body: &[u8], version: Version, file: &str) -> Result<(u64, String), Problem> {
    release_asset(body, &version.tag(), false, file)
}

/// The same record for an exact tag. Pre-releases count only when asked
/// for (the server's own alpha line is published as pre-releases).
pub fn release_asset(
    body: &[u8],
    tag: &str,
    prerelease: bool,
    file: &str,
) -> Result<(u64, String), Problem> {
    let release: Release = serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    if release.tag_name != tag || release.draft || (release.prerelease && !prerelease) {
        return Err(Problem::Invalid);
    }
    let mut found = release.assets.iter().filter(|a| a.name == file);
    let a = found.next().ok_or(Problem::Invalid)?;
    if found.next().is_some() {
        return Err(Problem::Invalid);
    }
    let digest = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| sha256_hex(d))
        .ok_or(Problem::Invalid)?;
    Ok((a.size, digest.to_owned()))
}

/// The one `<sha256>  <file>` line for this file in a release's sums file.
pub fn listed_sum(body: &[u8], file: &str) -> Result<String, Problem> {
    let text = std::str::from_utf8(body).map_err(|_| Problem::Invalid)?;
    let mut found = text.lines().filter_map(|line| {
        let (sum, name) = line.split_once("  ")?;
        (name == file).then_some(sum)
    });
    let sum = found.next().ok_or(Problem::Invalid)?;
    if found.next().is_some() || !sha256_hex(sum) {
        return Err(Problem::Invalid);
    }
    Ok(sum.to_owned())
}

/// What one fetch saw. Every disagreement refuses the download separately.
pub struct Evidence<'a> {
    pub listed: &'a str,
    pub digest: &'a str,
    pub asset_size: u64,
    pub computed: &'a str,
    pub size: u64,
    /// A pin recorded earlier (the bundled one): it must match too.
    pub pinned: Option<(&'a str, u64)>,
}

pub fn verify(e: &Evidence, max: u64) -> Result<(), Problem> {
    if e.size > max || e.asset_size > max {
        return Err(Problem::Invalid);
    }
    if e.listed != e.computed
        || e.digest != e.computed
        || e.asset_size != e.size
        || e.pinned
            .is_some_and(|(sha, size)| sha != e.computed || size != e.size)
    {
        return Err(Problem::Checksum);
    }
    Ok(())
}

/// The verified file: where it is kept, its SHA-256 and size.
pub struct Fetched {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

pub struct Upstream {
    client: reqwest::Client,
    origin: Option<String>,
}

pub fn cache_path(state: &Path, c: &Component, version: Version) -> PathBuf {
    state
        .join("components")
        .join(c.folder())
        .join(version.to_string())
        .join(&c.file)
}

impl Upstream {
    pub fn new() -> anyhow::Result<Self> {
        Self::with("SF_COMPONENTS_UPSTREAM", "subfloor-components")
    }

    /// The server's own releases: the same rules, its own test variable.
    pub fn for_updates() -> anyhow::Result<Self> {
        Self::with("SF_UPDATES_UPSTREAM", "subfloor-updates")
    }

    fn with(variable: &str, agent: &'static str) -> anyhow::Result<Self> {
        let origin = std::env::var(variable)
            .ok()
            .and_then(|raw| crate::vault::providers::loopback_origin(&raw));
        let client = reqwest::Client::builder()
            .https_only(origin.is_none())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .user_agent(agent)
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { client, origin })
    }

    pub(crate) fn url(&self, host: &str, path: &str) -> String {
        match &self.origin {
            Some(o) => format!("{o}{path}"),
            None => format!("https://{host}{path}"),
        }
    }

    /// One GET, following redirects only within the source's own list.
    pub(super) async fn get(
        &self,
        url: String,
        cap: u64,
        wait: Duration,
        hosts: Hosts,
    ) -> Result<reqwest::Response, Problem> {
        let origin = self.origin.as_deref();
        let mut url = Url::parse(&url).map_err(|_| Problem::Invalid)?;
        if !start_allowed(&url, origin, hosts) {
            return Err(Problem::Invalid);
        }
        for _ in 0..MAX_HOPS {
            let response = self
                .client
                .get(url.clone())
                .header(
                    header::ACCEPT,
                    "application/vnd.github+json, application/octet-stream",
                )
                .timeout(wait)
                .send()
                .await
                .map_err(|_| Problem::Unreachable)?;
            let status = response.status();
            if status.is_redirection() {
                let next = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| url.join(v).ok())
                    .ok_or(Problem::Invalid)?;
                if !redirect_allowed(&url, &next, origin, hosts) {
                    return Err(Problem::Invalid);
                }
                url = next;
                continue;
            }
            return match status {
                StatusCode::OK if response.content_length().is_none_or(|n| n <= cap) => {
                    Ok(response)
                }
                StatusCode::OK | StatusCode::NOT_FOUND | StatusCode::GONE => Err(Problem::Invalid),
                _ => Err(Problem::Unreachable),
            };
        }
        Err(Problem::Invalid)
    }

    pub(crate) async fn bytes(
        &self,
        url: String,
        cap: u64,
        hosts: Hosts,
    ) -> Result<Vec<u8>, Problem> {
        let mut response = self.get(url, cap, Duration::from_secs(30), hosts).await?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Problem::Unreachable)? {
            if (body.len() + chunk.len()) as u64 > cap {
                return Err(Problem::Invalid);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// Full releases newer or older, as the live list shows them.
    pub async fn releases(&self, c: &Component) -> Result<Vec<Version>, Problem> {
        match &c.source {
            Source::Github { repo, .. } => {
                let url = self.url(
                    "api.github.com",
                    &format!("/repos/{repo}/releases?per_page=30"),
                );
                releases(&self.bytes(url, MAX_JSON, GITHUB).await?)
            }
            Source::Playwright { package, .. } => super::browser::releases(self, package).await,
        }
    }

    /// Download and verify one version into the cache. A partial or refused
    /// download is removed; an existing cached file is only replaced whole.
    pub async fn download(
        &self,
        state: &Path,
        c: &Component,
        version: Version,
        pinned: Option<(&str, u64)>,
    ) -> Result<Fetched, Problem> {
        let (repo, sums) = match &c.source {
            Source::Github { repo, sums } => (repo, sums),
            Source::Playwright { .. } => {
                return super::browser::download(self, state, c, version, pinned).await;
            }
        };
        let tag = version.tag();
        let release = self
            .bytes(
                self.url(
                    "api.github.com",
                    &format!("/repos/{repo}/releases/tags/{tag}"),
                ),
                MAX_JSON,
                GITHUB,
            )
            .await?;
        let (asset_size, digest) = asset(&release, version, &c.file)?;
        if asset_size > c.max_size {
            return Err(Problem::Invalid);
        }
        let listed = listed_sum(
            &self
                .bytes(
                    self.url(
                        "github.com",
                        &format!("/{repo}/releases/download/{tag}/{sums}"),
                    ),
                    MAX_SUMS,
                    GITHUB,
                )
                .await?,
            &c.file,
        )?;
        let target = cache_path(state, c, version);
        let folder = target.parent().expect("cache folder");
        private_dirs(state, folder)
            .await
            .map_err(|_| Problem::Unreachable)?;
        let partial = folder.join(format!(".partial-{}", uuid::Uuid::new_v4()));
        let url = self.url(
            "github.com",
            &format!("/{repo}/releases/download/{tag}/{}", c.file),
        );
        let result = self.save(url, c.max_size, &partial, GITHUB).await;
        let checked = result.and_then(|(computed, size)| {
            verify(
                &Evidence {
                    listed: &listed,
                    digest: &digest,
                    asset_size,
                    computed: &computed,
                    size,
                    pinned,
                },
                c.max_size,
            )
            .map(|()| (computed, size))
        });
        let (sha256, size) = match checked {
            Ok(v) => v,
            Err(p) => {
                let _ = tokio::fs::remove_file(&partial).await;
                return Err(p);
            }
        };
        if tokio::fs::rename(&partial, &target).await.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(Problem::Unreachable);
        }
        Ok(Fetched {
            path: target,
            sha256,
            size,
        })
    }

    pub(crate) async fn save(
        &self,
        url: String,
        cap: u64,
        path: &Path,
        hosts: Hosts,
    ) -> Result<(String, u64), Problem> {
        let mut response = self.get(url, cap, Duration::from_secs(900), hosts).await?;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .await
            .map_err(|_| Problem::Unreachable)?;
        let mut hash = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|_| Problem::Unreachable)? {
            size += chunk.len() as u64;
            if size > cap {
                return Err(Problem::Invalid);
            }
            hash.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|_| Problem::Unreachable)?;
        }
        file.sync_all().await.map_err(|_| Problem::Unreachable)?;
        Ok((hex(&hash.finalize()), size))
    }
}

/// The cached file of a pin, only when its bytes still match the pin.
pub async fn cached(
    state: &Path,
    c: &Component,
    version: Version,
    sha256: &str,
    size: u64,
) -> Option<PathBuf> {
    let path = cache_path(state, c, version);
    let meta = tokio::fs::symlink_metadata(&path).await.ok()?;
    if !meta.is_file() || meta.len() != size {
        return None;
    }
    let file = path.clone();
    let computed = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(file)?, &mut hash)?;
        Ok(hex(&hash.finalize()))
    })
    .await
    .ok()?
    .ok()?;
    (computed == sha256).then_some(path)
}

/// Keep only the cached versions still named by a pin.
pub async fn prune(state: &Path, c: &Component, keep: &[String]) {
    let root = state.join("components").join(c.folder());
    let Ok(mut entries) = tokio::fs::read_dir(&root).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !keep.contains(&name) && entry.file_type().await.is_ok_and(|t| t.is_dir()) {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

pub(super) async fn private_dirs(state: &Path, folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(folder)?;
    let root = state.join("components");
    let mut dir = folder.to_path_buf();
    while dir.starts_with(&root) {
        let meta = std::fs::symlink_metadata(&dir)?;
        if !meta.is_dir() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        if !dir.pop() {
            break;
        }
    }
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn requests_start_and_redirect_only_on_the_list() {
        let start_allowed = |u: &Url, o| start_allowed(u, o, GITHUB);
        let release = url("https://github.com/a/b/releases/download/v1.0.0/x");
        let redirect_allowed = |u: &Url, o| redirect_allowed(&release, u, o, GITHUB);
        assert!(start_allowed(
            &url("https://api.github.com/repos/a/b/releases"),
            None
        ));
        assert!(start_allowed(
            &url("https://github.com/a/b/releases/download/v1.0.0/x"),
            None
        ));
        for bad in [
            "http://github.com/x",
            "https://github.com:8443/x",
            "https://user@github.com/x",
            "https://github.com.example.test/x",
            "https://objects.githubusercontent.com/x",
            "https://raw.githubusercontent.com/x",
            "https://127.0.0.1/x",
        ] {
            assert!(!start_allowed(&url(bad), None), "{bad}");
        }
        assert!(redirect_allowed(
            &url("https://objects.githubusercontent.com/a?sig=1"),
            None
        ));
        assert!(redirect_allowed(
            &url("https://release-assets.githubusercontent.com/a"),
            None
        ));
        for bad in [
            "https://github.com/x",
            "https://api.github.com/x",
            "http://objects.githubusercontent.com/x",
            "https://evil.example/objects.githubusercontent.com",
            "https://objects.githubusercontent.com.evil.example/x",
        ] {
            assert!(!redirect_allowed(&url(bad), None), "{bad}");
        }
        let o = Some("http://127.0.0.1:4000");
        assert!(start_allowed(&url("http://127.0.0.1:4000/repos"), o));
        assert!(redirect_allowed(&url("http://127.0.0.1:4000/assets/1"), o));
        assert!(!redirect_allowed(&url("http://127.0.0.1:4001/assets/1"), o));
        assert!(!start_allowed(&url("https://github.com/x"), o));
    }

    #[test]
    fn playwright_downloads_stay_on_their_own_hosts() {
        let chrome =
            "https://cdn.playwright.dev/builds/cft/161.0.8219.4/linux64/chrome-linux64.zip";
        let ffmpeg = "https://cdn.playwright.dev/dbazure/download/playwright/builds/ffmpeg/1013/ffmpeg-linux.zip";
        for good in [
            "https://registry.npmjs.org/-/package/playwright-core/dist-tags",
            "https://registry.npmjs.org/playwright-core/-/playwright-core-1.66.1.tgz",
            chrome,
            ffmpeg,
        ] {
            assert!(start_allowed(&url(good), None, PLAYWRIGHT), "{good}");
            assert!(!start_allowed(&url(good), None, GITHUB), "{good}");
        }
        for bad in [
            "http://cdn.playwright.dev/x.zip",
            "https://cdn.playwright.dev:8443/x.zip",
            "https://cdn.playwright.dev.evil.example/x.zip",
            "https://objects.githubusercontent.com/x",
            "https://registry.npmjs.org.evil.example/x",
            // The redirect targets are never a first request.
            "https://storage.googleapis.com/chrome-for-testing-public/161.0.8219.4/linux64/chrome-linux64.zip",
            "https://playwright.download.prss.microsoft.com/dbazure/download/playwright/builds/ffmpeg/1013/ffmpeg-linux.zip",
        ] {
            assert!(!start_allowed(&url(bad), None, PLAYWRIGHT), "{bad}");
        }
        // The two real hops, and only from the archive host.
        let hop = |from: &str, to: &str| redirect_allowed(&url(from), &url(to), None, PLAYWRIGHT);
        let google = "https://storage.googleapis.com/chrome-for-testing-public/161.0.8219.4/linux64/chrome-linux64.zip";
        let microsoft = "https://playwright.download.prss.microsoft.com/dbazure/download/playwright/builds/ffmpeg/1013/ffmpeg-linux.zip";
        assert!(hop(chrome, google));
        assert!(hop(ffmpeg, microsoft));
        for (from, to) in [
            // Another bucket on Google's host, or a path that climbs out of it.
            (
                chrome,
                "https://storage.googleapis.com/other-bucket/chrome-linux64.zip",
            ),
            (
                chrome,
                "https://storage.googleapis.com/chrome-for-testing-public/../other/x.zip",
            ),
            (
                chrome,
                "https://storage.googleapis.com/chrome-for-testing-publicity/x.zip",
            ),
            (
                chrome,
                "http://storage.googleapis.com/chrome-for-testing-public/x.zip",
            ),
            (
                chrome,
                "https://storage.googleapis.com:8443/chrome-for-testing-public/x.zip",
            ),
            // npm never redirects, and a target never redirects onward.
            ("https://registry.npmjs.org/playwright-core/1.66.1", google),
            (
                "https://registry.npmjs.org/playwright-core/1.66.1",
                microsoft,
            ),
            (google, microsoft),
            (microsoft, google),
            (
                microsoft,
                "https://playwright.download.prss.microsoft.com/x.zip",
            ),
            // Back to a start host, or anywhere else.
            (chrome, "https://cdn.playwright.dev/builds/cft/x.zip"),
            (chrome, "https://registry.npmjs.org/x"),
            (chrome, "https://objects.githubusercontent.com/x"),
            (
                chrome,
                "https://storage.googleapis.com.evil.example/chrome-for-testing-public/x",
            ),
            (
                chrome,
                "https://user@storage.googleapis.com/chrome-for-testing-public/x",
            ),
        ] {
            assert!(!hop(from, to), "{from} -> {to}");
        }
        // Tests: one loopback origin stands in for every host and hop.
        let o = Some("http://127.0.0.1:4000");
        let fake = url("http://127.0.0.1:4000/builds/cft/1/linux64/chrome-linux64.zip");
        assert!(start_allowed(&fake, o, PLAYWRIGHT));
        assert!(redirect_allowed(
            &fake,
            &url("http://127.0.0.1:4000/chrome-for-testing-public/1/x.zip"),
            o,
            PLAYWRIGHT
        ));
        assert!(!redirect_allowed(&fake, &url(google), o, PLAYWRIGHT));
    }

    #[test]
    fn the_live_list_offers_full_releases_only() {
        let body = br#"[{"tag_name":"v0.6.0","draft":false,"prerelease":false},
            {"tag_name":"v0.7.0-rc.1","prerelease":true},{"tag_name":"v0.8.0","draft":true},
            {"tag_name":"nightly"},{"tag_name":"v0.5.1"}]"#;
        assert_eq!(
            releases(body).unwrap(),
            vec![Version(0, 6, 0), Version(0, 5, 1)]
        );
        assert_eq!(
            releases(b"{\"message\":\"rate limited\"}"),
            Err(Problem::Invalid)
        );
    }

    const SUM: &str = "6ff7243e5783287a36205c832dff1117313e001dae58a4d98f6d7bb2d5d125e2";

    #[test]
    fn release_records_are_read_strictly() {
        let v = Version(0, 5, 0);
        let body = format!(
            r#"{{"tag_name":"v0.5.0","assets":[{{"name":"setup.exe","size":9,"digest":"sha256:{SUM}"}},
              {{"name":"SHA256SUMS.txt","size":1,"digest":null}}]}}"#
        );
        assert_eq!(
            asset(body.as_bytes(), v, "setup.exe").unwrap(),
            (9, SUM.into())
        );
        assert_eq!(
            asset(body.as_bytes(), Version(0, 5, 1), "setup.exe"),
            Err(Problem::Invalid)
        );
        assert_eq!(
            asset(body.as_bytes(), v, "SHA256SUMS.txt"),
            Err(Problem::Invalid)
        );
        assert_eq!(
            asset(body.as_bytes(), v, "other.exe"),
            Err(Problem::Invalid)
        );
        let pre = body.replace("\"assets\"", "\"prerelease\":true,\"assets\"");
        assert_eq!(asset(pre.as_bytes(), v, "setup.exe"), Err(Problem::Invalid));
        let md5 = body.replace("sha256:", "md5:");
        assert_eq!(asset(md5.as_bytes(), v, "setup.exe"), Err(Problem::Invalid));

        let sums = format!("{SUM}  setup.exe\n{}  tool.whl\n", "1".repeat(64));
        assert_eq!(listed_sum(sums.as_bytes(), "setup.exe").unwrap(), SUM);
        assert_eq!(
            listed_sum(sums.as_bytes(), "other.exe"),
            Err(Problem::Invalid)
        );
        let twice = format!("{sums}{}  setup.exe\n", "2".repeat(64));
        assert_eq!(
            listed_sum(twice.as_bytes(), "setup.exe"),
            Err(Problem::Invalid)
        );
        let upper = sums.replacen(SUM, &SUM.to_uppercase(), 1);
        assert_eq!(
            listed_sum(upper.as_bytes(), "setup.exe"),
            Err(Problem::Invalid)
        );
        let one_space = sums.replacen("  setup", " setup", 1);
        assert_eq!(
            listed_sum(one_space.as_bytes(), "setup.exe"),
            Err(Problem::Invalid)
        );
    }

    #[test]
    fn each_disagreement_is_refused_separately() {
        let other = "0".repeat(64);
        let good = Evidence {
            listed: SUM,
            digest: SUM,
            asset_size: 100,
            computed: SUM,
            size: 100,
            pinned: Some((SUM, 100)),
        };
        assert_eq!(verify(&good, 1000), Ok(()));
        assert_eq!(
            verify(
                &Evidence {
                    pinned: None,
                    ..good
                },
                1000
            ),
            Ok(())
        );
        let cases = [
            Evidence {
                listed: &other,
                ..good
            },
            Evidence {
                digest: &other,
                ..good
            },
            Evidence {
                computed: &other,
                ..good
            },
            Evidence {
                asset_size: 99,
                ..good
            },
            Evidence {
                pinned: Some((&other, 100)),
                ..good
            },
            Evidence {
                pinned: Some((SUM, 101)),
                ..good
            },
        ];
        for case in &cases {
            assert_eq!(verify(case, 1000), Err(Problem::Checksum));
        }
        assert_eq!(verify(&good, 99), Err(Problem::Invalid));
        assert_eq!(
            verify(
                &Evidence {
                    asset_size: 5000,
                    ..good
                },
                1000
            ),
            Err(Problem::Invalid)
        );
    }
}
