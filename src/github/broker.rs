//! Read a small allow-list of resources through the server owner's GitHub CLI,
//! and make a closed list of writes for the host's own pull requests.
//! No caller can supply a hostname, URL, ref, query, headers or CLI arguments;
//! request bodies travel on standard input, never in a path or an argument.
pub(super) mod json;

use super::boundary::Checker;
use crate::{login::program, runner::process};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sqlx::PgPool;
use std::{path::Path, time::Duration};
use tokio::time::timeout;
use uuid::Uuid;

pub(crate) fn valid_repository(name: &str) -> bool {
    let Some((owner, repo)) = name.split_once('/') else {
        return false;
    };
    (1..=39).contains(&owner.len())
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && !owner.contains("--")
        && owner
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && (1..=100).contains(&repo.len())
        && !matches!(repo, "." | "..")
        && repo
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
}

pub(super) fn sha(value: &Value) -> Result<&str> {
    let id = value.as_str().unwrap_or_default();
    ensure!(id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    Ok(id)
}

pub(crate) enum Read<'a> {
    Pull(i32),
    Commit(&'a str),
    GitCommit(&'a str),
    GitTree(&'a str),
    GitBlob(&'a str),
    Checks(&'a str),
    Statuses(&'a str),
    Identity,
    OpenAlerts(Option<Uuid>),
    OpenPulls(Option<Uuid>),
    /// Open PRs whose head is exactly this host branch in the repository
    /// itself. Never a listing of other PRs.
    PullByHead(&'a str),
    /// One check run's output (title, summary, text). For CI repairs.
    CheckRun(i64),
    /// One check run's annotations, first page only. For CI repairs.
    Annotations(i64),
    /// The tag a release is to have, and nothing else about tags.
    Tag(&'a str),
    /// The releases there are, drafts included.
    Releases,
    /// One release the host made, by GitHub's number.
    Release(i64),
    /// Its files.
    Assets(i64),
    /// What people wrote, open and closed, for the Release audit: what is new
    /// or edited since this time (`2026-12-31T00:00:00Z`), or all of it. The
    /// list of issues has the pull requests too.
    Issues(Option<&'a str>),
    IssueComments(Option<&'a str>),
    ReviewComments(Option<&'a str>),
    /// The reviews of one pull request.
    Reviews(i64),
}

/// The query of a list that grows while it is read: oldest first, and pages
/// small enough for long texts.
fn since(at: Option<&str>) -> Result<String> {
    let mut query = "per_page=30&sort=created&direction=asc".to_owned();
    if let Some(at) = at {
        ensure!(
            at.len() == 20
                && at
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"-:TZ".contains(&b))
        );
        query += &format!("&since={at}");
    }
    Ok(query)
}

/// The only changes the host makes on GitHub. Each is a fixed endpoint in
/// the bound repository; text goes in the JSON body on standard input.
pub(crate) enum Write<'a> {
    /// A PR from a host `sf/` branch in the same repository: a draft, except
    /// where GitHub has none.
    CreatePull {
        title: &'a str,
        head: &'a str,
        base: &'a str,
        body: &'a str,
        draft: bool,
    },
    /// Replace the body of a PR the host opened.
    UpdatePull {
        number: i32,
        body: &'a str,
        /// What people wrote around the host's own part, as GitHub shows it.
        kept: &'a str,
    },
    /// Mark a draft PR ready for review: one fixed GraphQL mutation on the
    /// node ID GitHub gave for that PR. No other change goes to GraphQL.
    MarkReady {
        node: &'a str,
    },
    /// Squash-merge PR `number` only while its head is still `sha`, so
    /// GitHub itself refuses when someone pushed since the checks.
    Merge {
        number: i32,
        sha: &'a str,
        title: &'a str,
        message: &'a str,
    },
    /// Delete a host `sf/` branch after its merge. Never another ref.
    DeleteRef {
        branch: &'a str,
    },
    /// A release that nobody sees yet, for one full commit ID.
    DraftRelease {
        tag: &'a str,
        commit: &'a str,
        title: &'a str,
        notes: &'a str,
        prerelease: bool,
    },
    /// Make a new tag. GitHub refuses when the name is taken, so this can
    /// never move one.
    CreateTag {
        tag: &'a str,
        commit: &'a str,
    },
    /// Show a draft release to everyone.
    PublishRelease {
        id: i64,
    },
    /// Take back a draft, a file of a draft or a tag made for one. The caller
    /// checks that it is the host's own and was never published.
    DeleteRelease {
        id: i64,
    },
    DeleteAsset {
        id: i64,
    },
    DeleteTag {
        tag: &'a str,
    },
}

/// The one GraphQL change the host ever sends.
const MARK_READY: &str = "mutation($id:ID!){markPullRequestReadyForReview(input:{pullRequestId:$id})\
{pullRequest{number isDraft repository{nameWithOwner}}}}";

/// The one GraphQL question it asks: the open pull requests with what decides
/// how each stands, in one call where REST needs three for each of them.
const OPEN_PULLS: &str = "query($owner:String!,$name:String!){repository(owner:$owner,name:$name){\
nameWithOwner pullRequests(states:OPEN,first:50,orderBy:{field:UPDATED_AT,direction:DESC}){\
totalCount nodes{number title isDraft headRefOid mergeStateStatus author{login} \
statusCheckRollup{state} latestOpinionatedReviews(first:20){nodes{state commit{oid}}}}}}}";

/// What the server's GitHub sign-in may do with a repository.
#[derive(Debug, PartialEq)]
pub(crate) enum Access {
    /// Push to it, under the name GitHub has for it now.
    Push(String),
    /// Not even see it, or only read it.
    NoPush,
    SignedOut,
}

/// Where a write goes: a fixed path in the bound repository, or GraphQL.
#[derive(Debug, PartialEq)]
enum Target {
    Repo(String),
    Graphql,
}

/// A GraphQL node ID as GitHub issues them.
fn valid_node(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-=".contains(&c))
}

const ACCEPT: &str = "Accept: application/vnd.github+json";
const VERSION: &str = "X-GitHub-Api-Version: 2026-03-10";

fn full_commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// A tag name that means the same in Git, in a path and in a URL.
pub(crate) fn valid_tag(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.ends_with(['.', '/'])
        && !name.contains("..")
        && !name.ends_with(".lock")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
}

/// The repository-relative path of a read. Every part is validated or fixed.
fn read_path(read: &Read<'_>, repository: &str) -> Result<String> {
    Ok(match *read {
        Read::Identity => String::new(),
        Read::OpenAlerts(_) => "dependabot/alerts?state=open&per_page=100".into(),
        Read::OpenPulls(_) => "pulls?state=open&per_page=100".into(),
        Read::Pull(number) => {
            ensure!(number > 0);
            format!("pulls/{number}")
        }
        Read::PullByHead(branch) => {
            ensure!(super::push::valid_branch(branch) && valid_repository(repository));
            let owner = repository
                .split_once('/')
                .map(|(o, _)| o)
                .unwrap_or_default();
            // An exact head filter: GitHub matches owner:branch literally.
            format!("pulls?head={owner}:{branch}&state=open&per_page=10")
        }
        Read::CheckRun(id) => {
            ensure!(id > 0);
            format!("check-runs/{id}")
        }
        Read::Annotations(id) => {
            ensure!(id > 0);
            format!("check-runs/{id}/annotations?per_page=100")
        }
        Read::Tag(tag) => {
            ensure!(valid_tag(tag));
            format!("git/ref/tags/{tag}")
        }
        Read::Releases => "releases?per_page=100".into(),
        Read::Release(id) => {
            ensure!(id > 0);
            format!("releases/{id}")
        }
        Read::Assets(id) => {
            ensure!(id > 0);
            format!("releases/{id}/assets?per_page=100")
        }
        Read::Issues(at) => format!("issues?state=all&{}", since(at)?),
        Read::IssueComments(at) => format!("issues/comments?{}", since(at)?),
        Read::ReviewComments(at) => format!("pulls/comments?{}", since(at)?),
        Read::Reviews(number) => {
            ensure!(number > 0);
            format!("pulls/{number}/reviews?per_page=30")
        }
        Read::Commit(id)
        | Read::Checks(id)
        | Read::Statuses(id)
        | Read::GitCommit(id)
        | Read::GitTree(id)
        | Read::GitBlob(id) => {
            ensure!(id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()));
            match read {
                Read::GitCommit(_) => format!("git/commits/{id}"),
                Read::GitTree(_) => format!("git/trees/{id}"),
                Read::GitBlob(_) => format!("git/blobs/{id}"),
                Read::Checks(_) => {
                    format!("commits/{id}/check-runs?filter=latest&per_page=100")
                }
                Read::Statuses(_) => format!("commits/{id}/statuses?per_page=100"),
                _ => format!("commits/{id}"),
            }
        }
    })
}

/// Method, target, JSON body (none for a delete) and the one success status.
fn write_request(write: &Write<'_>) -> Result<(&'static str, Target, Option<Value>, u16)> {
    Ok(match *write {
        Write::CreatePull {
            title,
            head,
            base,
            body,
            draft,
        } => {
            ensure!(super::push::valid_branch(head) && valid_base(base));
            ensure!(!title.trim().is_empty() && title.len() <= 256 && body.len() <= 65_000);
            (
                "POST",
                Target::Repo("pulls".into()),
                Some(serde_json::json!({
                    "title": title, "head": head, "base": base, "body": body,
                    "draft": draft, "maintainer_can_modify": false,
                })),
                201,
            )
        }
        Write::UpdatePull { number, body, .. } => {
            ensure!(number > 0 && body.len() <= 65_000);
            (
                "PATCH",
                Target::Repo(format!("pulls/{number}")),
                Some(serde_json::json!({ "body": body })),
                200,
            )
        }
        Write::MarkReady { node } => {
            ensure!(valid_node(node));
            (
                "POST",
                Target::Graphql,
                Some(serde_json::json!({ "query": MARK_READY, "variables": { "id": node } })),
                200,
            )
        }
        Write::Merge {
            number,
            sha,
            title,
            message,
        } => {
            ensure!(number > 0 && matches!(sha.len(), 40 | 64));
            ensure!(sha.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
            ensure!(
                !title.trim().is_empty() && title.len() <= 256 && !title.contains(char::is_control)
            );
            ensure!(message.len() <= 65_000);
            (
                "PUT",
                Target::Repo(format!("pulls/{number}/merge")),
                Some(serde_json::json!({
                    "sha": sha, "merge_method": "squash", "commit_title": title,
                    "commit_message": message,
                })),
                200,
            )
        }
        Write::DeleteRef { branch } => {
            ensure!(super::push::valid_branch(branch));
            (
                "DELETE",
                Target::Repo(format!("git/refs/heads/{branch}")),
                None,
                204,
            )
        }
        Write::DraftRelease {
            tag,
            commit,
            title,
            notes,
            prerelease,
        } => {
            ensure!(valid_tag(tag) && full_commit(commit));
            ensure!(!title.trim().is_empty() && title.len() <= 256 && notes.len() <= 125_000);
            (
                "POST",
                Target::Repo("releases".into()),
                Some(serde_json::json!({
                    "tag_name": tag, "target_commitish": commit, "name": title, "body": notes,
                    "draft": true, "prerelease": prerelease,
                })),
                201,
            )
        }
        Write::CreateTag { tag, commit } => {
            ensure!(valid_tag(tag) && full_commit(commit));
            (
                "POST",
                Target::Repo("git/refs".into()),
                Some(serde_json::json!({ "ref": format!("refs/tags/{tag}"), "sha": commit })),
                201,
            )
        }
        Write::PublishRelease { id } => {
            ensure!(id > 0);
            (
                "PATCH",
                Target::Repo(format!("releases/{id}")),
                // GitHub decides by date and version which one is the latest.
                Some(serde_json::json!({ "draft": false, "make_latest": "legacy" })),
                200,
            )
        }
        Write::DeleteRelease { id } => {
            ensure!(id > 0);
            ("DELETE", Target::Repo(format!("releases/{id}")), None, 204)
        }
        Write::DeleteAsset { id } => {
            ensure!(id > 0);
            (
                "DELETE",
                Target::Repo(format!("releases/assets/{id}")),
                None,
                204,
            )
        }
        Write::DeleteTag { tag } => {
            ensure!(valid_tag(tag));
            (
                "DELETE",
                Target::Repo(format!("git/refs/tags/{tag}")),
                None,
                204,
            )
        }
    })
}

/// The words a write carries to GitHub, each with what it is. Everything
/// else in a write is a number, a Git ID or an ID GitHub issued.
fn texts<'a>(write: &Write<'a>) -> Vec<(&'static str, &'a str)> {
    match *write {
        Write::CreatePull {
            title,
            head,
            base,
            body,
            ..
        } => vec![
            ("pull request title", title),
            ("branch name", head),
            ("branch name", base),
            ("pull request body", body),
        ],
        Write::UpdatePull { body, .. } => vec![("pull request body", body)],
        Write::Merge { title, message, .. } => {
            vec![("merge message", title), ("merge message", message)]
        }
        Write::DraftRelease {
            tag, title, notes, ..
        } => vec![
            ("tag", tag),
            ("release title", title),
            ("release notes", notes),
        ],
        Write::CreateTag { tag, .. } => vec![("tag", tag)],
        Write::MarkReady { .. }
        | Write::DeleteRef { .. }
        | Write::PublishRelease { .. }
        | Write::DeleteRelease { .. }
        | Write::DeleteAsset { .. }
        | Write::DeleteTag { .. } => Vec::new(),
    }
}

/// A default branch name as GitHub reports it, safe to send back as `base`.
pub(crate) fn valid_base(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name.ends_with(".lock")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._/".contains(&c))
}

/// The exact `gh` argument list. Nothing here comes from a caller except a
/// path built by `read_path` or `write_request`.
fn arguments(method: &str, input: bool, route: &str) -> Vec<String> {
    let mut args = vec![
        "api",
        "--hostname",
        "github.com",
        "--method",
        method,
        "--include",
    ];
    if input {
        args.extend(["--input", "-"]);
    }
    args.extend(["-H", ACCEPT, "-H", VERSION, route]);
    args.into_iter().map(str::to_owned).collect()
}

pub(crate) struct Repository<'a> {
    pub db: &'a PgPool,
    pub project: Uuid,
    pub revision: i64,
    pub name: &'a str,
}

impl Repository<'_> {
    pub(crate) async fn confirm(&self, id: i64, revision: Option<Uuid>) -> Result<()> {
        self.identity(id, Some(revision)).await
    }

    // A Git handoff can outlive maintenance authorization. Its own
    // membership and GitHub binding still apply.
    pub(crate) async fn confirm_identity(&self, id: i64) -> Result<()> {
        self.identity(id, None).await
    }

    async fn identity(&self, id: i64, maintenance: Option<Option<Uuid>>) -> Result<()> {
        let value = self.guarded(Read::Identity, maintenance).await?;
        ensure!(id > 0 && value["id"] == id);
        ensure!(
            value["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(self.name))
        );
        ensure!(value["url"].as_str().is_some_and(|s| {
            s.eq_ignore_ascii_case(&format!("https://api.github.com/repos/{}", self.name))
        }));
        Ok(())
    }

    pub(crate) async fn get(&self, read: Read<'_>) -> Result<Value> {
        let maintenance = match read {
            Read::OpenAlerts(revision) | Read::OpenPulls(revision) => Some(revision),
            _ => None,
        };
        self.guarded(read, maintenance).await
    }

    /// The repository itself, checked against the binding: its own name,
    /// API URL and a usable default branch. For the host's pull requests.
    pub(crate) async fn describe(&self) -> Result<Value> {
        let value = self.guarded(Read::Identity, None).await?;
        ensure!(
            value["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(self.name))
                && value["url"].as_str().is_some_and(|s| {
                    s.eq_ignore_ascii_case(&format!("https://api.github.com/repos/{}", self.name))
                })
                && value["default_branch"].as_str().is_some_and(valid_base)
        );
        sqlx::query(
            "UPDATE github_projects SET private=$3,private_at=now() WHERE project_id=$1 AND revision=$2",
        )
        .bind(self.project)
        .bind(self.revision)
        .bind(value["private"].as_bool())
        .execute(self.db)
        .await?;
        Ok(value)
    }

    pub(super) async fn guarded(
        &self,
        read: Read<'_>,
        maintenance: Option<Option<Uuid>>,
    ) -> Result<Value> {
        let path = read_path(&read, self.name)?;
        let mut whole: Option<Value> = None;
        let mut next = String::new();
        loop {
            let route = self.route(&format!("{path}{next}"));
            let raw = self
                .call(arguments("GET", false, &route), None, maintenance)
                .await?;
            // Only lists have pages; anything else must come whole.
            if !listed(&read) {
                return parse(&raw, 200);
            }
            let (page, more) = parse_page(&raw)?;
            let whole = match &mut whole {
                Some(list) => {
                    append(list, page)?;
                    list
                }
                None => whole.insert(page),
            };
            match more {
                Some(more) if more != next => next = more,
                Some(_) => anyhow::bail!("GitHub repeated a page"),
                None => return Ok(std::mem::take(whole)),
            }
        }
    }

    /// The check on exactly the words about to be sent: a secret refuses the
    /// write, a private detail is replaced in its JSON body. The callers do
    /// both to what they compose, so there is rarely anything left here.
    async fn guard(&self, write: &Write<'_>, body: &mut Option<Value>) -> Result<()> {
        let texts = texts(write);
        if texts.is_empty() {
            return Ok(());
        }
        let words: Vec<&str> = texts.iter().map(|(_, text)| *text).collect();
        let mut checker = Checker::sending(self, &words)
            .await
            .map_err(anyhow::Error::msg)?;
        if let Write::UpdatePull { kept, .. } = write {
            checker = checker.beside(kept);
        }
        let found: Vec<_> = texts
            .iter()
            .flat_map(|(place, text)| checker.text(place, text))
            .filter(|f| f.stand_in.is_none())
            .collect();
        ensure!(found.is_empty(), super::boundary::refused(&found));
        for field in ["title", "body", "commit_title", "commit_message", "name"] {
            if let Some(Value::String(text)) = body.as_mut().and_then(|b| b.get_mut(field)) {
                *text = checker.redact(text);
            }
        }
        Ok(())
    }

    /// One write from the closed list, under the same binding recheck.
    pub(crate) async fn write(&self, write: Write<'_>) -> Result<Value> {
        let (method, target, mut body, expect) = write_request(&write)?;
        self.guard(&write, &mut body).await?;
        let input = body.as_ref().map(serde_json::to_vec).transpose()?;
        let raw = self
            .call(
                arguments(method, input.is_some(), &self.target(&target)),
                input,
                None,
            )
            .await?;
        parse(&raw, expect)
    }

    /// One write from the closed list whose refusal matters: GitHub's status
    /// and JSON body come back for the success status and for a refusal
    /// (404, 405, 409, 422). Anything else, or no answer, is an error.
    pub(crate) async fn send(&self, write: Write<'_>) -> Result<Reply> {
        let (method, target, mut body, expect) = write_request(&write)?;
        self.guard(&write, &mut body).await?;
        let input = body.as_ref().map(serde_json::to_vec).transpose()?;
        ensure!(self.bound(None).await?, "binding changed");
        let mut cmd = self.command().await?;
        cmd.0
            .args(arguments(method, input.is_some(), &self.target(&target)));
        let raw = timeout(
            Duration::from_secs(30),
            process::execute(&mut cmd.0, input.as_deref().unwrap_or(&[]), |pipe| {
                process::capture(pipe, 1024 * 1024)
            }),
        )
        .await;
        cmd.finish().await;
        let (_, out, _) = raw??;
        ensure!(!out.truncated, "output exceeds the limit");
        reply(&String::from_utf8(out.bytes)?, expect)
    }

    /// A read whose refusal matters: any answer GitHub gives, with its status.
    pub(crate) async fn look(&self, read: Read<'_>) -> Result<Reply> {
        let route = self.route(&read_path(&read, self.name)?);
        self.answer(
            arguments("GET", false, &route),
            None,
            Duration::from_secs(30),
        )
        .await
    }

    /// The same for a write: also "you may not", which a person has to hear.
    pub(crate) async fn attempt(&self, write: Write<'_>) -> Result<Reply> {
        let (method, target, mut body, _) = write_request(&write)?;
        self.guard(&write, &mut body).await?;
        let input = body.as_ref().map(serde_json::to_vec).transpose()?;
        let args = arguments(method, input.is_some(), &self.target(&target));
        self.answer(args, input, Duration::from_secs(30)).await
    }

    async fn answer(
        &self,
        args: Vec<String>,
        input: Option<Vec<u8>>,
        wait: Duration,
    ) -> Result<Reply> {
        ensure!(self.bound(None).await?, "binding changed");
        let mut cmd = self.command().await?;
        cmd.0.args(args);
        let raw = timeout(
            wait,
            process::execute(&mut cmd.0, input.as_deref().unwrap_or(&[]), |pipe| {
                process::capture(pipe, 4 * 1024 * 1024)
            }),
        )
        .await;
        cmd.finish().await;
        let (_, out, err) = raw.map_err(|_| Failure::Unreachable)??;
        ensure!(!out.truncated, "output exceeds the limit");
        Ok(answered(&String::from_utf8(out.bytes)?, &err.display())?)
    }

    /// Add one file to a draft release, straight from the host's own copy.
    /// `gh` signs the request in; the address is fixed but for the name.
    pub(crate) async fn upload(&self, release: i64, name: &str, file: &Path) -> Result<Reply> {
        ensure!(release > 0 && valid_asset(name) && file.is_absolute());
        let size = tokio::fs::metadata(file).await?.len();
        let mut args: Vec<String> = [
            "api",
            "--hostname",
            "github.com",
            "--method",
            "POST",
            "--include",
            "--input",
        ]
        .map(str::to_owned)
        .into();
        args.push(file.to_str().context("file name")?.to_owned());
        args.extend(
            [
                "-H",
                ACCEPT,
                "-H",
                VERSION,
                "-H",
                "Content-Type: application/octet-stream",
            ]
            .map(str::to_owned),
        );
        args.push(format!(
            "https://uploads.github.com/repos/{}/releases/{release}/assets?name={}",
            self.name,
            name.replace('+', "%2B")
        ));
        self.answer(args, None, transfer(size)).await
    }

    /// What GitHub serves for one file: its SHA-256 and size. The file itself
    /// is kept only where `into` says.
    pub(crate) async fn fetch_asset(
        &self,
        asset: i64,
        size: u64,
        into: Option<&Path>,
    ) -> Result<(String, u64)> {
        ensure!(asset > 0);
        ensure!(self.bound(None).await?, "binding changed");
        let route = self.route(&format!("releases/assets/{asset}"));
        let mut cmd = self.command().await?;
        cmd.0.args([
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            "-H",
            "Accept: application/octet-stream",
            "-H",
            VERSION,
            &route,
        ]);
        let run = process::execute(&mut cmd.0, &[], |mut pipe| async move {
            use sha2::Digest;
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut file = match into {
                Some(path) => Some(tokio::fs::File::create(path).await?),
                None => None,
            };
            let (mut sum, mut total) = (sha2::Sha256::new(), 0u64);
            let mut buf = vec![0; 256 * 1024];
            loop {
                let n = pipe.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                sum.update(&buf[..n]);
                if let Some(file) = &mut file {
                    file.write_all(&buf[..n]).await?;
                }
            }
            if let Some(mut file) = file {
                file.flush().await?;
            }
            Ok((format!("{:x}", sum.finalize()), total))
        });
        let raw = timeout(transfer(size), run).await;
        cmd.finish().await;
        let (status, found, err) = raw.map_err(|_| Failure::Unreachable)??;
        if !status.success() {
            return Err(failure("", &err.display()).into());
        }
        Ok(found)
    }

    fn target(&self, target: &Target) -> String {
        match target {
            Target::Repo(path) => self.route(path),
            Target::Graphql => "graphql".into(),
        }
    }

    /// The last 32 KiB of one Actions job log as text, read whole and cut
    /// on the host. For CI repairs; the caller scrubs and labels it.
    pub(crate) async fn job_log_tail(&self, job: i64) -> Result<String> {
        ensure!(job > 0);
        let route = self.route(&format!("actions/jobs/{job}/logs"));
        let mut cmd = self.command().await?;
        cmd.0.args(arguments("GET", false, &route));
        let (status, (head, tail), _) = timeout(
            Duration::from_secs(20),
            process::execute(&mut cmd.0, &[], |pipe| log_tail(pipe, 64 << 20)),
        )
        .await??;
        cmd.finish().await;
        ensure!(status.success());
        let lines = String::from_utf8_lossy(&head);
        let mut first = lines.lines();
        ensure!(first.next().and_then(|s| s.split_ascii_whitespace().nth(1)) == Some("200"));
        let text = String::from_utf8_lossy(&tail);
        let cut = text.len().saturating_sub(32 * 1024);
        Ok(text[text.ceil_char_boundary(cut)..].to_owned())
    }

    fn route(&self, path: &str) -> String {
        if path.is_empty() {
            format!("/repos/{}", self.name)
        } else {
            format!("/repos/{}/{path}", self.name)
        }
    }

    /// One of the PR watcher's reads, with the reason when it fails. Same
    /// fixed paths, binding recheck and limits as `get`; nothing from the
    /// response but its status, rate-limit headers and JSON body is used.
    pub(crate) async fn watched(&self, read: Read<'_>) -> Result<Answer, Failure> {
        ensure_watched(&read)?;
        let path = read_path(&read, self.name).map_err(|_| Failure::Unreachable)?;
        let mut answer = self.watched_page(&path).await?;
        while listed(&read)
            && let Some(next) = answer.next.take()
        {
            let page = self.watched_page(&format!("{path}{next}")).await?;
            append(&mut answer.value, page.value).map_err(|_| Failure::Unreachable)?;
            if page.next.as_ref() == Some(&next) {
                return Err(Failure::Unreachable);
            }
            answer.next = page.next;
        }
        Ok(answer)
    }

    async fn watched_page(&self, path: &str) -> Result<Answer, Failure> {
        let args = arguments("GET", false, &self.route(path));
        self.sorted(args, &[], Duration::from_secs(8)).await
    }

    /// The repository's open pull requests, the last changed first: at most
    /// 50 rows and how many there are.
    pub(crate) async fn open_pulls(&self) -> Result<(Vec<Value>, i64), Failure> {
        let (owner, name) = self.name.split_once('/').ok_or(Failure::AccessLost)?;
        let ask = serde_json::json!({
            "query": OPEN_PULLS, "variables": { "owner": owner, "name": name },
        });
        let args = arguments("POST", true, "graphql");
        let mut answer = self
            .sorted(args, ask.to_string().as_bytes(), Duration::from_secs(20))
            .await?
            .value;
        listing(self.name, &mut answer)
    }

    /// Whether this sign-in may push to the repository. Asked before there
    /// is a connection, so there is no binding to recheck.
    pub(crate) async fn access(&self) -> Result<Access, Failure> {
        if !valid_repository(self.name) {
            return Ok(Access::NoPush);
        }
        let mut cmd = self.command().await?;
        cmd.0.args(arguments("GET", false, &self.route("")));
        let raw = timeout(
            Duration::from_secs(8),
            process::execute(&mut cmd.0, &[], |pipe| process::capture(pipe, 1024 * 1024)),
        )
        .await;
        cmd.finish().await;
        let Ok(Ok((_, out, err))) = raw else {
            return Err(Failure::Unreachable);
        };
        usable(
            &String::from_utf8_lossy(&out.bytes),
            &String::from_utf8_lossy(&err.bytes),
        )
    }

    async fn sorted(
        &self,
        args: Vec<String>,
        input: &[u8],
        wait: Duration,
    ) -> Result<Answer, Failure> {
        match self.bound(None).await {
            Ok(true) => {}
            Ok(false) => return Err(Failure::AccessLost),
            Err(_) => return Err(Failure::Unreachable),
        }
        let mut cmd = self.command().await?;
        cmd.0.args(args);
        let raw = timeout(
            wait,
            process::execute(&mut cmd.0, input, |pipe| {
                process::capture(pipe, 4 * 1024 * 1024)
            }),
        )
        .await;
        cmd.finish().await;
        let Ok(Ok((_, out, err))) = raw else {
            return Err(Failure::Unreachable);
        };
        if out.truncated {
            return Err(Failure::Unreachable);
        }
        classify(
            &String::from_utf8_lossy(&out.bytes),
            &String::from_utf8_lossy(&err.bytes),
            unix_now(),
        )
    }

    /// Whether the binding this handle was made from still holds.
    async fn bound(&self, maintenance: Option<Option<Uuid>>) -> sqlx::Result<bool> {
        if !valid_repository(self.name) {
            return Ok(false);
        }
        Ok(sqlx::query(
            "SELECT 1 FROM github_projects WHERE project_id=$1 AND revision=$2 AND repository=$3
               AND (NOT $4 OR EXISTS (SELECT FROM maintenance_projects s JOIN members m
                    ON m.project_id=s.project_id AND m.login=s.login
                    WHERE s.project_id=$1 AND s.mode<>'off' AND m.role='admin'
                    AND ($5::uuid IS NULL OR (s.event_revision=$5 AND s.event_action<>'off'))))",
        )
        .bind(self.project)
        .bind(self.revision)
        .bind(self.name)
        .bind(maintenance.is_some())
        .bind(maintenance.flatten())
        .fetch_optional(self.db)
        .await?
        .is_some())
    }

    async fn call(
        &self,
        args: Vec<String>,
        input: Option<Vec<u8>>,
        maintenance: Option<Option<Uuid>>,
    ) -> Result<String> {
        // Recheck the binding before each call, including after a slow read.
        ensure!(self.bound(maintenance).await?, "binding changed");
        let mut cmd = self.command().await?;
        cmd.0.args(args);
        let raw = timeout(Duration::from_secs(8), async {
            let (status, out, err) =
                process::execute(&mut cmd.0, input.as_deref().unwrap_or(&[]), |pipe| {
                    process::capture(pipe, 4 * 1024 * 1024)
                })
                .await?;
            ensure!(!out.truncated, "output exceeds the limit");
            let text = String::from_utf8(out.bytes)?;
            if !status.success() {
                return Err(failure(&text, &err.display()).into());
            }
            Ok(text)
        })
        .await;
        cmd.finish().await;
        raw.map_err(|_| Failure::Unreachable)?
    }

    async fn command(&self) -> Result<Gh, Failure> {
        let bin = program("SF_GH", "/usr/bin/gh");
        let mut cmd = process::command(&bin, Path::new("/"));
        for key in ["HOME", "GH_CONFIG_DIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        // Every broker call runs as the server owner's GitHub identity,
        // whoever asked for it. A project's own vault token, when there is
        // one, replaces that identity for this one short-lived child only.
        let token = super::credential::project_token(self.project)
            .await
            .map_err(|_| Failure::Unreachable)?;
        if let Some((_, value)) = &token {
            cmd.env("GH_TOKEN", value.expose());
        }
        cmd.env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1");
        Ok(Gh(cmd, token.map(|(id, _)| id)))
    }
}

/// A `gh` child and the vault entry it used, if any. The command, with the
/// token in its environment, is dropped before the entry is touched.
struct Gh(tokio::process::Command, Option<Uuid>);

impl Gh {
    async fn finish(self) {
        let Gh(cmd, entry) = self;
        drop(cmd);
        if let (Some(id), Some(vault)) = (entry, crate::vault::get()) {
            let _ = vault.touch(id).await;
        }
    }
}

/// Headers (up to 64 KiB) and the last 32 KiB of a response of at most
/// `limit` bytes. Larger responses fail rather than being cut elsewhere.
async fn log_tail(
    mut pipe: impl tokio::io::AsyncRead + Unpin,
    limit: usize,
) -> Result<(Vec<u8>, Vec<u8>)> {
    use tokio::io::AsyncReadExt;
    const KEEP: usize = 32 * 1024;
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let mut total = 0;
    let mut buf = vec![0; 8192];
    let mut body = false;
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        total += n;
        ensure!(total <= limit, "log exceeds the limit");
        let mut chunk = &buf[..n];
        if !body {
            head.extend_from_slice(chunk);
            let end = head
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|i| i + 4)
                .or_else(|| head.windows(2).position(|w| w == b"\n\n").map(|i| i + 2));
            let Some(end) = end else {
                ensure!(head.len() <= 64 * 1024, "headers exceed the limit");
                continue;
            };
            body = true;
            tail = head.split_off(end);
            chunk = &[];
        }
        tail.extend_from_slice(chunk);
        if tail.len() > 2 * KEEP {
            tail.drain(..tail.len() - KEEP);
        }
    }
    ensure!(body, "Missing response headers");
    if tail.len() > KEEP {
        tail.drain(..tail.len() - KEEP);
    }
    Ok((head, tail))
}

/// Why one of the watcher's reads failed, by what the watcher should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// A server error, a timeout, no answer or an answer that does not
    /// parse. Back off and try again.
    Unreachable,
    /// GitHub asked us to wait, until this Unix time when it said so.
    RateLimited(Option<i64>),
    /// 401, 403 or 404, or the project's binding changed: this sign-in can't
    /// see the pull request. Stop until the connection changes.
    AccessLost,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Failure::Unreachable => "GitHub did not answer",
            Failure::RateLimited(_) => "GitHub asked to wait",
            Failure::AccessLost => "GitHub refused this sign-in",
        })
    }
}
impl std::error::Error for Failure {}

/// Why a `gh` call failed. One that is signed out never asks GitHub.
fn failure(raw: &str, stderr: &str) -> Failure {
    if stderr.contains("gh auth login") {
        return Failure::AccessLost;
    }
    classify(raw, stderr, unix_now())
        .err()
        .unwrap_or(Failure::Unreachable)
}

/// A watcher read: the JSON body of every page.
pub(crate) struct Answer {
    pub value: Value,
    next: Option<String>,
}

/// The reads GitHub answers in pages of 100.
fn listed(read: &Read<'_>) -> bool {
    matches!(
        read,
        Read::Checks(_)
            | Read::Statuses(_)
            | Read::Annotations(_)
            | Read::OpenAlerts(_)
            | Read::OpenPulls(_)
            | Read::Releases
            | Read::Assets(_)
            | Read::Issues(_)
            | Read::IssueComments(_)
            | Read::ReviewComments(_)
            | Read::Reviews(_)
    )
}

/// What to add to our own fixed path for the page after this one: the page
/// number, or the cursor the alert list uses. Nothing else of the address in
/// a Link header is used.
fn next_page(link: &str) -> Result<Option<String>> {
    let Some(address) = link
        .split(',')
        .find(|part| part.contains("rel=\"next\""))
        .and_then(|part| part.split_once('<')?.1.split_once('>'))
        .map(|(address, _)| address)
    else {
        return Ok(None);
    };
    let place = address
        .split_once('?')
        .into_iter()
        .flat_map(|(_, query)| query.split('&'))
        .find(|pair| pair.starts_with("page=") || pair.starts_with("after="))
        .filter(|pair| {
            pair.len() <= 400
                && pair
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"=%_-.".contains(&b))
        });
    match place {
        Some(pair) => Ok(Some(format!("&{pair}"))),
        None => anyhow::bail!("unreadable next page"),
    }
}

/// Add a page's rows to the list read so far.
fn append(whole: &mut Value, page: Value) -> Result<()> {
    let page = match page {
        Value::Object(mut page) => page.remove("check_runs").unwrap_or_default(),
        page => page,
    };
    let rows = if whole.is_array() {
        Some(whole)
    } else {
        whole.get_mut("check_runs")
    };
    match (rows.and_then(Value::as_array_mut), page) {
        (Some(rows), Value::Array(more)) => rows.extend(more),
        _ => anyhow::bail!("missing list"),
    }
    Ok(())
}

/// The open pull requests in a GraphQL answer about exactly this repository.
/// GraphQL says 200 also when it refuses.
fn listing(repository: &str, answer: &mut Value) -> Result<(Vec<Value>, i64), Failure> {
    let refused = |kind: &str| {
        answer["errors"]
            .as_array()
            .is_some_and(|list| list.iter().any(|e| e["type"] == kind))
    };
    if refused("RATE_LIMITED") {
        return Err(Failure::RateLimited(None));
    }
    if refused("NOT_FOUND") || refused("FORBIDDEN") {
        return Err(Failure::AccessLost);
    }
    let found = &mut answer["data"]["repository"];
    match found["nameWithOwner"].as_str() {
        Some(name) if name.eq_ignore_ascii_case(repository) => {}
        // It has another name now: the connection does not hold.
        Some(_) => return Err(Failure::AccessLost),
        None => return Err(Failure::Unreachable),
    }
    let total = found["pullRequests"]["totalCount"].as_i64();
    match (found["pullRequests"]["nodes"].take(), total) {
        (Value::Array(rows), Some(total)) => Ok((rows, total)),
        _ => Err(Failure::Unreachable),
    }
}

/// What GitHub's answer about a repository says of this sign-in.
fn usable(raw: &str, stderr: &str) -> Result<Access, Failure> {
    let reply = match answered(raw, stderr) {
        Ok(reply) => reply,
        // `gh` without a sign-in never asks GitHub.
        Err(Failure::AccessLost) => return Ok(Access::SignedOut),
        Err(failure) => return Err(failure),
    };
    let may = &reply.body["permissions"];
    match (reply.status, reply.body["full_name"].as_str()) {
        (200, Some(name))
            if valid_repository(name)
                && may["push"] == true
                && reply.body["archived"] != true
                && reply.body["disabled"] != true =>
        {
            Ok(Access::Push(name.into()))
        }
        (200 | 403 | 404 | 451, _) => Ok(Access::NoPush),
        (401, _) => Ok(Access::SignedOut),
        _ => Err(Failure::Unreachable),
    }
}

/// The watcher reads a pull request by number and its head's checks. It
/// never lists pull requests.
fn ensure_watched(read: &Read<'_>) -> Result<(), Failure> {
    match read {
        Read::Pull(_) | Read::Checks(_) | Read::Statuses(_) => Ok(()),
        _ => Err(Failure::AccessLost),
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_secs() as i64)
}

/// Sort a `gh api --include` answer by the watcher's error classes. `gh`
/// prints the status line and headers for HTTP errors too; when it prints
/// nothing (no network), its one-line error may still carry `(HTTP n)`.
fn classify(raw: &str, stderr: &str, now: i64) -> Result<Answer, Failure> {
    let split = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"));
    let (status, headers, body) = match split {
        Some((head, body)) => {
            let mut lines = head.lines();
            let status = lines
                .next()
                .filter(|l| l.starts_with("HTTP/"))
                .and_then(|l| l.split_ascii_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok());
            let headers: Vec<(String, String)> = lines
                .filter_map(|h| h.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                .collect();
            (status, headers, body)
        }
        None => (None, Vec::new(), ""),
    };
    let status = status.or_else(|| {
        let at = stderr.rfind("(HTTP ")?;
        stderr[at + 6..]
            .split(')')
            .next()
            .and_then(|s| s.parse().ok())
    });
    let header = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let Some(status) = status else {
        return Err(Failure::Unreachable);
    };
    let limited = status == 429
        || (status == 403
            && (header("x-ratelimit-remaining") == Some("0")
                || header("retry-after").is_some()
                || body.to_ascii_lowercase().contains("rate limit")
                || stderr.to_ascii_lowercase().contains("rate limit")));
    if limited {
        let after = header("retry-after")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|s| (0..=86_400).contains(s))
            .map(|s| now + s);
        let reset = header("x-ratelimit-reset")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|t| (now..=now + 86_400).contains(t));
        return Err(Failure::RateLimited(after.or(reset)));
    }
    match status {
        200 => {}
        401 | 403 | 404 => return Err(Failure::AccessLost),
        _ => return Err(Failure::Unreachable),
    }
    let value = json::parse(body.as_bytes(), None).map_err(|_| Failure::Unreachable)?;
    Ok(Answer {
        value,
        next: next_page(header("link").unwrap_or_default()).map_err(|_| Failure::Unreachable)?,
    })
}

pub(super) fn identifies(repo: &str, url: &Value, path: &str) -> bool {
    url.as_str().is_some_and(|url| {
        url.eq_ignore_ascii_case(&format!("https://api.github.com/repos/{repo}/{path}"))
    })
}

/// GitHub's answer to a write: the success status or a refusal.
pub(crate) struct Reply {
    pub status: u16,
    pub body: Value,
}

/// A file name GitHub keeps as it is.
pub(crate) fn valid_asset(name: &str) -> bool {
    (1..=200).contains(&name.len())
        && !name.starts_with(['.', '-'])
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._+".contains(&c))
}

/// How long one file may take: minutes, and more for a large one on a slow line.
fn transfer(size: u64) -> Duration {
    Duration::from_secs(300 + size / (100 * 1024))
}

/// Any answer from GitHub but "not now": a server error or a rate limit.
fn answered(raw: &str, stderr: &str) -> Result<Reply, Failure> {
    let why = failure(raw, stderr);
    let status = raw
        .lines()
        .next()
        .filter(|l| l.starts_with("HTTP/"))
        .and_then(|l| l.split_ascii_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|s| *s < 500 && !matches!(why, Failure::RateLimited(_)))
        .ok_or(why)?;
    let body = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .map_or("", |(_, body)| body)
        .trim();
    // An error page need not be JSON.
    let body = json::parse(body.as_bytes(), None).unwrap_or_default();
    Ok(Reply { status, body })
}

fn reply(raw: &str, expect: u16) -> Result<Reply> {
    let (headers, body) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .unwrap_or((raw, ""));
    let status = headers
        .lines()
        .next()
        .filter(|l| l.starts_with("HTTP/"))
        .and_then(|l| l.split_ascii_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| anyhow::anyhow!("Missing response status"))?;
    ensure!(
        status == expect || matches!(status, 404 | 405 | 409 | 422),
        "unexpected status {status}"
    );
    let body = if body.trim().is_empty() {
        Value::Null
    } else {
        json::parse(body.trim_end().as_bytes(), None)?
    };
    Ok(Reply { status, body })
}

/// One page of a list, and where the next one is.
fn parse_page(raw: &str) -> Result<(Value, Option<String>)> {
    match classify(raw, "", unix_now()) {
        Ok(page) => Ok((page.value, page.next)),
        Err(_) => anyhow::bail!("unreadable page"),
    }
}

// gh --include prints a status line and headers. Reject partial data, including
// anything with a Link header. Neither headers nor CLI errors leave the broker.
fn parse(raw: &str, expect: u16) -> Result<Value> {
    let Some((headers, body)) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
    else {
        anyhow::bail!("Missing response headers");
    };
    let mut lines = headers.lines();
    let status = expect.to_string();
    ensure!(lines.next().and_then(|s| s.split_ascii_whitespace().nth(1)) == Some(status.as_str()));
    ensure!(!lines.any(|h| {
        h.split_once(':')
            .is_some_and(|(k, _)| k.eq_ignore_ascii_case("link"))
    }));
    Ok(json::parse(body.as_bytes(), None)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "example/calculator";

    #[test]
    fn reads_keep_their_exact_argument_list() {
        let path = read_path(&Read::Pull(42), REPO).unwrap();
        assert_eq!(
            arguments("GET", false, &format!("/repos/{REPO}/{path}")),
            [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--include",
                "-H",
                ACCEPT,
                "-H",
                VERSION,
                "/repos/example/calculator/pulls/42",
            ]
        );
    }

    #[test]
    fn writes_send_their_body_on_standard_input_only() {
        let write = Write::CreatePull {
            title: "Fix add; rm -rf /",
            head: "sf/b0123abcd-fix-add",
            base: "main",
            body: "--method DELETE /repos/x/y",
            draft: true,
        };
        let (method, target, body, expect) = write_request(&write).unwrap();
        assert_eq!(
            (method, &target, expect),
            ("POST", &Target::Repo("pulls".into()), 201)
        );
        let body = body.unwrap();
        assert_eq!(body["draft"], true);
        assert_eq!(body["body"], "--method DELETE /repos/x/y");
        let Target::Repo(path) = target else {
            unreachable!()
        };
        let args = arguments(method, true, &format!("/repos/{REPO}/{path}"));
        assert_eq!(
            args,
            [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "POST",
                "--include",
                "--input",
                "-",
                "-H",
                ACCEPT,
                "-H",
                VERSION,
                "/repos/example/calculator/pulls",
            ]
        );
        assert!(
            !args
                .iter()
                .any(|a| a.contains("rm -rf") || a.contains("DELETE"))
        );
        let update = write_request(&Write::UpdatePull {
            number: 7,
            body: "x",
            kept: "",
        })
        .unwrap();
        assert_eq!(
            (update.0, update.1, update.3),
            ("PATCH", Target::Repo("pulls/7".into()), 200)
        );
    }

    #[test]
    fn only_a_sign_in_that_may_push_connects() {
        let answer = |status: u16, body: &str| format!("HTTP/2.0 {status} X\r\nA: b\r\n\r\n{body}");
        let repo = |push: bool, archived: bool| {
            answer(
                200,
                &format!(
                    r#"{{"full_name":"Example/Calculator","archived":{archived},"permissions":{{"push":{push}}}}}"#
                ),
            )
        };
        let push = Access::Push("Example/Calculator".into());
        assert_eq!(usable(&repo(true, false), ""), Ok(push));
        assert_eq!(usable(&repo(false, false), ""), Ok(Access::NoPush));
        assert_eq!(usable(&repo(true, true), ""), Ok(Access::NoPush));
        assert_eq!(usable(&answer(200, "{}"), ""), Ok(Access::NoPush));
        assert_eq!(usable(&answer(404, "{}"), ""), Ok(Access::NoPush));
        assert_eq!(usable(&answer(401, "{}"), ""), Ok(Access::SignedOut));
        let hint = "To get started with GitHub CLI, please run:  gh auth login";
        assert_eq!(usable("", hint), Ok(Access::SignedOut));
        assert_eq!(usable("", "no route"), Err(Failure::Unreachable));
        assert_eq!(usable(&answer(502, ""), ""), Err(Failure::Unreachable));
    }

    #[test]
    fn the_open_pull_requests_are_one_fixed_question_about_one_repository() {
        assert!(OPEN_PULLS.starts_with("query(") && !OPEN_PULLS.contains("mutation"));
        let whole = || {
            serde_json::json!({"data":{"repository":{"nameWithOwner":"Example/Calculator",
            "pullRequests":{"totalCount":60,"nodes":[{"number":7}]}}}})
        };
        let (rows, total) = listing(REPO, &mut whole()).unwrap();
        assert_eq!((rows.len(), total), (1, 60));
        assert_eq!(
            listing("example/other", &mut whole()),
            Err(Failure::AccessLost)
        );
        for (kind, failure) in [
            ("NOT_FOUND", Failure::AccessLost),
            ("FORBIDDEN", Failure::AccessLost),
            ("RATE_LIMITED", Failure::RateLimited(None)),
            ("OTHER", Failure::Unreachable),
        ] {
            let mut no = serde_json::json!({"data":{"repository":null},"errors":[{"type":kind}]});
            assert_eq!(listing(REPO, &mut no), Err(failure), "{kind}");
        }
    }

    #[test]
    fn merge_ready_and_delete_are_fixed_and_narrow() {
        let sha = "c".repeat(40);
        let (method, target, body, expect) = write_request(&Write::Merge {
            number: 7,
            sha: &sha,
            title: "Fix add (#7)",
            message: "Adds.",
        })
        .unwrap();
        assert_eq!(
            (method, target, expect),
            ("PUT", Target::Repo("pulls/7/merge".into()), 200)
        );
        assert_eq!(
            body.unwrap(),
            serde_json::json!({"sha": sha, "merge_method": "squash", "commit_title": "Fix add (#7)", "commit_message": "Adds."})
        );
        for (number, sha, title) in [
            (0, "c".repeat(40), "t"),
            (7, "C".repeat(40), "t"),
            (7, "c".repeat(39), "t"),
            (7, "c".repeat(40), " "),
            (7, "c".repeat(40), "a\nb"),
        ] {
            let merge = Write::Merge {
                number,
                sha: &sha,
                title,
                message: "",
            };
            assert!(write_request(&merge).is_err(), "{number} {sha} {title}");
        }
        let (method, target, body, expect) = write_request(&Write::DeleteRef {
            branch: "sf/b0123abcd-fix-add",
        })
        .unwrap();
        assert_eq!(
            (method, target, body, expect),
            (
                "DELETE",
                Target::Repo("git/refs/heads/sf/b0123abcd-fix-add".into()),
                None,
                204
            )
        );
        assert_eq!(
            arguments("DELETE", false, "/repos/x/y/git/refs/heads/sf/b1"),
            [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "DELETE",
                "--include",
                "-H",
                ACCEPT,
                "-H",
                VERSION,
                "/repos/x/y/git/refs/heads/sf/b1"
            ]
        );
        for branch in [
            "main",
            "sf/../main",
            "refs/heads/sf/x",
            "sf/x/../../y",
            "heads/main",
        ] {
            assert!(
                write_request(&Write::DeleteRef { branch }).is_err(),
                "{branch}"
            );
        }
        let (method, target, body, _) = write_request(&Write::MarkReady {
            node: "PR_kwDOAbc123",
        })
        .unwrap();
        assert_eq!((method, target), ("POST", Target::Graphql));
        let body = body.unwrap();
        assert_eq!(body["query"], MARK_READY);
        assert_eq!(
            body["variables"],
            serde_json::json!({"id": "PR_kwDOAbc123"})
        );
        assert!(MARK_READY.starts_with("mutation($id:ID!){markPullRequestReadyForReview("));
        for node in ["", "a b", "x\"}", &"a".repeat(101), "id){deleteRepository"] {
            assert!(write_request(&Write::MarkReady { node }).is_err(), "{node}");
        }
    }

    #[test]
    fn refusals_come_back_with_their_status() {
        let merged = reply("HTTP/2.0 200 OK\r\nX: y\r\n\r\n{\"merged\":true}", 200).unwrap();
        assert_eq!(
            (merged.status, merged.body["merged"].clone()),
            (200, Value::Bool(true))
        );
        for status in [404, 405, 409, 422] {
            let raw = format!("HTTP/2.0 {status} Nope\r\n\r\n{{\"message\":\"m\"}}");
            let r = reply(&raw, 200).unwrap();
            assert_eq!((r.status, r.body["message"].as_str()), (status, Some("m")));
        }
        assert_eq!(
            reply("HTTP/2.0 204 No Content\r\n\r\n", 204).unwrap().body,
            Value::Null
        );
        for raw in [
            "HTTP/2.0 500 Oops\r\n\r\n{}",
            "",
            "garbage",
            "HTTP/2.0 201 Created\r\n\r\n{}",
        ] {
            assert!(reply(raw, 200).is_err(), "{raw}");
        }
    }

    #[test]
    fn writes_refuse_anything_but_a_host_branch_and_a_plain_base() {
        for (head, base) in [
            ("main", "main"),
            ("sf/../main", "main"),
            ("sf/b1-x", "main..x"),
            ("sf/b1-x", "-x"),
            ("sf/b1-x", "refs/heads/@{1}"),
            ("other:sf/b1-x", "main"),
        ] {
            let write = Write::CreatePull {
                title: "t",
                head,
                base,
                body: "",
                draft: true,
            };
            assert!(write_request(&write).is_err(), "{head} {base}");
        }
        assert!(
            write_request(&Write::UpdatePull {
                number: 0,
                body: "",
                kept: "",
            })
            .is_err()
        );
        let empty = Write::CreatePull {
            title: " ",
            head: "sf/b1-x",
            base: "main",
            body: "",
            draft: true,
        };
        assert!(write_request(&empty).is_err());
    }

    #[test]
    fn new_reads_are_fixed_paths() {
        let head = read_path(&Read::PullByHead("sf/b0123abcd-fix-add"), REPO).unwrap();
        assert_eq!(
            head,
            "pulls?head=example:sf/b0123abcd-fix-add&state=open&per_page=10"
        );
        assert!(read_path(&Read::PullByHead("sf/x&state=closed"), REPO).is_err());
        assert!(read_path(&Read::PullByHead("feature"), REPO).is_err());
        assert_eq!(read_path(&Read::CheckRun(9), REPO).unwrap(), "check-runs/9");
        assert_eq!(
            read_path(&Read::Annotations(9), REPO).unwrap(),
            "check-runs/9/annotations?per_page=100"
        );
        assert!(read_path(&Read::CheckRun(0), REPO).is_err());
        assert!(read_path(&Read::Annotations(-1), REPO).is_err());
    }

    #[test]
    fn responses_need_the_expected_status() {
        let created = "HTTP/2.0 201 Created\r\nX: y\r\n\r\n{\"number\":3}";
        assert_eq!(parse(created, 201).unwrap()["number"], 3);
        assert!(parse(created, 200).is_err());
        assert!(parse("HTTP/2.0 200 OK\r\nLink: <x>\r\n\r\n{}", 200).is_err());
    }

    #[test]
    fn watcher_reads_are_sorted_by_what_to_do() {
        let now = 1_800_000_000;
        let ok = classify("HTTP/2.0 200 OK\r\nX: y\r\n\r\n{\"number\":7}", "", now).unwrap();
        assert_eq!(ok.value["number"], 7);
        assert!(ok.next.is_none());
        let page = |link: &str| {
            classify(
                &format!("HTTP/2.0 200 OK\r\nLink: {link}\r\n\r\n[1]"),
                "",
                now,
            )
        };
        let base = "<https://api.github.com/repositories/1/x?per_page=100";
        let more = page(&format!(
            "{base}&page=1>; rel=\"prev\", {base}&page=3>; rel=\"next\""
        ))
        .unwrap();
        assert_eq!(more.next.as_deref(), Some("&page=3"));
        let more = page(&format!("{base}&after=Y3Vyc29y%3D>; rel=\"next\"")).unwrap();
        assert_eq!(more.next.as_deref(), Some("&after=Y3Vyc29y%3D"));
        assert!(
            page(&format!("{base}&page=1>; rel=\"prev\""))
                .unwrap()
                .next
                .is_none()
        );
        assert!(page("<PRIVATE>; rel=\"next\"").is_err());
        let mut whole = serde_json::json!({"total_count":2,"check_runs":[1]});
        append(
            &mut whole,
            serde_json::json!({"total_count":2,"check_runs":[2]}),
        )
        .unwrap();
        assert_eq!(whole["check_runs"], serde_json::json!([1, 2]));
        assert!(append(&mut whole, serde_json::json!({"message":"x"})).is_err());
        for status in [
            "500 Internal",
            "502 Bad Gateway",
            "504 Gateway Timeout",
            "422 Nope",
            "301 Moved",
        ] {
            let raw = format!("HTTP/2.0 {status}\r\n\r\n{{}}");
            assert_eq!(
                classify(&raw, "", now).err(),
                Some(Failure::Unreachable),
                "{status}"
            );
        }
        for status in ["401 Unauthorized", "403 Forbidden", "404 Not Found"] {
            let raw = format!("HTTP/2.0 {status}\r\n\r\n{{}}");
            assert_eq!(
                classify(&raw, "", now).err(),
                Some(Failure::AccessLost),
                "{status}"
            );
        }
        // No answer at all, a truncated body, or a body that isn't JSON.
        assert_eq!(
            classify("", "connection refused", now).err(),
            Some(Failure::Unreachable)
        );
        assert_eq!(
            classify("HTTP/2.0 200 OK\r\n\r\n{\"a\":", "", now).err(),
            Some(Failure::Unreachable)
        );
        // gh's own one-line error when it printed no headers.
        assert_eq!(
            classify("", "gh: Not Found (HTTP 404)", now).err(),
            Some(Failure::AccessLost)
        );
        assert_eq!(
            classify("", "gh: Bad Gateway (HTTP 502)", now).err(),
            Some(Failure::Unreachable)
        );
        // Rate limits: GitHub's stated wait, else its reset time.
        let limited = |raw: &str| classify(raw, "", now).err();
        assert_eq!(
            limited("HTTP/2.0 429 Too Many\r\nRetry-After: 30\r\n\r\n{}"),
            Some(Failure::RateLimited(Some(now + 30)))
        );
        let reset = format!(
            "HTTP/2.0 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n\r\n{{}}",
            now + 900
        );
        assert_eq!(limited(&reset), Some(Failure::RateLimited(Some(now + 900))));
        assert_eq!(
            limited("HTTP/2.0 403 Forbidden\r\nRetry-After: 60\r\n\r\n{}"),
            Some(Failure::RateLimited(Some(now + 60)))
        );
        assert_eq!(
            limited("HTTP/2.0 429 Too Many\r\nRetry-After: soon\r\n\r\n{}"),
            Some(Failure::RateLimited(None))
        );
        let secondary = "HTTP/2.0 403 Forbidden\r\n\r\n{\"message\":\"Secondary rate limit\"}";
        assert_eq!(limited(secondary), Some(Failure::RateLimited(None)));
        assert_eq!(
            answered(secondary, "").err(),
            Some(Failure::RateLimited(None))
        );
        assert_eq!(
            classify("", "gh: Rate limit exceeded (HTTP 403)", now).err(),
            Some(Failure::RateLimited(None))
        );
        // Only the three watched reads; never a listing.
        assert!(ensure_watched(&Read::Pull(1)).is_ok());
        assert!(ensure_watched(&Read::Checks("a")).is_ok());
        assert!(ensure_watched(&Read::Statuses("a")).is_ok());
        assert!(ensure_watched(&Read::OpenPulls(None)).is_err());
        assert!(ensure_watched(&Read::PullByHead("sf/b1-x")).is_err());
    }

    #[tokio::test]
    async fn job_logs_keep_only_the_tail() {
        let mut raw = b"HTTP/2.0 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
        raw.extend(std::iter::repeat_n(b'a', 100_000));
        raw.extend(b"END");
        let (head, tail) = log_tail(&raw[..], 1 << 20).await.unwrap();
        assert!(head.starts_with(b"HTTP/2.0 200"));
        assert_eq!(tail.len(), 32 * 1024);
        assert!(tail.ends_with(b"END"));
        assert!(log_tail(&raw[..], 1000).await.is_err());
    }
}
