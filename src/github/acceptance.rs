//! Bind the dev check after a merge to the merged result that GitHub reports.
use super::{
    Settings,
    bot_pr::Source,
    broker::{Read, Repository, identifies, sha},
    checks::{self, Check},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

pub(crate) struct Request<'a> {
    pub project: Uuid,
    pub revision: i64,
    pub number: i32,
    pub base: &'a str,
    pub tree: &'a str,
    pub commit: &'a str,
    pub parents: &'a [String],
    pub head: Option<&'a str>,
    pub bot_pr: Option<Source>,
}

const UNAVAILABLE: &str =
    "Could not confirm the merged PR on GitHub. The server may have lost access.";
const CHANGED: &str = "The GitHub project settings changed during the check.";

#[derive(PartialEq)]
struct Merged<'a> {
    id: u64,
    head: &'a str,
    head_ref: &'a str,
    base_ref: &'a str,
}

fn merged<'a>(
    repo: &str,
    request: &Request<'_>,
    pr: &'a Value,
) -> Result<Merged<'a>, &'static str> {
    if pr["number"] != request.number
        || !identifies(repo, &pr["url"], &format!("pulls/{}", request.number))
        || !["head", "base"].iter().all(|branch| {
            pr[branch]["repo"]["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(repo))
        })
    {
        return Err("Check the PR number and use a PR from this repository.");
    }
    if pr["state"] != "closed" || pr["merged"] != true || pr["draft"] != false {
        return Err("GitHub has not confirmed this PR as merged.");
    }
    // The exact update goes in with its own PR, only a repair with another.
    if let Some(source) = &request.bot_pr
        && ((source.tree == request.tree) != (source.number == request.number)
            || (source.number == request.number
                && (source.base != request.base || !source.matches(repo, pr, true))))
    {
        return Err("The merged PR differs from the original Dependabot source.");
    }
    if pr["merge_commit_sha"] != request.commit || request.commit == request.base {
        return Err("The PR merge commit differs from the integrated checkout.");
    }
    let head = sha(&pr["head"]["sha"]).map_err(|_| UNAVAILABLE)?;
    if head == request.base || request.head.is_some_and(|expected| expected != head) {
        return Err("The merged PR head differs from the recorded source.");
    }
    // The target branch may have advanced since the merge. Verify its
    // history from the immutable commit parents below.
    sha(&pr["base"]["sha"]).map_err(|_| UNAVAILABLE)?;
    Ok(Merged {
        id: pr["id"].as_u64().ok_or(UNAVAILABLE)?,
        head,
        head_ref: pr["head"]["ref"].as_str().ok_or(UNAVAILABLE)?,
        base_ref: pr["base"]["ref"].as_str().ok_or(UNAVAILABLE)?,
    })
}

fn matches_commit(
    repo: &str,
    data: &Value,
    id: &str,
    tree: &str,
    parents: &[impl AsRef<str>],
) -> bool {
    data["sha"] == id
        && identifies(repo, &data["url"], &format!("commits/{id}"))
        && data["commit"]["tree"]["sha"] == tree
        && data["parents"].as_array().is_some_and(|rows| {
            rows.len() == parents.len()
                && rows
                    .iter()
                    .zip(parents)
                    .all(|(p, id)| p["sha"] == id.as_ref())
        })
}

async fn verify(db: &PgPool, request: Request<'_>) -> Result<Value, &'static str> {
    let settings = sqlx::query_as::<_, Settings>(
        "SELECT revision,repository,ci,required,false AS can_edit,false AS can_bind
         FROM github_projects WHERE project_id=$1 AND revision=$2",
    )
    .bind(request.project)
    .bind(request.revision)
    .fetch_one(db)
    .await
    .map_err(|_| CHANGED)?;
    settings.validate().map_err(|_| CHANGED)?;
    let repo = Repository {
        db,
        project: request.project,
        revision: request.revision,
        name: &settings.repository,
    };
    let read = async |resource| repo.get(resource).await.map_err(|_| UNAVAILABLE);
    if let Some(source) = &request.bot_pr
        && source.number == request.number
    {
        repo.confirm_identity(source.repository_id)
            .await
            .map_err(|_| UNAVAILABLE)?;
    }
    let first = read(Read::Pull(request.number)).await?;
    let pr = merged(repo.name, &request, &first)?;
    let source = read(Read::Commit(pr.head)).await?;
    // One commit on the base, or the last of the host's own for the rounds.
    let recorded =
        super::draft::recorded_parents(db, request.project, request.base, request.tree, pr.head)
            .await
            .map_err(|_| UNAVAILABLE)?;
    let parents = recorded.unwrap_or_else(|| vec![request.base.to_owned()]);
    if !matches_commit(repo.name, &source, pr.head, request.tree, &parents) {
        return Err(
            "The PR head must have the approved tree and only the reviewed base as parent.",
        );
    }
    // Squash and rebase produce a single child. A merge must incorporate
    // this exact PR head as the second parent.
    let valid_history = match request.parents {
        [base] => base == request.base,
        [base, head] => base == request.base && head == pr.head && head != request.commit,
        _ => false,
    };
    if !valid_history {
        return Err("The integrated commit has unexpected parents for this PR.");
    }
    let integrated = read(Read::Commit(request.commit)).await?;
    if !matches_commit(
        repo.name,
        &integrated,
        request.commit,
        request.tree,
        request.parents,
    ) {
        return Err("GitHub and the checkout disagree on the integrated commit, tree or parents.");
    }
    let (ci, checks) = if settings.ci == "off" {
        ("off", Vec::new())
    } else {
        checks::collect(&repo, request.commit, &settings.required).await
    };
    let last = read(Read::Pull(request.number)).await?;
    if pr != merged(repo.name, &request, &last)? {
        return Err("The PR changed during the check.");
    }
    // collect marks each selected key unknown on an incomplete source.
    // An unavailable source without selected keys remains informational.
    let ready = checks.iter().all(Check::satisfied);
    let result = if !ready {
        "Required CI is incomplete or has not passed on the integrated commit."
    } else if ci == "incomplete" && settings.ci == "required" {
        "The merged PR matches. Required CI passed. Some other results are unavailable."
    } else if ci == "incomplete" {
        "The merged PR matches. Advisory CI is incomplete."
    } else {
        "The merged PR matches the integrated commit."
    };
    Ok(json!({"ready":ready,"result":result,"ci":ci,"checks":checks,"head":pr.head}))
}

pub(crate) async fn check(db: &PgPool, request: Request<'_>) -> Value {
    verify(db, request).await.unwrap_or_else(
        |result| json!({"ready":false,"result":result,"ci":"skipped","checks":[],"head":null}),
    )
}
