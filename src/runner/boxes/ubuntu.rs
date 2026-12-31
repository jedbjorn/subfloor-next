use super::{Fingerprint, Outcome, Target, comparison, credentials, diff, exec, quote};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub(super) const PROOF: &str = "ubuntu-proof";

pub(super) fn proof_version(proof: &BTreeSet<String>) -> Option<&'static str> {
    match (proof.contains("v1"), proof.contains("v2")) {
        (true, false) => Some("v1"),
        (false, true) => Some("v2"),
        _ => None,
    }
}

fn ubuntu(fp: &Fingerprint) -> bool {
    fp.get("os").is_some_and(|os| {
        os.contains("init=systemd") && os.iter().any(|os| os.starts_with("id=ubuntu "))
    }) && fp
        .get("access")
        .is_some_and(|access| access.contains("admin"))
}

#[derive(Default)]
struct Evidence<'a> {
    version: &'static str,
    safe: BTreeSet<&'a str>,
    roots: BTreeMap<&'a str, &'a str>,
    entries: BTreeMap<&'a str, BTreeSet<&'a str>>,
    fwupd: bool,
}

impl<'a> Evidence<'a> {
    fn read(fp: &'a Fingerprint) -> Option<Self> {
        let proof = fp.get(PROOF)?;
        if !ubuntu(fp) {
            return None;
        }
        let version = proof_version(proof)?;
        let mut evidence = Self {
            version,
            ..Self::default()
        };
        for row in proof {
            match row.split_once('\t') {
                None if row == version => {}
                None if row == "fwupd" => evidence.fwupd = true,
                Some(("safe", scope)) if scope.starts_with('/') && !scope.contains('\t') => {
                    evidence.safe.insert(scope);
                }
                Some(("root", rest)) => {
                    let (root, metadata) = rest.split_once('\t')?;
                    if !root.starts_with('/')
                        || metadata.is_empty()
                        || evidence.roots.insert(root, metadata).is_some()
                    {
                        return None;
                    }
                }
                Some(("entry", rest)) => {
                    let (scope, entry) = rest.split_once('\t')?;
                    let (name, metadata) = entry.split_once('\t')?;
                    if !scope.starts_with('/')
                        || name.is_empty()
                        || metadata.is_empty()
                        || metadata.contains('\t')
                    {
                        return None;
                    }
                    evidence.entries.entry(scope).or_default().insert(entry);
                }
                _ => return None,
            }
        }
        Some(evidence)
    }
}

/// Keep the ordinary inventory as the baseline. A changed Ubuntu root can
/// be reconciled only when an exact OS record was observed on either side
/// and every other entry in that root matches.
pub fn rolling_diff(before: &Fingerprint, after: &Fingerprint) -> Vec<String> {
    let compare = || -> Option<Vec<String>> {
        let old = Evidence::read(before)?;
        let new = Evidence::read(after)?;
        if old.version != new.version
            || before.get("os") != after.get("os")
            || before.get("access") != after.get("access")
            || before.get("limit") != after.get("limit")
            || !credentials(before).is_empty()
            || !credentials(after).is_empty()
        {
            return None;
        }
        let mut residue = comparison(before, after, |category, key| match category {
            "path" => key.rsplit_once('/').is_some_and(|(root, _)| {
                let old_root = old.roots.get(root);
                old_root.is_some()
                    && old_root == new.roots.get(root)
                    && (old.safe.contains(key) || new.safe.contains(key))
                    && old.entries.get(key) == new.entries.get(key)
            }),
            // Ubuntu can start the packaged service for a catalog refresh.
            // Keep a stopped service visible as drift.
            "unit" => {
                old.fwupd
                    && new.fwupd
                    && key == "fwupd.service running"
                    && after.get("unit").is_some_and(|units| units.contains(key))
            }
            _ => false,
        });
        // The extra evidence can also detect changes that happen to leave
        // the original count, size and aggregate times unchanged.
        let scopes: BTreeSet<_> = old.entries.keys().chain(new.entries.keys()).collect();
        for scope in scopes {
            if old.entries.get(scope) != new.entries.get(scope)
                && !["added", "removed", "changed"]
                    .iter()
                    .any(|verb| residue.contains(&format!("path {verb}: {scope}")))
            {
                residue.push(format!("path changed: {scope}"));
            }
        }
        let roots: BTreeSet<_> = old.roots.keys().chain(new.roots.keys()).collect();
        for root in roots {
            if old.roots.get(root) != new.roots.get(root) {
                residue.push(format!("path changed: {root}"));
            }
        }
        Some(residue)
    };
    compare().unwrap_or_else(|| diff(before, after))
}

pub fn quiescence_supported(fp: &Fingerprint) -> bool {
    ubuntu(fp) && fp.get("access").is_some_and(|a| a.contains("headless"))
}

/// An interrupted command needs an independent activity check before its
/// fingerprint can authorize recovery. No process information is returned.
pub async fn quiescent(target: &Target) -> bool {
    let script = quote(include_str!("quiescent.py"));
    let command = format!(
        "uid=$(id -u) && [ \"$uid\" -gt 0 ] && sudo -n /usr/bin/python3 -IS -c {script} \"$uid\" \"${{SF_BOX_ROOT:-}}/proc\""
    );
    exec(target, &command, Vec::new(), 1024, Duration::from_secs(30))
        .await
        .is_ok_and(|ran| {
            ran.outcome == Outcome::Exited(0) && !ran.truncated && ran.stdout.trim() == "quiescent"
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::boxes::parse;

    fn fingerprint(extra: &str) -> Fingerprint {
        parse(&format!(
            "os\tid=ubuntu like=debian version=24.04\nos\tinit=systemd\naccess\tadmin\n{extra}done\tok\n"
        ))
        .unwrap()
    }

    #[test]
    fn only_observed_os_records_reconcile_a_changed_scope() {
        let baseline = "path\t/var/cache/apt 2 10 1\nunit\tfwupd.service running\n";
        let proof = concat!(
            "ubuntu-proof\tv1\nubuntu-proof\tfwupd\nubuntu-proof\tsafe\t/var/cache/apt\n",
            "ubuntu-proof\troot\t/var/cache\tdrwxr-xr-x:0:0 257\n"
        );
        let before = fingerprint(&format!("{baseline}{proof}"));
        let after = fingerprint(&format!("path\t/var/cache/apt 2 20 2\n{proof}"));
        assert_eq!(
            rolling_diff(&before, &after),
            ["unit removed: fwupd.service running"]
        );
        assert!(rolling_diff(&after, &before).is_empty());
        assert_eq!(
            rolling_diff(&fingerprint(baseline), &after),
            [
                "path changed: /var/cache/apt",
                "unit removed: fwupd.service running",
            ]
        );

        let mut dirty = after.clone();
        dirty
            .get_mut(PROOF)
            .unwrap()
            .insert("entry\t/var/cache/apt\tapt/private\t-rw-r--r--:0:0:1 10 17.0 257".into());
        assert_eq!(
            rolling_diff(&before, &dirty),
            [
                "path changed: /var/cache/apt",
                "unit removed: fwupd.service running"
            ]
        );
        let mut unrelated = after.clone();
        unrelated
            .entry("unit".to_string())
            .or_default()
            .insert("other.service running".to_string());
        assert_eq!(
            rolling_diff(&before, &unrelated),
            [
                "unit added: other.service running",
                "unit removed: fwupd.service running"
            ]
        );

        let mut missing = after;
        missing.get_mut(PROOF).unwrap().remove("fwupd");
        assert_eq!(
            rolling_diff(&missing, &before),
            ["unit added: fwupd.service running"]
        );
        assert_eq!(
            rolling_diff(&before, &missing),
            ["unit removed: fwupd.service running"]
        );
    }

    #[test]
    fn os_children_do_not_excuse_missing_or_changed_parent_roots() {
        let before = fingerprint(concat!(
            "path\t/tmp/systemd-private-boot-fwupd.service-Ab123c 2 0 0\n",
            "ubuntu-proof\tv1\nubuntu-proof\tfwupd\n",
            "ubuntu-proof\troot\t/tmp\tdrwxrwxrwt:0:0 257\n",
            "ubuntu-proof\tsafe\t/tmp/systemd-private-boot-fwupd.service-Ab123c\n"
        ));
        let expected = [
            "path removed: /tmp/systemd-private-boot-fwupd.service-Ab123c",
            "path changed: /tmp",
        ];
        for parent in ["", "ubuntu-proof\troot\t/tmp\tdrwxrwxrwx:0:0 257\n"] {
            let after = fingerprint(&format!("ubuntu-proof\tv1\nubuntu-proof\tfwupd\n{parent}"));
            assert_eq!(rolling_diff(&before, &after), expected);
        }
        let after = fingerprint(concat!(
            "ubuntu-proof\tv1\nubuntu-proof\tfwupd\n",
            "ubuntu-proof\troot\t/tmp\tdrwxrwxrwt:0:0 257\n"
        ));
        assert!(rolling_diff(&before, &after).is_empty());
    }

    #[test]
    fn different_profiles_compare_the_raw_inventory() {
        let before = fingerprint(concat!(
            "path\t/var/cache/fwupd 2 12 1\n",
            "ubuntu-proof\tv1\n",
            "ubuntu-proof\troot\t/var/cache\tdrwxr-xr-x:0:0 257\n",
            "ubuntu-proof\tentry\t/var/cache/fwupd\tfwupd/metadata.xmlb\t-rw-r--r--:0:0:1 12 1.0 257\n"
        ));
        let proof = concat!(
            "ubuntu-proof\tv2\n",
            "ubuntu-proof\troot\t/var/cache\tdrwxr-xr-x:0:0 257\n",
            "ubuntu-proof\tsafe\t/var/cache/fwupd\n",
            "ubuntu-proof\tentry\t/var/cache/fwupd\tfwupd/metadata.xmlb\t-rw-r--r--:0:0:1 257\n"
        );
        let same = fingerprint(&format!("path\t/var/cache/fwupd 2 12 1\n{proof}"));
        let changed = fingerprint(&format!("path\t/var/cache/fwupd 2 15 2\n{proof}"));
        assert!(rolling_diff(&before, &same).is_empty());
        assert_eq!(
            rolling_diff(&before, &changed),
            ["path changed: /var/cache/fwupd"]
        );
        assert!(rolling_diff(&same, &changed).is_empty());
    }
}
