//! Release versions: `MAJOR.MINOR.PATCH` with an optional pre-release, as
//! SemVer orders them. `0.4.0-alpha.1` < `0.4.0-alpha.2` < `0.4.0-beta` <
//! `0.4.0`. Build metadata (`+…`) and anything else is refused, so a version
//! read from a release list or a state file is safe to show as it is.
use std::{cmp::Ordering, fmt};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Number(u64),
    Word(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    core: (u64, u64, u64),
    pre: Vec<Part>,
}

fn number(s: &str) -> Option<u64> {
    let ok = (1..=9).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'));
    ok.then(|| s.parse().ok()).flatten()
}

impl Release {
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() > 64 {
            return None;
        }
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (s, None),
        };
        let mut parts = core.split('.');
        let mut next = || number(parts.next()?);
        let core = (next()?, next()?, next()?);
        if parts.next().is_some() {
            return None;
        }
        let mut list = Vec::new();
        if let Some(pre) = pre {
            for word in pre.split('.') {
                if word.is_empty() || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                if word.bytes().all(|b| b.is_ascii_digit()) {
                    list.push(Part::Number(number(word)?));
                } else {
                    list.push(Part::Word(word.to_owned()));
                }
            }
        }
        Some(Self { core, pre: list })
    }

    /// A release tag: `v` and the version.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }

    pub fn tag(&self) -> String {
        format!("v{self}")
    }
}

impl Ord for Part {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Part::Number(a), Part::Number(b)) => a.cmp(b),
            (Part::Number(_), Part::Word(_)) => Ordering::Less,
            (Part::Word(_), Part::Number(_)) => Ordering::Greater,
            (Part::Word(a), Part::Word(b)) => a.cmp(b),
        }
    }
}
impl PartialOrd for Part {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Release {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A release outranks every pre-release of the same version.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                // Field by field; a longer list wins when all shared fields match.
                (false, false) => self.pre.cmp(&other.pre),
            }
        })
    }
}
impl PartialOrd for Release {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (a, b, c) = self.core;
        write!(f, "{a}.{b}.{c}")?;
        for (i, part) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match part {
                Part::Number(n) => write!(f, "{n}")?,
                Part::Word(w) => f.write_str(w)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Release {
        Release::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn versions_order_as_semver_does() {
        // The order from the SemVer specification, plus the alpha line.
        let ordered = [
            "0.3.3",
            "0.4.0-alpha",
            "0.4.0-alpha.1",
            "0.4.0-alpha.2",
            "0.4.0-alpha.10",
            "0.4.0-alpha.beta",
            "0.4.0-beta",
            "0.4.0-beta.2",
            "0.4.0-beta.11",
            "0.4.0-rc.1",
            "0.4.0",
            "0.4.1",
            "0.10.0",
            "1.0.0-0",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
            assert!(v(pair[1]) > v(pair[0]));
        }
        assert_eq!(v("0.4.0-alpha.1"), v("0.4.0-alpha.1"));
        assert_eq!(
            ordered.iter().map(|s| v(s).to_string()).collect::<Vec<_>>(),
            ordered
        );
        assert_eq!(v("1.2.3-x-y.7").to_string(), "1.2.3-x-y.7");
    }

    #[test]
    fn only_plain_versions_and_tags_parse() {
        for bad in [
            "",
            "0.4",
            "0.4.0.1",
            "v0.4.0",
            "00.4.0",
            "0.04.0",
            "0.4.0-",
            "0.4.0-alpha..1",
            "0.4.0-alpha.01",
            "0.4.0+build.1",
            "0.4.0-alpha_1",
            "0.4.0-al pha",
            "0.4.0 ",
            " 0.4.0",
            "1234567890.0.0",
            "0.4.0-ä",
            "0.4.0-$(id)",
        ] {
            assert_eq!(Release::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Release::parse(&format!("0.4.0-{}", "a".repeat(60))), None);
        assert_eq!(
            Release::from_tag("v0.4.0-alpha.1"),
            Some(v("0.4.0-alpha.1"))
        );
        assert_eq!(Release::from_tag("0.4.0"), None);
        assert_eq!(Release::from_tag("nightly"), None);
        assert_eq!(v("0.4.0-alpha.1").tag(), "v0.4.0-alpha.1");
    }
}
