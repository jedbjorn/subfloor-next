//! A project member can open its configured remote, if it has a browser URL.
//! Read local Git config on demand, without invoking credentials or network operations.
use crate::{Api, App, auth::Operator};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use reqwest::Url;
use serde_json::json;
use uuid::Uuid;

pub async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let (path, configured) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT p.path,g.repository FROM projects p
         JOIN members m ON m.project_id=p.id
         LEFT JOIN github_projects g ON g.project_id=p.id
         WHERE p.id=$1 AND m.login=$2",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    let url = if let Some(repo) =
        configured.filter(|name| crate::github::broker::valid_repository(name))
    {
        Some(format!("https://github.com/{repo}"))
    } else {
        let roots = crate::files::ProjectRoots::of(&app, &login).await?;
        let path = tokio::fs::canonicalize(path).await.ok();
        let Some(path) = path.filter(|path| roots.allows(path)) else {
            return Ok(Json(json!({"url":null})));
        };
        let url = crate::runner::origin(&path)
            .await
            .as_deref()
            .and_then(browser_url);
        super::access(&app, id, &login, false).await?;
        url
    };
    Ok(Json(json!({"url":url})))
}

pub(crate) fn browser_url(remote: &str) -> Option<String> {
    // Whitespace, encoded path segments and backslashes have ambiguous
    // interpretations between Git, URL parsers and browsers.
    if remote.len() > 4096
        || remote.chars().any(|c| c.is_whitespace() || c.is_control())
        || remote.contains('\\')
    {
        return None;
    }

    // OpenSSH's scp-style clone syntax has no // and uses a relative path.
    let remote = remote.split(['?', '#']).next()?;
    let (url, path) = if let Some((_, address)) = remote.split_once("://") {
        let (_, path) = address.split_once('/')?;
        (Url::parse(remote).ok()?, path)
    } else {
        let (authority, path) = remote.split_once(':')?;
        if authority.contains('/')
            || !(authority.contains('@') || authority.contains('.'))
            || path.starts_with('/')
        {
            return None;
        }
        (Url::parse(&format!("ssh://{authority}/{path}")).ok()?, path)
    };
    let scheme = match url.scheme() {
        "https" => "https",
        "http" => "http",
        "ssh" if url.port().is_none_or(|port| port == 22) => "https",
        "git" if url.port().is_none_or(|port| port == 9418) => "https",
        _ => return None,
    };
    let host = url.host_str()?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if !path.contains('/')
        || path.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
        })
    {
        return None;
    }
    // Build a fresh URL from validated public coordinates. User info, query
    // and fragment may contain secrets and are intentionally excluded.
    let authority = match (url.scheme(), url.port()) {
        ("https" | "http", Some(port)) => format!("{host}:{port}"),
        _ => host.into(),
    };
    let browser = Url::parse(&format!("{scheme}://{authority}/{path}")).ok()?;
    if !browser.username().is_empty() || browser.password().is_some() {
        return None;
    }
    Some(browser.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_remote_urls() {
        for (remote, expected) in [
            (
                "https://github.com/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "https://token:secret@github.com/owner/repo.git?key=private#secret",
                "https://github.com/owner/repo",
            ),
            (
                "git@github.com:owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "ssh://git@github.com:22/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "git://github.com/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "https://gitlab.example.test:8443/group/subgroup/repo.git",
                "https://gitlab.example.test:8443/group/subgroup/repo",
            ),
        ] {
            assert_eq!(browser_url(remote).as_deref(), Some(expected));
        }
    }

    #[test]
    fn excludes_local_and_ambiguous_remotes() {
        for remote in [
            "/home/operator/repo.git",
            "../owner/repo.git",
            "file:///home/operator/repo",
            "ext::command",
            "javascript:alert(1)",
            "ftp://github.com/owner/repo",
            "git@github.com:/home/operator/repo",
            "ssh://git@example.test:2222/owner/repo",
            "https://github.com/owner%2frepo.git",
            "https://github.com/owner/%2e%2e/repo",
            "https://github.com/owner/../repo",
            "javascript:owner/repo",
            "file:owner/repo",
            "https://github.com/owner/repo\nhttps://private.example.test/owner/repo",
            "https://github.com/owner/repo\\evil",
            "https://github.com/owner/",
        ] {
            assert_eq!(browser_url(remote), None, "{remote}");
        }
    }
}
