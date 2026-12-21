//! The bundled pin list, release versions and the update rule. Pure data and
//! functions: nothing here reads the network, the database or the disk.
use serde::Deserialize;
use std::{fmt, sync::LazyLock};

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
}

/// One component as a Subfloor release ships it, with its bundled pin.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: String,
    pub name: String,
    pub pack: String,
    pub platform: String,
    pub version: Version,
    pub file: String,
    pub size: u64,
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
        let Source::Github { repo, sums } = &self.source;
        let repo_ok = repo
            .split_once('/')
            .is_some_and(|(o, r)| name(o, 39, b"-") && name(r, 100, b"-_.") && !r.contains(".."));
        name(&self.id, 40, b"-")
            && !self.name.is_empty()
            && self.name.len() <= 40
            && matches!(self.platform.as_str(), "linux" | "windows" | "macos")
            && name(&self.file, 100, b"-_.")
            && name(sums, 100, b"-_.")
            && repo_ok
            && sha256_hex(&self.sha256)
            && self.size > 0
            && self.size <= self.max_size
            && self.max_size <= 1 << 30
            && (self.signer.is_empty() || signer_name(&self.signer))
    }
}

pub fn parse(text: &str) -> Result<Vec<Component>, &'static str> {
    let bundle: Bundle = serde_json::from_str(text).map_err(|_| "unreadable pin list")?;
    let mut seen = std::collections::HashSet::new();
    for c in &bundle.components {
        if !c.valid() {
            return Err("invalid component");
        }
        if !seen.insert((c.id.as_str(), c.platform.as_str())) {
            return Err("duplicate component");
        }
    }
    Ok(bundle.components)
}

static BUNDLED: LazyLock<Vec<Component>> = LazyLock::new(|| {
    parse(include_str!("../runner/components.json")).expect("bundled components.json is valid")
});

pub fn all() -> &'static [Component] {
    &BUNDLED
}

pub fn find(id: &str) -> Option<&'static Component> {
    all().iter().find(|c| c.id == id)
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
mod tests {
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
        let dos = find("dos-win-mcp").unwrap();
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
        assert_eq!(for_platform("linux").count(), 0);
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
