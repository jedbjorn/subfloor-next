//! Read a small allow-list of resources through the server owner's GitHub CLI.
//! No caller can supply a hostname, URL, ref, query, headers or CLI arguments.
pub(super) mod json;

use crate::{login::program, runner::process};
use anyhow::{Result, ensure};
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

    pub(super) async fn guarded(
        &self,
        read: Read<'_>,
        maintenance: Option<Option<Uuid>>,
    ) -> Result<Value> {
        // Recheck the binding before each call, including after a slow read.
        ensure!(valid_repository(self.name));
        sqlx::query(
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
        .fetch_one(self.db)
        .await?;
        let path = match read {
            Read::Identity => String::new(),
            Read::OpenAlerts(_) => "dependabot/alerts?state=open&per_page=100".into(),
            Read::OpenPulls(_) => "pulls?state=open&per_page=100".into(),
            Read::Pull(number) => {
                ensure!(number > 0);
                format!("pulls/{number}")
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
        };
        let bin = program("SF_GH", "/usr/bin/gh");
        let mut cmd = process::command(&bin, Path::new("/"));
        for key in ["HOME", "GH_CONFIG_DIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        // Every broker read runs as the server owner's GitHub identity,
        // whoever asked for it. A project's own vault token, when there is
        // one, replaces that identity for this one short-lived child only.
        let token = project_token(self.project).await;
        if let Some((_, value)) = &token {
            cmd.env("GH_TOKEN", value.expose());
        }
        cmd.env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
            .args([
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--include",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "X-GitHub-Api-Version: 2026-03-10",
            ])
            .arg(if path.is_empty() {
                format!("/repos/{}", self.name)
            } else {
                format!("/repos/{}/{path}", self.name)
            });
        let raw = timeout(
            Duration::from_secs(8),
            process::output(&mut cmd, 4 * 1024 * 1024),
        )
        .await;
        drop(cmd);
        if let (Some((id, _)), Some(vault)) = (&token, crate::vault::get()) {
            let _ = vault.touch(*id).await;
        }
        drop(token);
        parse(&raw??)
    }
}

/// The project's `github` vault entry, if the vault can open one. A locked
/// vault, an emptied entry or any other vault error falls back to the gh
/// login without a message: the read then behaves exactly as before.
async fn project_token(project: Uuid) -> Option<(Uuid, crate::vault::Secret)> {
    let found = crate::vault::get()?
        .resolve("github", None, Some(project))
        .await
        .ok()??;
    // github entries are project-scoped only; never use another scope.
    (found.project_id == Some(project)).then_some((found.id, found.value))
}
pub(super) fn identifies(repo: &str, url: &Value, path: &str) -> bool {
    url.as_str().is_some_and(|url| {
        url.eq_ignore_ascii_case(&format!("https://api.github.com/repos/{repo}/{path}"))
    })
}

// gh --include prints a status line and headers. Reject partial data, including
// short pages with a Link header. Neither headers nor CLI errors leave the broker.
fn parse(raw: &str) -> Result<Value> {
    let Some((headers, body)) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
    else {
        anyhow::bail!("Missing response headers");
    };
    let mut lines = headers.lines();
    ensure!(lines.next().and_then(|s| s.split_ascii_whitespace().nth(1)) == Some("200"));
    ensure!(!lines.any(|h| {
        h.split_once(':')
            .is_some_and(|(k, _)| k.eq_ignore_ascii_case("link"))
    }));
    Ok(json::parse(body.as_bytes(), None)?)
}
