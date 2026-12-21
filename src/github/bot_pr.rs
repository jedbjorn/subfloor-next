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
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};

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
    refs: String,
}

struct Pull<'a> {
    id: i64,
    repository_id: i64,
    head: &'a str,
    base: &'a str,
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
        refs: format!("{digest:x}"),
    })
}

impl Source {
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

struct Blob<'a> {
    sha: &'a str,
    size: usize,
}

impl<'a> Blob<'a> {
    fn new(row: &'a Value, limit: usize) -> Option<Self> {
        let size = usize::try_from(row["size"].as_u64()?).ok()?;
        (row["mode"] == "100644" && row["type"] == "blob" && (1..=limit).contains(&size)).then_some(
            Self {
                sha: sha(&row["sha"]).ok()?,
                size,
            },
        )
    }

    fn decode(&self, repository: &str, value: &Value) -> Option<Vec<u8>> {
        if value["sha"] != self.sha
            || value["encoding"] != "base64"
            || value["size"] != self.size
            || !identifies(
                repository,
                &value["url"],
                &format!("git/blobs/{}", self.sha),
            )
        {
            return None;
        }
        let content = value["content"].as_str()?;
        if content.len() > self.size * 2 + 8 {
            return None;
        }
        let bytes = STANDARD.decode(content.replace(['\n', '\r'], "")).ok()?;
        (bytes.len() == self.size).then_some(bytes)
    }
}

struct Tree<'a> {
    manifest: Blob<'a>,
    lock: Blob<'a>,
    entries: HashMap<&'a str, &'a Value>,
}

impl<'a> Tree<'a> {
    fn read(repository: &str, id: &str, value: &'a Value) -> Option<Self> {
        if value["sha"] != id
            || value["truncated"] != false
            || !identifies(repository, &value["url"], &format!("git/trees/{id}"))
        {
            return None;
        }
        let mut entries = HashMap::new();
        for row in value["tree"].as_array()? {
            let path = row["path"].as_str()?;
            if path.is_empty() || path.contains(['/', '\0']) || entries.insert(path, row).is_some()
            {
                return None;
            }
        }
        Some(Self {
            manifest: Blob::new(entries.get("package.json")?, npm::MANIFEST)?,
            lock: Blob::new(entries.get("package-lock.json")?, npm::LOCK)?,
            entries,
        })
    }

    // Require a complete listing as well as equality of the reconstructed
    // Git tree ID. Omitted entries and extra paths both fail closed.
    fn matches(mut self, raw: &str) -> bool {
        for entry in raw.split_terminator('\0') {
            let Some((details, path)) = entry.split_once('\t') else {
                return false;
            };
            let Some(row) = self.entries.remove(path) else {
                return false;
            };
            let mut fields = details.split(' ');
            if fields.next() != row["mode"].as_str()
                || fields.next() != row["type"].as_str()
                || fields.next() != row["sha"].as_str()
            {
                return false;
            }
        }
        self.entries.is_empty()
    }
}

// Bytes stay in memory only for this check. Only the typed source belongs
// in the queue, where it must match a fresh acquisition at dispatch.
pub(crate) struct Verified {
    pub source: Source,
    path: PathBuf,
    base: git::Base,
    files: [Vec<u8>; 2],
}

impl Verified {
    pub(crate) async fn prepare(self, job: &Job) -> anyhow::Result<Outcome> {
        anyhow::ensure!(job.repo == self.path, "The registered checkout changed.");
        timeout(Duration::from_secs(30), git::prepare(job, &self.source, &self.base, &self.files))
            .await.ok().and_then(Result::ok)
            .ok_or_else(|| anyhow::anyhow!("Could not reproduce the PR tree. Check the local base, workspace and Git attributes."))
    }
}

const UNAVAILABLE: &str = "Could not read the PR source. Check GitHub access and try again.";
const CHANGED: &str = "The PR changed. Sync GitHub and check the new source.";
const BASE: &str = "Use a clean project checkout at the PR base with committed root npm files.";
const UNSUPPORTED: &str =
    "Choose one direct npm leaf upgrade in package.json and a v3 package-lock.json.";
const SCOPE: &str = "Could not confirm the exact npm change. Check the PR tree and file modes.";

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
    timeout(Duration::from_secs(35), verify(repo, path, number, event))
        .await
        .map_err(|_| UNAVAILABLE)?
}

async fn verify(
    repo: &Repository<'_>,
    path: &Path,
    number: i32,
    event: Option<&Expected<'_>>,
) -> Result<Verified, &'static str> {
    let revision = event.map(|e| e.revision);
    let read = async |resource| {
        repo.guarded(resource, Some(revision))
            .await
            .map_err(|_| UNAVAILABLE)
    };
    let first = read(Read::Pull(number)).await?;
    let p = pull(repo.name, number, &first, false)
        .ok_or("Choose an open, non-draft Dependabot PR from this repository.")?;
    if !expected(event, &p, number, &first) {
        return Err(CHANGED);
    }
    repo.confirm(p.repository_id, revision)
        .await
        .map_err(|_| CHANGED)?;
    let head = read(Read::GitCommit(p.head)).await?;
    let id = commit(repo.name, &p, &head)
        .ok_or("Use a PR with one commit directly on the current base.")?;
    let listing = read(Read::GitTree(id)).await?;
    let tree = Tree::read(repo.name, id, &listing).ok_or(SCOPE)?;
    let base = git::inspect(path, p.base, npm::MANIFEST, npm::LOCK)
        .await
        .map_err(|_| BASE)?;
    let files = [
        tree.manifest
            .decode(repo.name, &read(Read::GitBlob(tree.manifest.sha)).await?)
            .ok_or(SCOPE)?,
        tree.lock
            .decode(repo.name, &read(Read::GitBlob(tree.lock.sha)).await?)
            .ok_or(SCOPE)?,
    ];
    let change =
        npm::validate([&base.manifest, &base.lock], [&files[0], &files[1]]).ok_or(UNSUPPORTED)?;
    let source = Source {
        number,
        id: p.id,
        repository_id: p.repository_id,
        repository: repo.name.into(),
        base: p.base.into(),
        head: p.head.into(),
        tree: id.into(),
        manifest: tree.manifest.sha.into(),
        lock: tree.lock.sha.into(),
        package: change.package,
        section: change.section,
        from: change.from,
        to: change.to,
        refs: p.refs.clone(),
    };
    let raw = git::prove(path, &source, &files).await.map_err(|_| SCOPE)?;
    if !tree.matches(&raw) {
        return Err(SCOPE);
    }
    let last = read(Read::Pull(number)).await?;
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
