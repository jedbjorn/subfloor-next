use super::{
    bot_pr::Source,
    broker::{Read, Repository, identifies, sha},
    checks::{self, Check, Key},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(super) struct Snapshot {
    result: &'static str,
    head: Option<String>,
    base: Option<String>,
    tree: Option<String>,
    ci: &'static str,
    checks: Vec<Check>,
    pub ready: bool,
}

// An event must still name this update at the first paid dispatch.
// Later observations are tied to the same immutable source.
#[derive(Clone, Copy)]
pub(super) struct Pin<'a> {
    pub source: &'a Source,
    pub updated: Option<&'a str>,
}

impl Pin<'_> {
    fn matches(self, repository: &str, pr: &Value) -> bool {
        self.source.matches(repository, pr, false)
            && self.updated.is_none_or(|date| pr["updated_at"] == date)
    }
}

impl Snapshot {
    pub fn empty(result: &'static str, ci: bool) -> Self {
        Self {
            result,
            head: None,
            base: None,
            tree: None,
            ci: if ci { "skipped" } else { "off" },
            checks: Vec::new(),
            ready: false,
        }
    }
}

/// The tree and parents of the commit at a PR's head, as GitHub reports it
/// for exactly that commit in the bound repository. A Dependabot PR and the
/// merge gate are both judged by this tree, never by a test merge or a patch.
pub(super) async fn head_commit(
    repo: &Repository<'_>,
    head: &str,
) -> Result<(String, Vec<String>)> {
    let commit = repo.get(Read::Commit(head)).await?;
    ensure!(
        commit["sha"] == head && identifies(repo.name, &commit["url"], &format!("commits/{head}"))
    );
    let tree = sha(&commit["commit"]["tree"]["sha"])?.to_owned();
    let parents = commit["parents"]
        .as_array()
        .context("missing parents")?
        .iter()
        .map(|p| sha(&p["sha"]).map(str::to_owned))
        .collect::<Result<Vec<_>>>()?;
    Ok((tree, parents))
}

/// Read a Dependabot PR again and compare it with the source that was
/// assessed. Anything else than that exact update is `changed`.
pub(super) async fn compare(
    repo: &Repository<'_>,
    pin: Pin<'_>,
    ci: bool,
    required: &[Key],
) -> Result<Snapshot> {
    let source = pin.source;
    let first = repo.get(Read::Pull(source.number)).await?;
    if !pin.matches(repo.name, &first) {
        return Ok(Snapshot::empty("changed", ci));
    }
    repo.confirm_identity(source.repository_id).await?;
    // Compare the PR head directly. A GitHub test merge or a patch with
    // the same content on a different parent isn't the reviewed change.
    let (tree, parents) = head_commit(repo, &source.head).await?;
    ensure!(tree == source.tree && parents == [source.base.as_str()]);
    let mut snapshot = Snapshot::empty("match", ci);
    snapshot.head = Some(source.head.clone());
    snapshot.base = Some(source.base.clone());
    snapshot.tree = Some(tree);
    if ci {
        (snapshot.ci, snapshot.checks) = checks::collect(repo, &source.head, required).await;
    }
    let last = repo.get(Read::Pull(source.number)).await?;
    if !pin.matches(repo.name, &last) {
        return Ok(Snapshot::empty("changed", ci));
    }
    snapshot.ready = snapshot.checks.iter().all(Check::satisfied);
    Ok(snapshot)
}
