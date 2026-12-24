//! Acquire only immutable Git objects for one supported Dependabot pull.
//! Neither refs, prose nor any URL in a response is an input to a command.
mod npm;
#[cfg(test)]
mod tests;

use super::{
    broker::{Read, Repository, identifies, sha},
    dependabot::Expected,
};
use crate::runner::{Job, Outcome, acceptance, bot_pr as git};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Source {
    pub number: i32,
    pub id: i64,
    pub repository_id: i64,
    pub repository: String,
    pub base: String,
    pub head: String,
    pub tree: String,
    pub manifest: String,
    pub lock: String,
    pub package: String,
    pub section: String,
    pub from: String,
    pub to: String,
    /// Records from before other ecosystems were npm, without a file list.
    #[serde(default = "npm_name", skip_serializing_if = "is_npm")]
    pub ecosystem: String,
    /// The files it changes, where it is more than one direct npm package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    refs: String,
}

fn npm_name() -> String {
    "npm".into()
}

fn is_npm(name: &str) -> bool {
    name == "npm"
}

struct Pull<'a> {
    id: i64,
    repository_id: i64,
    head: &'a str,
    base: &'a str,
    branch: &'a str,
    refs: String,
}

fn pull<'a>(repository: &str, number: i32, pr: &'a Value, merged: bool) -> Option<Pull<'a>> {
    let user = &pr["user"];
    let head = &pr["head"];
    let base = &pr["base"];
    let id = pr["id"].as_i64()?;
    let repository_id = base["repo"]["id"].as_i64()?;
    let head_ref = head["ref"].as_str()?;
    let base_ref = base["ref"].as_str()?;
    if number <= 0
        || pr["number"] != number
        || id <= 0
        || repository_id <= 0
        || !identifies(repository, &pr["url"], &format!("pulls/{number}"))
        || user["id"] != 49699333
        || user["type"] != "Bot"
        || user["login"] != "dependabot[bot]"
        || pr["state"] != (if merged { "closed" } else { "open" })
        || pr["merged"] != merged
        || pr["draft"] != false
        || head["repo"]["id"] != repository_id
        || !head["repo"]["full_name"]
            .as_str()?
            .eq_ignore_ascii_case(repository)
        || !base["repo"]["full_name"]
            .as_str()?
            .eq_ignore_ascii_case(repository)
        || head_ref == base_ref
        || [head_ref, base_ref]
            .iter()
            .any(|r| r.is_empty() || r.len() > 1024 || r.chars().any(char::is_control))
    {
        return None;
    }
    let head = sha(&head["sha"]).ok()?;
    let base = sha(&base["sha"]).ok()?;
    if !merged && head == base {
        return None;
    }
    let digest = Sha256::new()
        .chain_update(head_ref)
        .chain_update([0])
        .chain_update(base_ref)
        .finalize();
    Some(Pull {
        id,
        repository_id,
        head,
        base,
        branch: head_ref,
        refs: format!("{digest:x}"),
    })
}

impl Source {
    fn new(
        repository: &str,
        number: i32,
        p: &Pull<'_>,
        tree: &str,
        base: &git::Base,
        files: &[File],
    ) -> Self {
        let mut source = Self {
            number,
            id: p.id,
            repository_id: p.repository_id,
            repository: repository.into(),
            base: p.base.into(),
            head: p.head.into(),
            tree: tree.into(),
            manifest: String::new(),
            lock: String::new(),
            package: String::new(),
            section: String::new(),
            from: String::new(),
            to: String::new(),
            ecosystem: npm_name(),
            files: vec![],
            refs: p.refs.clone(),
        };
        if let Some((change, [manifest, lock])) = npm::change(base, files) {
            source.manifest = manifest;
            source.lock = lock;
            source.package = change.package;
            source.section = change.section;
            source.from = change.from;
            source.to = change.to;
        } else {
            (source.ecosystem, source.package) = named(p.branch);
            source.files = files.iter().map(|f| f.path.clone()).collect();
        }
        source
    }

    /// The update in words, for the lead's assignment.
    pub(crate) fn what(&self) -> String {
        if !self.from.is_empty() {
            return format!("{} update from {} to {}", self.section, self.from, self.to);
        }
        let shown: Vec<_> = self.files.iter().take(40).map(String::as_str).collect();
        let more = match self.files.len() - shown.len() {
            0 => String::new(),
            n => format!(" and {n} more, all in changes.patch"),
        };
        format!(
            "dependency update. It changes {}{more}. Name each dependency and its versions from the patch",
            shown.join(", ")
        )
    }

    pub(crate) fn matches(&self, repository: &str, pr: &Value, merged: bool) -> bool {
        self.repository.eq_ignore_ascii_case(repository)
            && pull(repository, self.number, pr, merged).is_some_and(|p| {
                self.id == p.id
                    && self.repository_id == p.repository_id
                    && self.refs == p.refs
                    && self.head == p.head
                    && (merged || self.base == p.base)
            })
    }
}

fn expected(event: Option<&Expected<'_>>, p: &Pull<'_>, number: i32, pr: &Value) -> bool {
    event.is_none_or(|e| {
        e.number == number
            && e.repository == p.repository_id
            && e.pull == Some((p.id, p.head))
            && pr["updated_at"] == e.updated_at
    })
}

fn commit<'a>(repo: &str, p: &Pull<'_>, value: &'a Value) -> Option<&'a str> {
    let [parent] = value["parents"].as_array()?.as_slice() else {
        return None;
    };
    (parent["sha"] == p.base
        && value["sha"] == p.head
        && identifies(repo, &value["url"], &format!("git/commits/{}", p.head)))
    .then_some(sha(&value["tree"]["sha"]).ok()?)
}

/// One entry of a Git tree. Its path is from the root of the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub mode: String,
    pub kind: String,
    pub sha: String,
}

/// One file the update changes. Without content it is removed.
#[derive(Clone, Debug)]
pub(crate) struct File {
    pub path: String,
    pub mode: String,
    pub sha: String,
    pub bytes: Option<Vec<u8>>,
}

fn decode(repository: &str, id: &str, value: &Value) -> Option<Vec<u8>> {
    if value["sha"] != id
        || value["encoding"] != "base64"
        || !identifies(repository, &value["url"], &format!("git/blobs/{id}"))
    {
        return None;
    }
    let bytes = STANDARD
        .decode(value["content"].as_str()?.replace(['\n', '\r'], ""))
        .ok()?;
    (value["size"] == bytes.len()).then_some(bytes)
}

/// The names in one directory. A listing GitHub cut short is no listing.
fn listing(
    repository: &str,
    id: &str,
    folder: &str,
    value: &Value,
) -> Option<BTreeMap<String, Entry>> {
    if value["sha"] != id
        || value["truncated"] != false
        || !identifies(repository, &value["url"], &format!("git/trees/{id}"))
    {
        return None;
    }
    let mut entries = BTreeMap::new();
    for row in value["tree"].as_array()? {
        let name = row["path"].as_str()?;
        let entry = Entry {
            mode: row["mode"].as_str()?.into(),
            kind: row["type"].as_str()?.into(),
            sha: sha(&row["sha"]).ok()?.into(),
        };
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.eq_ignore_ascii_case(".git")
            || name.contains('/')
            || name.chars().any(char::is_control)
            || entries.insert(format!("{folder}{name}"), entry).is_some()
        {
            return None;
        }
    }
    Some(entries)
}

type Difference = (Vec<File>, Vec<(String, String)>);

/// What differs in one directory: files the update writes or removes, and the
/// folders to look into. An ordinary file is all an update can bring. A link,
/// a submodule or Git's own rules for the checkout need a person.
fn compare(
    base: &BTreeMap<String, Entry>,
    folder: &str,
    entries: &BTreeMap<String, Entry>,
) -> Result<Difference, &'static str> {
    let (mut files, mut folders) = (vec![], vec![]);
    let plain = |e: &Entry| e.kind == "blob" && matches!(&*e.mode, "100644" | "100755");
    let own = |path: &str| {
        matches!(
            path.rsplit('/').next(),
            Some(".gitattributes" | ".gitmodules")
        )
    };
    for (path, entry) in entries {
        let old = base.get(path);
        if old == Some(entry) {
            continue;
        }
        if entry.kind == "tree" && old.is_none_or(|o| o.kind == "tree" || plain(o)) {
            folders.push((path.clone(), entry.sha.clone()));
        } else if plain(entry) && !own(path) && old.is_none_or(|o| o.kind == "tree" || plain(o)) {
            files.push(File {
                path: path.clone(),
                mode: entry.mode.clone(),
                sha: entry.sha.clone(),
                bytes: Some(vec![]),
            });
        } else {
            return Err(UNSUPPORTED);
        }
    }
    // Everything of the base below a name that is gone, or is no folder now.
    for (path, old) in base.range(folder.to_owned()..) {
        let Some(rest) = path.strip_prefix(folder) else {
            break;
        };
        if old.kind == "tree" {
            continue;
        }
        let name = rest.split('/').next().unwrap_or(rest);
        let now = entries.get(&format!("{folder}{name}"));
        let kept = now.is_some_and(|e| (e.kind == "tree") == (name != rest));
        if kept {
            continue;
        }
        if !plain(old) || own(path) {
            return Err(UNSUPPORTED);
        }
        files.push(File {
            path: path.clone(),
            mode: "0".into(),
            sha: String::new(),
            bytes: None,
        });
    }
    Ok((files, folders))
}

/// Dependabot names its branch after the ecosystem and what it updates. The
/// words are only shown: nothing is looked up or run by them.
fn named(head: &str) -> (String, String) {
    let mut parts = head.splitn(3, '/');
    let (Some("dependabot"), Some(kind), Some(what)) = (parts.next(), parts.next(), parts.next())
    else {
        return ("dependencies".into(), "Dependency update".into());
    };
    let clean = |text: &str, most: usize| -> String {
        text.chars()
            .filter(|c| c.is_ascii_alphanumeric() || "-._/@+".contains(*c))
            .take(most)
            .collect()
    };
    let kind = match kind {
        "npm_and_yarn" => "npm".into(),
        "go_modules" => "Go".into(),
        "github_actions" => "GitHub Actions".into(),
        other => clean(other, 40),
    };
    let what = clean(what, 120);
    (
        if kind.is_empty() {
            "dependencies".into()
        } else {
            kind
        },
        if what.is_empty() {
            "Dependency update".into()
        } else {
            what
        },
    )
}

// Bytes stay in memory only for this check. Only the typed source belongs
// in the queue, where it must match a fresh acquisition at dispatch.
pub(crate) struct Verified {
    pub source: Source,
    path: PathBuf,
    base: git::Base,
    files: Vec<File>,
}

impl Verified {
    pub(crate) async fn prepare(self, job: &Job) -> anyhow::Result<Outcome> {
        anyhow::ensure!(job.repo == self.path, "The registered checkout changed.");
        timeout(Duration::from_secs(60), git::prepare(job, &self.source, &self.base, &self.files))
            .await.ok().and_then(Result::ok)
            .ok_or_else(|| anyhow::anyhow!("Could not reproduce the PR tree. Check the local base, workspace and Git attributes."))
    }
}

const UNAVAILABLE: &str = "Could not read the PR source. Check GitHub access and try again.";
const CHANGED: &str = "The PR changed. Sync GitHub and check the new source.";
const BASE: &str = "Use a clean project checkout at the PR base.";
const UNSUPPORTED: &str =
    "This PR changes a link, a submodule or Git's own rules. Review it yourself.";
const SCOPE: &str = "Could not confirm the exact change. Check the PR tree and file modes.";

pub(crate) async fn acquire(
    repo: &Repository<'_>,
    path: &Path,
    number: i32,
    event: Option<&Expected<'_>>,
) -> Result<Verified, &'static str> {
    static READS: Semaphore = Semaphore::const_new(2);
    let _slot = READS
        .try_acquire()
        .map_err(|_| "PR verification is busy. Try again shortly.")?;
    timeout(Duration::from_secs(120), verify(repo, path, number, event))
        .await
        .map_err(|_| UNAVAILABLE)?
}

async fn read(
    repo: &Repository<'_>,
    revision: Option<Uuid>,
    resource: Read<'_>,
) -> Result<Value, &'static str> {
    repo.guarded(resource, Some(revision))
        .await
        .map_err(|_| UNAVAILABLE)
}

async fn verify(
    repo: &Repository<'_>,
    path: &Path,
    number: i32,
    event: Option<&Expected<'_>>,
) -> Result<Verified, &'static str> {
    let revision = event.map(|e| e.revision);
    let first = read(repo, revision, Read::Pull(number)).await?;
    let p = pull(repo.name, number, &first, false)
        .ok_or("Choose an open, non-draft Dependabot PR from this repository.")?;
    if !expected(event, &p, number, &first) {
        return Err(CHANGED);
    }
    repo.confirm(p.repository_id, revision)
        .await
        .map_err(|_| CHANGED)?;
    let head = read(repo, revision, Read::GitCommit(p.head)).await?;
    let id = commit(repo.name, &p, &head)
        .ok_or("Use a PR with one commit directly on the current base.")?;
    let base = git::inspect(path, p.base).await.map_err(|_| BASE)?;
    // Only the folders that differ are read. Everything else is the same
    // object in the local base.
    let (mut files, mut folders) = (vec![], vec![(String::new(), id.to_owned())]);
    while let Some((folder, tree)) = folders.pop() {
        let raw = read(repo, revision, Read::GitTree(&tree)).await?;
        let folder = if folder.is_empty() {
            folder
        } else {
            folder + "/"
        };
        let entries = listing(repo.name, &tree, &folder, &raw).ok_or(SCOPE)?;
        let (changed, below) = compare(&base.entries, &folder, &entries)?;
        files.extend(changed);
        folders.extend(below);
    }
    let mut files: Vec<File> = stream::iter(files)
        .map(|mut file| async {
            if file.bytes.is_some() {
                let raw = read(repo, revision, Read::GitBlob(&file.sha)).await?;
                file.bytes = Some(decode(repo.name, &file.sha, &raw).ok_or(SCOPE)?);
            }
            Ok::<_, &'static str>(file)
        })
        .buffer_unordered(6)
        .try_collect()
        .await?;
    // Removals first: a folder can take the place of a file.
    files.sort_by(|a, b| (a.bytes.is_some(), &a.path).cmp(&(b.bytes.is_some(), &b.path)));
    let source = Source::new(repo.name, number, &p, id, &base, &files);
    git::prove(path, &source, &files).await.map_err(|_| SCOPE)?;
    let last = read(repo, revision, Read::Pull(number)).await?;
    if !source.matches(repo.name, &last, false) || !expected(event, &p, number, &last) {
        return Err(CHANGED);
    }
    repo.confirm(p.repository_id, revision)
        .await
        .map_err(|_| CHANGED)?;
    if !acceptance::still_head(path.to_str().ok_or(BASE)?, p.base).await {
        return Err(BASE);
    }
    Ok(Verified {
        source,
        path: path.into(),
        base,
        files,
    })
}
