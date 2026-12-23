use super::{
    bot_pr::Source,
    broker::{Read, Repository, identifies, sha},
    checks::{self, Check, Key},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;

#[derive(PartialEq)]
struct Pull<'a> {
    id: u64,
    head: &'a str,
    base: &'a str,
    head_ref: &'a str,
    base_ref: &'a str,
    state: &'static str,
}

fn pull<'a>(repo: &Repository<'_>, number: i32, pr: &'a Value) -> Result<Pull<'a>> {
    let same_repo = |branch: &str| {
        pr[branch]["repo"]["full_name"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repo.name))
    };
    ensure!(pr["number"] == number && same_repo("base"));
    let state = match (
        pr["state"].as_str(),
        pr["merged"].as_bool(),
        pr["draft"].as_bool(),
    ) {
        (Some("closed"), Some(true), _) => "merged",
        (Some("closed"), Some(false), _) => "closed",
        (Some("open"), Some(false), Some(true)) => "draft",
        (Some("open"), Some(false), Some(false)) if !same_repo("head") => "fork",
        (Some("open"), Some(false), Some(false)) => "open",
        _ => anyhow::bail!("Incomplete PR"),
    };
    Ok(Pull {
        id: pr["id"].as_u64().context("missing ID")?,
        head: sha(&pr["head"]["sha"])?,
        base: sha(&pr["base"]["sha"])?,
        head_ref: pr["head"]["ref"].as_str().context("missing head")?,
        base_ref: pr["base"]["ref"].as_str().context("missing base")?,
        state,
    })
}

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
/// for exactly that commit in the bound repository. Check PR and the merge
/// gate both judge a PR by this tree, never by a test merge or a patch.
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

/// The reviewed change sits on the base: one commit on it, or the commits the
/// host itself made for the work's rounds, each on the one before, with the
/// default branch merged in where the work was synced with it.
async fn own_branch(
    repo: &Repository<'_>,
    base: &str,
    tree: &str,
    head: &str,
    parents: &[String],
) -> Result<bool> {
    Ok(matches!(parents, [parent] if parent == base)
        || super::draft::recorded_parents(repo.db, repo.project, base, tree, head)
            .await?
            .as_deref()
            == Some(parents))
}

pub(super) async fn compare(
    repo: &Repository<'_>,
    number: i32,
    base: &str,
    tree: &str,
    ci: bool,
    required: &[Key],
    pin: Option<Pin<'_>>,
) -> Result<Snapshot> {
    ensure!(base.len() == 40 && tree.len() == 40);
    let first = repo.get(Read::Pull(number)).await?;
    if let Some(pin) = pin {
        let source = pin.source;
        if source.number != number
            || source.base != base
            || source.tree != tree
            || !pin.matches(repo.name, &first)
        {
            return Ok(Snapshot::empty("changed", ci));
        }
        repo.confirm_identity(source.repository_id).await?;
    }
    let pr = pull(repo, number, &first)?;
    let mut snapshot = Snapshot::empty(pr.state, ci);
    snapshot.head = Some(pr.head.into());
    snapshot.base = Some(pr.base.into());
    if pr.state == "open" {
        // Compare the PR head directly. A GitHub test merge or a patch with
        // the same content on a different parent isn't the reviewed change.
        let (remote, parents) = head_commit(repo, pr.head).await?;
        let remote = remote.as_str();
        snapshot.tree = Some(remote.into());
        snapshot.result = if pr.base != base {
            "base_moved"
        } else if !own_branch(repo, base, tree, pr.head, &parents).await? {
            "wrong_parent"
        } else if remote != tree {
            "wrong_tree"
        } else {
            if ci {
                (snapshot.ci, snapshot.checks) = checks::collect(repo, pr.head, required).await;
            }
            "match"
        };
    }
    let last = repo.get(Read::Pull(number)).await?;
    if pr != pull(repo, number, &last)? || pin.is_some_and(|p| !p.matches(repo.name, &last)) {
        return Ok(Snapshot::empty("changed", ci));
    }
    snapshot.ready = snapshot.result == "match" && snapshot.checks.iter().all(Check::satisfied);
    Ok(snapshot)
}
