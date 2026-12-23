//! The bundled pin list, release versions and the update rule. Pure data and
//! functions: nothing here reads the network or the database. The disk is
//! read only for a suite's test pin list (see `test_pins`).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt, sync::LazyLock};

/// A value the bundled pin list leaves for a maintainer to record from a
/// real download (scripts/pin-playwright-browsers). The server refuses to
/// use a pin that still holds one.
pub const PLACEHOLDER: &str = "placeholder";

/// The one host a Playwright browser archive is requested from. It answers
/// with a redirect (see `fetch::PLAYWRIGHT`).
pub const PLAYWRIGHT_ARCHIVE_HOST: &str = "cdn.playwright.dev";

/// A full release version, `major.minor.patch`. Pre-release and build
/// suffixes are never versions here, so they are never offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('.');
        let mut next = || {
            let n = parts.next()?;
            let ok = (1..=6).contains(&n.len())
                && n.bytes().all(|b| b.is_ascii_digit())
                && (n == "0" || !n.starts_with('0'));
            ok.then(|| n.parse().ok()).flatten()
        };
        let v = Self(next()?, next()?, next()?);
        parts.next().is_none().then_some(v)
    }

    /// A release tag, `v1.2.3`.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }

    pub fn tag(self) -> String {
        format!("v{self}")
    }

    fn same_minor(self, other: Self) -> bool {
        (self.0, self.1) == (other.0, other.1)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("not a full release version"))
    }
}

/// Where a component's releases are listed and how they are verified.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    /// GitHub releases: the release's `sums` file, GitHub's asset digest and
    /// the server's own SHA-256 must agree.
    Github { repo: String, sums: String },
    /// Playwright's browser builds. The npm package names the builds; the
    /// archives come from Playwright's CDN. Upstream publishes no checksums
    /// for them: the hashes here are recorded when a Subfloor release is
    /// built, and a version the owner adopts later is hashed on its first
    /// download and pinned from then on.
    Playwright {
        package: String,
        /// npm's `dist.integrity` of the package: `sha512-<base64>`.
        integrity: String,
        /// Chrome's executable inside the `chromium` archive's folder.
        chrome: String,
        archives: Vec<Archive>,
    },
}

/// One browser build archive. `path` and `dir` may name `{revision}` and
/// `{browser_version}`, so a later version is laid out the same way.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub name: String,
    pub revision: String,
    #[serde(default)]
    pub browser_version: String,
    pub host: String,
    pub path: String,
    pub dir: String,
    pub size: u64,
    pub sha256: String,
}

/// The resolved list of one Playwright version's browser builds. Its SHA-256
/// is the pin: the stored pin authenticates the manifest, and the manifest
/// authenticates every archive.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: String,
    pub integrity: String,
    /// Chrome's executable, relative to the browsers folder.
    pub chrome: String,
    pub archives: Vec<Built>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Built {
    pub name: String,
    pub revision: String,
    pub browser_version: String,
    pub host: String,
    pub path: String,
    pub dir: String,
    pub size: u64,
    pub sha256: String,
}

impl Manifest {
    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("manifest serializes")
    }

    pub fn hash(&self) -> String {
        hex(&Sha256::digest(self.bytes()))
    }

    /// Whether a maintainer still has to record a value from a real download.
    pub fn placeholder(&self) -> bool {
        self.integrity == PLACEHOLDER
            || self.archives.iter().any(|a| {
                a.sha256 == PLACEHOLDER
                    || a.revision == PLACEHOLDER
                    || a.browser_version == PLACEHOLDER
            })
    }

    /// The build Chrome comes from: its browser version, shown on Add-ons.
    pub fn chrome_version(&self) -> &str {
        self.archives
            .iter()
            .find(|a| a.name == "chromium")
            .map_or("", |a| a.browser_version.as_str())
    }

    pub fn total(&self) -> u64 {
        self.archives.iter().map(|a| a.size).sum()
    }

    /// Strict, so a manifest read back from the cache is the same shape the
    /// catalog builds. Placeholders are allowed here and refused on use.
    pub fn valid(&self, max: u64) -> bool {
        let mut names = std::collections::HashSet::new();
        Version::parse(&self.version).is_some()
            && (self.integrity == PLACEHOLDER || integrity(&self.integrity))
            && program_path(&self.chrome)
            && (1..=8).contains(&self.archives.len())
            && self.archives.iter().all(|a| {
                names.insert(a.name.as_str())
                    && name(&a.name, 40, b"-")
                    && (a.revision == PLACEHOLDER || digits(&a.revision))
                    && (a.browser_version.is_empty()
                        || a.browser_version == PLACEHOLDER
                        || dotted(&a.browser_version))
                    && a.host == PLAYWRIGHT_ARCHIVE_HOST
                    && url_path(&a.path)
                    && name(&a.dir, 80, b"-_.")
                    && if a.sha256 == PLACEHOLDER {
                        a.size == 0
                    } else {
                        sha256_hex(&a.sha256) && a.size > 0
                    }
            })
            && self
                .archives
                .iter()
                .any(|a| a.name == "chromium" && self.chrome.starts_with(&format!("{}/", a.dir)))
            && self.total() <= max
    }
}

impl Archive {
    fn fill(template: &str, revision: &str, browser_version: &str) -> String {
        template
            .replace("{revision}", revision)
            .replace("{browser_version}", browser_version)
    }

    /// This archive for one version's revision, with its recorded size and hash.
    pub fn built(&self, revision: &str, browser_version: &str, size: u64, sha256: &str) -> Built {
        Built {
            name: self.name.clone(),
            revision: revision.into(),
            browser_version: browser_version.into(),
            host: self.host.clone(),
            path: Self::fill(&self.path, revision, browser_version),
            dir: Self::fill(&self.dir, revision, browser_version),
            size,
            sha256: sha256.into(),
        }
    }

    fn template(s: &str) -> bool {
        let plain = s
            .replace("{revision}", "0")
            .replace("{browser_version}", "0");
        !plain.contains(['{', '}'])
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digits(s: &str) -> bool {
    (1..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A browser build number such as 143.0.7499.4.
pub fn dotted(s: &str) -> bool {
    (1..=6).contains(&s.split('.').count()) && s.split('.').all(digits)
}

/// npm's `sha512-<base64>` integrity string.
pub fn integrity(s: &str) -> bool {
    s.strip_prefix("sha512-").is_some_and(|b| {
        b.len() == 88
            && b.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
    })
}

/// A plain relative path: no root, no `..`, plain names only.
fn relative(s: &str) -> bool {
    s.len() <= 200
        && s.split('/')
            .all(|part| name(part, 80, b"-_.") && part != "." && part != "..")
}

/// Chrome's own path in its folder: as `relative`, and a Mac application's
/// name holds single spaces.
pub fn program_path(s: &str) -> bool {
    s.len() <= 200 && !s.contains("  ") && s.split('/').all(|p| !p.ends_with(' ')) && {
        relative(&s.replace(' ', "_"))
    }
}

/// An absolute URL path of plain segments.
fn url_path(s: &str) -> bool {
    s.len() <= 300 && s.strip_prefix('/').is_some_and(relative)
}

/// One component as a Subfloor release ships it, with its bundled pin.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: String,
    /// The line's name on Add-ons and the machine card.
    pub name: String,
    /// The program the line names; the id when not given.
    #[serde(default)]
    pub program: String,
    pub pack: String,
    pub platform: String,
    pub version: Version,
    /// For a Playwright source these three are the bundled manifest's,
    /// computed when the list is read; they are never written in the list.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    /// The publisher a Windows installer must be signed by. Adopted
    /// versions keep this name: it never comes from upstream.
    #[serde(default)]
    pub signer: String,
    pub max_size: u64,
    pub source: Source,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    components: Vec<Component>,
}

pub fn sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn name(s: &str, max: usize, extra: &[u8]) -> bool {
    (1..=max).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// A publisher name as Windows shows it: plain words, no quotes or control
/// characters. The runner applies the same rule before comparing.
pub fn signer_name(s: &str) -> bool {
    name(s, 100, b" .,&-")
}

impl Component {
    fn valid(&self) -> bool {
        let common = name(&self.id, 40, b"-")
            && !self.name.is_empty()
            && self.name.len() <= 40
            && (self.program.is_empty() || name(&self.program, 40, b"-. "))
            && matches!(self.platform.as_str(), "linux" | "windows" | "macos")
            && self.max_size <= 1 << 31;
        common
            && match &self.source {
                Source::Github { repo, sums } => {
                    let repo_ok = repo.split_once('/').is_some_and(|(o, r)| {
                        name(o, 39, b"-") && name(r, 100, b"-_.") && !r.contains("..")
                    });
                    name(&self.file, 100, b"-_.")
                        && name(sums, 100, b"-_.")
                        && repo_ok
                        && sha256_hex(&self.sha256)
                        && self.size > 0
                        && self.size <= self.max_size
                        && self.max_size <= 1 << 30
                        && (self.signer.is_empty() || signer_name(&self.signer))
                }
                Source::Playwright {
                    package, archives, ..
                } => {
                    package == "playwright-core"
                        && self.file.is_empty()
                        && self.size == 0
                        && self.sha256.is_empty()
                        && self.signer.is_empty()
                        && archives
                            .iter()
                            .all(|a| Archive::template(&a.path) && Archive::template(&a.dir))
                        && self.manifest().is_some_and(|m| m.valid(self.max_size))
                }
            }
    }

    /// Its cache folder. The browsers' archives have the same names on every
    /// platform.
    pub fn folder(&self) -> String {
        match self.source {
            Source::Playwright { .. } if self.platform != "linux" => {
                format!("{}-{}", self.id, self.platform)
            }
            _ => self.id.clone(),
        }
    }

    /// The program a machine line names.
    pub fn program(&self) -> &str {
        if self.program.is_empty() {
            &self.id
        } else {
            &self.program
        }
    }

    /// The bundled version's manifest, for a Playwright source.
    pub fn manifest(&self) -> Option<Manifest> {
        let Source::Playwright {
            integrity,
            chrome,
            archives,
            ..
        } = &self.source
        else {
            return None;
        };
        let built: Vec<_> = archives
            .iter()
            .map(|a| a.built(&a.revision, &a.browser_version, a.size, &a.sha256))
            .collect();
        let dir = built.iter().find(|a| a.name == "chromium")?.dir.clone();
        Some(Manifest {
            version: self.version.to_string(),
            integrity: integrity.clone(),
            chrome: format!("{dir}/{chrome}"),
            archives: built,
        })
    }

    /// Patch releases within the pinned minor are adopted without the
    /// owner. Not for Playwright: a project's lockfile names an exact
    /// version, so every newer one waits for the owner's Use.
    pub fn auto_patch(&self) -> bool {
        matches!(self.source, Source::Github { .. })
    }

    /// Whether this component reports a Windows desktop session.
    pub fn desktop(&self) -> bool {
        self.pack == "windows"
    }
}

pub fn parse(text: &str) -> Result<Vec<Component>, &'static str> {
    let mut bundle: Bundle = serde_json::from_str(text).map_err(|_| "unreadable pin list")?;
    let mut seen = std::collections::HashSet::new();
    for c in &mut bundle.components {
        if !c.valid() {
            return Err("invalid component");
        }
        if let Some(manifest) = c.manifest() {
            c.file = "manifest.json".into();
            c.size = manifest.bytes().len() as u64;
            c.sha256 = manifest.hash();
        }
        if !seen.insert((c.id.as_str(), c.platform.as_str())) {
            return Err("duplicate component");
        }
    }
    Ok(bundle.components)
}

/// Suites only: a pin list file in place of the bundled one. Honoured only
/// while `SF_COMPONENTS_UPSTREAM` is a loopback origin, the same guard that
/// sends every add-on download to a loopback fake; any other setup ignores
/// `SF_COMPONENTS_PINS`, so a production server's pins never come from the
/// environment, and a test list can never reach a real download host.
fn test_pins() -> Option<String> {
    let path = test_pins_path(
        std::env::var("SF_COMPONENTS_UPSTREAM").ok().as_deref(),
        std::env::var_os("SF_COMPONENTS_PINS"),
    )?;
    Some(std::fs::read_to_string(path).expect("the test pin list is readable"))
}

fn test_pins_path(
    upstream: Option<&str>,
    pins: Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    crate::vault::providers::loopback_origin(upstream?)?;
    pins.filter(|p| !p.is_empty())
}

static BUNDLED: LazyLock<Vec<Component>> = LazyLock::new(|| match test_pins() {
    Some(text) => parse(&text).expect("the test pin list is valid"),
    None => {
        parse(include_str!("../runner/components.json")).expect("bundled components.json is valid")
    }
});

pub fn all() -> &'static [Component] {
    &BUNDLED
}

/// One component on one platform. The browsers have a pin per platform.
pub fn find(id: &str, platform: &str) -> Option<&'static Component> {
    for_platform(platform).find(|c| c.id == id)
}

/// Components the host keeps current on a machine of this platform.
pub fn for_platform(platform: &str) -> impl Iterator<Item = &'static Component> {
    all().iter().filter(move |c| c.platform == platform)
}

/// What to do with the newest upstream releases.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The newest patch within the pinned minor: adopted automatically.
    pub adopt: Option<Version>,
    /// The newest release of a later minor or major: waits for the owner's Use.
    pub held: Option<Version>,
}

pub fn plan(current: Version, releases: &[Version]) -> Plan {
    let newer = releases.iter().copied().filter(|v| *v > current);
    Plan {
        adopt: newer.clone().filter(|v| v.same_minor(current)).max(),
        held: newer.filter(|v| !v.same_minor(current)).max(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn versions_are_full_releases_only() {
        assert_eq!(Version::parse("0.5.0"), Some(Version(0, 5, 0)));
        assert_eq!(Version::parse("10.20.300"), Some(Version(10, 20, 300)));
        for bad in [
            "",
            "0.5",
            "0.5.0.1",
            "0.5.0-rc.1",
            "v0.5.0",
            "0.05.0",
            "0.5.x",
            "1234567.0.0",
            " 0.5.0",
            "0..0",
            "+1.0.0",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert_eq!(Version::from_tag("v0.5.1"), Some(Version(0, 5, 1)));
        assert_eq!(Version::from_tag("0.5.1"), None);
        assert_eq!(Version::from_tag("v0.5.1-rc.1"), None);
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        assert!(Version(1, 0, 0) > Version(0, 99, 99));
        assert_eq!(Version(0, 5, 1).tag(), "v0.5.1");
    }

    #[test]
    fn patches_are_adopted_and_minors_held() {
        let v = |s| Version::parse(s).unwrap();
        let current = v("0.5.0");
        assert_eq!(plan(current, &[]), Plan::default());
        assert_eq!(plan(current, &[v("0.4.9"), v("0.5.0")]), Plan::default());
        assert_eq!(
            plan(current, &[v("0.5.1"), v("0.5.3"), v("0.5.2")]),
            Plan {
                adopt: Some(v("0.5.3")),
                held: None
            }
        );
        assert_eq!(
            plan(current, &[v("0.6.0")]),
            Plan {
                adopt: None,
                held: Some(v("0.6.0"))
            }
        );
        assert_eq!(
            plan(current, &[v("1.0.0")]),
            Plan {
                adopt: None,
                held: Some(v("1.0.0"))
            }
        );
        assert_eq!(
            plan(current, &[v("0.5.1"), v("0.6.2"), v("1.0.0"), v("0.6.3")]),
            Plan {
                adopt: Some(v("0.5.1")),
                held: Some(v("1.0.0"))
            }
        );
        // A same-numbered major with a lower minor is never newer.
        assert_eq!(plan(v("1.2.0"), &[v("0.9.9"), v("1.1.5")]), Plan::default());
    }

    #[test]
    fn the_bundled_pin_list_is_valid() {
        let dos = find("dos-win-mcp", "windows").unwrap();
        assert_eq!(dos.platform, "windows");
        assert_eq!(dos.pack, "windows");
        assert_eq!(dos.signer, "AnJ Arch-Tech LLC");
        assert!(sha256_hex(&dos.sha256) && dos.size <= dos.max_size);
        for c in all() {
            let pack = crate::runner::dev::catalog()
                .iter()
                .find(|p| p.id == c.pack);
            assert!(pack.is_some_and(|p| p.platforms.contains(&c.platform.as_str())));
        }
        let browsers = find("playwright-browsers", "linux").unwrap();
        // One Playwright version everywhere: a lockfile names only one.
        for platform in ["linux", "windows", "macos"] {
            let c = find("playwright-browsers", platform).unwrap();
            assert_eq!((c.pack.as_str(), c.version), ("browser", browsers.version));
            let m = c.manifest().unwrap();
            assert!(m.valid(c.max_size) && !m.placeholder(), "{platform}");
        }
        assert_eq!(browsers.folder(), "playwright-browsers");
        let mac = find("playwright-browsers", "macos").unwrap();
        assert_eq!(mac.folder(), "playwright-browsers-macos");
        assert_eq!(dos.folder(), "dos-win-mcp");
        assert!(
            mac.manifest()
                .unwrap()
                .chrome
                .ends_with(".app/Contents/MacOS/Google Chrome for Testing")
        );
        for bad in ["a/ b", "a /b", "a  b", "../a", "/a", "a/.b", ""] {
            assert!(!program_path(bad), "{bad:?}");
        }
        assert_eq!(
            for_platform("linux")
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["playwright-browsers"]
        );
        assert_eq!(
            for_platform("windows")
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["dos-win-mcp", "playwright-browsers"]
        );
        assert!(dos.auto_patch() && !browsers.auto_patch());
        assert!(dos.desktop() && !browsers.desktop());
        assert_eq!(browsers.program(), "Playwright");
        assert_eq!(dos.program(), "dos-win-mcp");
    }

    /// A browsers pin with every value still to be recorded, laid out like
    /// the bundled one. Tests never depend on the pin a build ships.
    pub(crate) const PLACEHOLDER_PINS: &str = r#"{"components": [{
        "id": "playwright-browsers", "name": "Chrome for Testing", "program": "Playwright",
        "pack": "browser", "platform": "linux", "version": "1.57.0", "max_size": 1073741824,
        "source": {"kind": "playwright", "package": "playwright-core", "integrity": "placeholder",
          "chrome": "chrome-linux64/chrome", "archives": [
          {"name": "chromium", "revision": "placeholder", "browser_version": "placeholder",
           "host": "cdn.playwright.dev", "path": "/builds/cft/{browser_version}/linux64/chrome-linux64.zip",
           "dir": "chromium-{revision}", "size": 0, "sha256": "placeholder"},
          {"name": "chromium-headless-shell", "revision": "placeholder", "browser_version": "placeholder",
           "host": "cdn.playwright.dev",
           "path": "/builds/cft/{browser_version}/linux64/chrome-headless-shell-linux64.zip",
           "dir": "chromium_headless_shell-{revision}", "size": 0, "sha256": "placeholder"},
          {"name": "ffmpeg", "revision": "placeholder", "host": "cdn.playwright.dev",
           "path": "/dbazure/download/playwright/builds/ffmpeg/{revision}/ffmpeg-linux.zip",
           "dir": "ffmpeg-{revision}", "size": 0, "sha256": "placeholder"}]}}]}"#;

    /// The placeholder pin as a maintainer leaves it after a real download:
    /// every placeholder replaced.
    pub(crate) fn filled(text: &str) -> String {
        let mut v: serde_json::Value = serde_json::from_str(text).unwrap();
        let source = &mut v["components"][0]["source"];
        source["integrity"] = format!("sha512-{}==", "A".repeat(86)).into();
        for (n, a) in source["archives"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            a["revision"] = "1200".into();
            if a.get("browser_version").is_some() {
                a["browser_version"] = "143.0.7499.4".into();
            }
            a["size"] = (1000 + n).into();
            a["sha256"] = format!("{n}").repeat(64).into();
        }
        v.to_string()
    }

    #[test]
    fn the_test_pin_list_needs_a_loopback_upstream() {
        let pins = || Some(std::ffi::OsString::from("/fixture/pins.json"));
        assert_eq!(
            test_pins_path(Some("http://127.0.0.1:4000"), pins()),
            pins()
        );
        assert_eq!(
            test_pins_path(Some("http://127.0.0.1:4000/"), pins()),
            pins()
        );
        for upstream in [
            None,
            Some(""),
            Some("https://registry.npmjs.org"),
            Some("http://localhost:4000"),
            Some("http://127.0.0.2:4000"),
            Some("http://127.0.0.1"),
            Some("http://127.0.0.1:4000@evil.example"),
            Some("http://[::1]:4000"),
        ] {
            assert_eq!(test_pins_path(upstream, pins()), None, "{upstream:?}");
        }
        assert_eq!(test_pins_path(Some("http://127.0.0.1:4000"), None), None);
        assert_eq!(
            test_pins_path(Some("http://127.0.0.1:4000"), Some("".into())),
            None
        );
    }

    #[test]
    fn the_bundled_browsers_pin_is_complete_or_refused() {
        // Whatever this build ships: a valid manifest, either fully
        // recorded or refused as a placeholder, from the archive host.
        let c = find("playwright-browsers", "linux").unwrap();
        let m = c.manifest().unwrap();
        assert!(m.valid(c.max_size));
        assert_eq!(
            (c.sha256.as_str(), c.file.as_str()),
            (m.hash().as_str(), "manifest.json")
        );
        let recorded = m
            .archives
            .iter()
            .all(|a| sha256_hex(&a.sha256) && a.size > 0 && digits(&a.revision));
        assert!(recorded != m.placeholder(), "all recorded or a placeholder");
        assert!(m.archives.iter().all(|a| a.host == PLAYWRIGHT_ARCHIVE_HOST));
        // The fixture below is laid out from the same templates.
        let layout = |c: &Component| {
            let Source::Playwright {
                chrome, archives, ..
            } = &c.source
            else {
                panic!("a Playwright source");
            };
            let archives: Vec<_> = archives
                .iter()
                .map(|a| {
                    (
                        a.name.clone(),
                        a.host.clone(),
                        a.path.clone(),
                        a.dir.clone(),
                    )
                })
                .collect();
            (chrome.clone(), archives)
        };
        let fixture = parse(PLACEHOLDER_PINS).unwrap().remove(0);
        assert_eq!(layout(c), layout(&fixture));
    }

    #[test]
    fn browser_pins_are_manifests_and_placeholders_are_refused() {
        let good = PLACEHOLDER_PINS;
        let bundled = parse(good).unwrap().remove(0);
        let m = bundled.manifest().unwrap();
        assert!(m.placeholder(), "the fixture holds placeholders");
        assert_eq!(bundled.file, "manifest.json");
        assert_eq!(
            (bundled.sha256.as_str(), bundled.size),
            (m.hash().as_str(), m.bytes().len() as u64)
        );
        assert!(m.valid(bundled.max_size));

        let real = filled(good);
        let c = parse(&real).unwrap().remove(0);
        let m = c.manifest().unwrap();
        assert!(!m.placeholder() && m.valid(c.max_size));
        assert_ne!(
            c.sha256, bundled.sha256,
            "recording the hashes changes the pin"
        );
        assert_eq!(m.chrome, "chromium-1200/chrome-linux64/chrome");
        assert_eq!(m.chrome_version(), "143.0.7499.4");
        assert_eq!(
            m.archives[0].path,
            "/builds/cft/143.0.7499.4/linux64/chrome-linux64.zip"
        );
        assert_eq!(
            m.archives[2].path,
            "/dbazure/download/playwright/builds/ffmpeg/1200/ffmpeg-linux.zip"
        );
        assert_eq!(m.archives[2].dir, "ffmpeg-1200");
        assert_eq!(m.total(), 1000 + 1001 + 1002);

        let edit = |from: &str, to: &str| parse(&real.replacen(from, to, 1));
        // Archives come from the one archive host; paths and folders stay plain.
        assert!(edit("cdn.playwright.dev", "cdn.playwright.dev.evil.example").is_err());
        assert!(edit("cdn.playwright.dev", "objects.githubusercontent.com").is_err());
        // The redirect targets and the registry are never an archive's host.
        assert!(edit("cdn.playwright.dev", "storage.googleapis.com").is_err());
        assert!(
            edit(
                "cdn.playwright.dev",
                "playwright.download.prss.microsoft.com"
            )
            .is_err()
        );
        assert!(edit("cdn.playwright.dev", "registry.npmjs.org").is_err());
        assert!(edit("/linux64/chrome-linux64.zip", "/../chrome-linux64.zip").is_err());
        assert!(edit("chromium-{revision}", "../chromium-{revision}").is_err());
        assert!(edit("chromium-{revision}", "chromium-{other}").is_err());
        assert!(edit(r#"chrome-linux64/chrome""#, r#"../../bin/sh""#).is_err());
        // A recorded hash is a full SHA-256 with a size; a placeholder has none.
        assert!(edit(&"0".repeat(64), &"0".repeat(63)).is_err());
        assert!(edit(r#""size":1000"#, r#""size":0"#).is_err());
        assert!(edit(r#""revision":"1200""#, r#""revision":"12a""#).is_err());
        assert!(edit(r#""143.0.7499.4""#, r#""143.0-beta""#).is_err());
        assert!(edit(r#""playwright-core""#, r#""playwright""#).is_err());
        assert!(edit(r#""integrity":"sha512-"#, r#""integrity":"sha1-"#).is_err());
        // The pin's own hash is computed, never written in the list.
        let sha = format!(r#""pack":"browser","sha256":"{}""#, "a".repeat(64));
        assert!(edit(r#""pack":"browser""#, &sha).is_err());
        assert!(edit(r#""pack":"browser""#, r#""pack":"browser","file":"x.zip""#).is_err());
        // Every archive's sizes must fit the cap.
        assert!(edit(r#""max_size":1073741824"#, r#""max_size":3000"#).is_err());
        // A placeholder hash has no size.
        let mut half: serde_json::Value = serde_json::from_str(good).unwrap();
        half["components"][0]["source"]["archives"][0]["size"] = 5.into();
        assert!(parse(&half.to_string()).is_err());
    }

    #[test]
    fn pin_lists_are_parsed_strictly() {
        let good = include_str!("../runner/components.json");
        assert!(parse(good).is_ok());
        let edit = |from: &str, to: &str| parse(&good.replacen(from, to, 1));
        assert!(edit("\"0.5.0\"", "\"0.5.0-rc.1\"").is_err());
        assert!(edit("6ff7243e", "6FF7243E").is_err());
        assert!(edit("dos-win-mcp-setup.exe", "../setup.exe").is_err());
        assert!(edit("jedbjorn/dos-win-mcp", "jedbjorn/../x").is_err());
        assert!(
            edit(
                "\"windows\",\n      \"version\"",
                "\"solaris\",\n      \"version\""
            )
            .is_err()
        );
        assert!(edit("\"max_size\": 268435456", "\"max_size\": 1000").is_err());
        assert!(edit("AnJ Arch-Tech LLC", "AnJ\\\" -x").is_err());
        assert!(edit("\"github\"", "\"npm\"").is_err());
        assert!(edit("\"pack\"", "\"extra\": 1, \"pack\"").is_err());
        let twice = good.replacen(
            "\"components\": [",
            &format!("\"components\": [{},", component(good)),
            1,
        );
        assert_eq!(parse(&twice).unwrap_err(), "duplicate component");
    }

    fn component(text: &str) -> String {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        v["components"][0].to_string()
    }
}
