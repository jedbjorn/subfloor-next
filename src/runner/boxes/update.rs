use super::{Fingerprint, Outcome, Target, exec, key, quote};
use std::{collections::BTreeSet, time::Duration};

/// Only package-backed system changes may be shared. Verify the same
/// package contents and paths again on the restored candidate.
pub struct Update(Vec<u8>);

impl Update {
    /// A rolling guest can retain independently verified updates to its
    /// existing packages. A new dependency still belongs to the borrower.
    pub async fn updated_in_place(
        target: &Target,
        before: &Fingerprint,
        after: &Fingerprint,
    ) -> bool {
        let Some(update) = Self::between(before, after, true) else {
            return false;
        };
        update.verified(target).await
    }

    pub async fn prove(target: &Target, before: &Fingerprint, after: &Fingerprint) -> Option<Self> {
        let update = Self::between(before, after, false)?;
        update.verified(target).await.then_some(update)
    }

    fn between(before: &Fingerprint, after: &Fingerprint, rolling: bool) -> Option<Self> {
        let manager = after
            .get("os")?
            .iter()
            .find_map(|s| s.strip_prefix("pm="))?;
        if !before.get("os")?.contains(&format!("pm={manager}")) {
            return None;
        }
        let old = before.get("pkg")?;
        let new = after.get("pkg")?;
        if rolling
            && (old == new
                || old
                    .iter()
                    .map(|p| key("pkg", p))
                    .ne(new.iter().map(|p| key("pkg", p))))
        {
            return None;
        }
        let packages: BTreeSet<_> = new.difference(old).map(|p| key("pkg", p)).collect();
        if packages.is_empty()
            || old
                .difference(new)
                .any(|p| !packages.contains(key("pkg", p)))
        {
            return None;
        }
        let records = records(manager, old, new, &packages)?;
        let paths: BTreeSet<_> = before
            .get("path")?
            .symmetric_difference(after.get("path")?)
            .map(|s| key("path", s))
            .filter(|p| !records.contains(*p))
            // ldconfig and friends regenerate these on a working system.
            .filter(|p| !rolling || !super::CHURN.contains(p))
            .collect();
        if paths.iter().any(|p| {
            !p.starts_with("/opt/") && !p.starts_with("/usr/local/") && !p.starts_with("/etc/")
        }) {
            return None;
        }
        let evidence = super::ubuntu::PROOF;
        if let (Some(old), Some(new)) = (before.get(evidence), after.get(evidence)) {
            let version = super::ubuntu::proof_version(old);
            if version.is_some() && version == super::ubuntu::proof_version(new) && old != new {
                return None;
            }
        }
        let categories = before.keys().chain(after.keys());
        for category in categories {
            if !matches!(category.as_str(), "path" | "pkg" | "os")
                && category != evidence
                && before.get(category) != after.get(category)
            {
                return None;
            }
        }
        Some(Self(serde_json::to_vec(&(manager, packages, paths)).ok()?))
    }

    pub async fn verified(&self, target: &Target) -> bool {
        let command = format!("python3 -IS -c {}", quote(include_str!("verify-update.py")));
        exec(
            target,
            &command,
            self.0.clone(),
            4096,
            Duration::from_secs(180),
        )
        .await
        .is_ok_and(|r| r.outcome == Outcome::Exited(0) && r.stdout.trim() == "verified")
    }
}

// A system update writes its package records as well as the
// installed files. Only the changed packages can account for them.
fn records(
    manager: &str,
    old: &BTreeSet<String>,
    new: &BTreeSet<String>,
    packages: &BTreeSet<&str>,
) -> Option<BTreeSet<String>> {
    let mut records = BTreeSet::new();
    match manager {
        "pacman" => {
            for entry in old.symmetric_difference(new) {
                let (name, version) = entry.split_once(' ')?;
                records.insert(format!("/var/lib/pacman/local/{name}-{version}"));
            }
        }
        "apt" => {
            records.insert("/var/lib/dpkg/status".to_string());
            records.insert("/var/lib/dpkg/status-".to_string());
            records.extend(
                packages
                    .iter()
                    .map(|name| format!("/var/lib/dpkg/info/{name}")),
            );
        }
        "dnf" => {
            for suffix in ["", "-shm", "-wal"] {
                records.insert(format!("/var/lib/rpm/rpmdb.sqlite{suffix}"));
            }
        }
        _ => return None,
    }
    Some(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::boxes::parse;

    #[test]
    fn manager_records_only_count_with_the_matching_package_change() {
        for (manager, record) in [
            ("pacman", "/var/lib/pacman/local/tool-2"),
            ("apt", "/var/lib/dpkg/info/tool"),
            ("dnf", "/var/lib/rpm/rpmdb.sqlite"),
        ] {
            let census = |version, extra| {
                let text = format!(
                    "os\tpm={manager}\npkg\ttool {version}\npath\t/etc/os-release 1 1 1\n{extra}done\tok\n"
                );
                parse(&text).unwrap()
            };
            let original = census(1, String::new());
            let mut changed = census(2, format!("path\t{record} 2 3 4\n"));
            assert!(Update::between(&original, &original, false).is_none());
            assert!(Update::between(&original, &changed, false).is_some());
            assert!(Update::between(&original, &changed, true).is_some());
            let installed = census(2, "pkg\tnew-tool 1\n".to_string());
            assert!(Update::between(&original, &installed, true).is_none());
            changed
                .get_mut("path")
                .unwrap()
                .insert(format!("{record}/private 1 1 1"));
            assert!(Update::between(&original, &changed, false).is_none());
            assert!(Update::between(&original, &changed, true).is_none());
        }
    }
}
