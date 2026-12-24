//! Only a stable, direct leaf upgrade. Prove the complete JSON delta by
//! substituting the few authorized values into the old files and comparing.
use super::{File, git};
use crate::github::broker::json;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

pub(super) const MANIFEST: usize = 64 * 1024;
pub(super) const LOCK: usize = 512 * 1024;
const SECTIONS: [&str; 2] = ["dependencies", "devDependencies"];

#[derive(Debug)]
pub(super) struct Change {
    pub package: String,
    pub section: String,
    pub from: String,
    pub to: String,
}

fn pair(before: &[u8], after: &[u8], limit: usize) -> Option<(Value, Value)> {
    if before.len() > limit || after.len() > limit {
        return None;
    }
    let (mut old_keys, mut new_keys) = (Vec::new(), Vec::new());
    let old = json::parse(before, Some(&mut old_keys)).ok()?;
    let new = json::parse(after, Some(&mut new_keys)).ok()?;
    (old_keys == new_keys && old.is_object() && new.is_object()).then_some((old, new))
}

fn name(package: &str) -> bool {
    let part = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-._".contains(&c))
    };
    package.len() <= 214
        && !matches!(package, "node_modules" | "favicon.ico")
        && match package.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, leaf)| part(scope) && part(leaf)),
            None => part(package),
        }
}

fn version(spec: &str) -> Option<(&str, [u32; 3])> {
    let plain = spec.strip_prefix(['^', '~']).unwrap_or(spec);
    let mut parts = plain.split('.');
    let mut v = [0; 3];
    for n in &mut v {
        let p = parts.next()?;
        *n = p.parse().ok()?;
        if n.to_string() != p {
            return None;
        }
    }
    parts
        .next()
        .is_none()
        .then_some((&spec[..spec.len() - plain.len()], v))
}

// A caret keeps the first nonzero part. Tilde keeps major and minor.
// Only complete numeric triples reach this point.
fn satisfies(prefix: &str, floor: [u32; 3], locked: [u32; 3]) -> bool {
    let fixed = match prefix {
        "^" if floor[0] != 0 => 1,
        "^" if floor[1] != 0 => 2,
        "~" => 2,
        _ => 3,
    };
    locked >= floor && locked[..fixed] == floor[..fixed]
}

fn registry(package: &str, leaf: &Value) -> Option<(String, [u32; 3])> {
    let actual = leaf["version"].as_str()?;
    let ("", locked) = version(actual)? else {
        return None;
    };
    let file = package.rsplit('/').next()?;
    let url = format!("https://registry.npmjs.org/{package}/-/{file}-{actual}.tgz");
    let digest = leaf["integrity"].as_str()?.strip_prefix("sha512-")?;
    (leaf["resolved"] == url && STANDARD.decode(digest).ok()?.len() == 64)
        .then_some((actual.into(), locked))
}

fn leaf(lock: &Value, manifest: &Value, package: &str, key: &str) -> Option<()> {
    let packages = lock["packages"].as_object()?;
    let root = packages.get("")?;
    let record = packages.get(key)?;
    if lock["lockfileVersion"] != 3
        || lock.get("dependencies").is_some()
        || !root.is_object()
        || root.get("workspaces").is_some()
        || SECTIONS.iter().any(|&s| root.get(s) != manifest.get(s))
        || packages.iter().any(|(path, p)| {
            !p.is_object()
                || p.get("link").is_some()
                || (!path.is_empty() && !path.starts_with("node_modules/"))
                || path
                    .strip_prefix(key)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        })
        || record.get("name").is_some_and(|n| n != package)
        || [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
            "bundleDependencies",
            "bundledDependencies",
            "scripts",
            "hasInstallScript",
            "inBundle",
            "hasShrinkwrap",
        ]
        .iter()
        .any(|&k| record.get(k).is_some())
    {
        return None;
    }
    Some(())
}

pub(super) fn validate(old: [&[u8]; 2], new: [&[u8]; 2]) -> Option<Change> {
    let (mut before, after) = pair(old[0], new[0], MANIFEST)?;
    let (mut lock, next) = pair(old[1], new[1], LOCK)?;
    // A lock-only refresh has no manifest delta to select by. Start
    // with the changed leaf and then require its unique direct declaration.
    let key = lock["packages"]
        .as_object()?
        .iter()
        .find(|(k, v)| !k.is_empty() && **v != next["packages"][*k])?
        .0
        .clone();
    let package = key.strip_prefix("node_modules/")?;
    let section = SECTIONS
        .into_iter()
        .find(|&s| before[s].get(package).is_some())?;
    if !name(package)
        || before.get("workspaces").is_some()
        || [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
            "overrides",
        ]
        .into_iter()
        .any(|k| k != section && before[k].get(package).is_some())
    {
        return None;
    }
    leaf(&lock, &before, package, &key)?;
    let (prefix, old_floor) = version(before[section][package].as_str()?)?;
    let (new_prefix, new_floor) = version(after[section][package].as_str()?)?;
    let (from, old_version) = registry(package, &lock["packages"][&key])?;
    let (to, new_version) = registry(package, &next["packages"][&key])?;
    if prefix != new_prefix
        || new_floor < old_floor
        || new_version <= old_version
        || !satisfies(prefix, old_floor, old_version)
        || !satisfies(prefix, new_floor, new_version)
        || (new_floor == old_floor && old[0] != new[0])
        || next["packages"][&key]["integrity"] == lock["packages"][&key]["integrity"]
    {
        return None;
    }
    before[section][package] = after[section][package].clone();
    lock["packages"][""][section][package] = after[section][package].clone();
    for property in ["version", "resolved", "integrity"] {
        lock["packages"][&key][property] = next["packages"][&key][property].clone();
    }
    (before == after && lock == next).then_some(Change {
        package: package.into(),
        section: section.into(),
        from,
        to,
    })
}

/// The one direct package an update moves, and the two files' object IDs.
/// None: the update is something else, and is described by its files.
pub(super) fn change(base: &git::Base, files: &[File]) -> Option<(Change, [String; 2])> {
    if files.iter().any(|f| !git::NPM.contains(&&*f.path)) {
        return None;
    }
    // A lock-only refresh leaves the manifest as the base has it.
    let side = |i: usize| {
        let name = git::NPM[i];
        let old = base.entries.get(name).filter(|e| e.mode == "100644")?;
        match files.iter().find(|f| f.path == name) {
            Some(f) if f.mode == "100644" => Some((f.bytes.as_deref()?, f.sha.clone())),
            Some(_) => None,
            None => Some((&*base.npm[i], old.sha.clone())),
        }
    };
    let ((manifest, a), (lock, b)) = (side(0)?, side(1)?);
    validate([&base.npm[0], &base.npm[1]], [manifest, lock]).map(|c| (c, [a, b]))
}
