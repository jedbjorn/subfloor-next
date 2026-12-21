//! Project only the typed facts needed to track an upstream item. Never
//! retain prose, links, refs, patches or the rest of the advisory response.
use super::broker::{Read, Repository, identifies, sha};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Finding {
    pub number: i32,
    pub ecosystem: Option<String>,
    pub package: Option<String>,
    pub manifest: Option<String>,
    pub advisory: Option<String>,
    pub severity: Option<String>,
    pub version: Option<String>,
    pub head: Option<String>,
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<i64>,
}

fn token(text: &str, max: usize, allowed: &[u8]) -> bool {
    (1..=max).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || allowed.contains(&b))
}

fn path(text: &str, extra: &[u8]) -> bool {
    text.len() <= 240
        && text.split('/').all(|segment| {
            !matches!(segment, "." | "..")
                && !segment.eq_ignore_ascii_case(".git")
                && !segment.starts_with('-')
                && token(segment, 160, extra)
        })
}

fn alert(number: i32, item: &Value) -> Result<Finding> {
    let dependency = &item["dependency"];
    let vulnerability = &item["security_vulnerability"];
    ensure!(vulnerability["package"] == dependency["package"]);
    let package = &dependency["package"];
    let name = package["name"].as_str().context("missing package")?;
    let ecosystem = package["ecosystem"].as_str().context("missing ecosystem")?;
    let manifest = dependency["manifest_path"]
        .as_str()
        .context("missing manifest")?;
    let severity = vulnerability["severity"]
        .as_str()
        .context("missing severity")?;
    let advisory = item["security_advisory"]["ghsa_id"]
        .as_str()
        .context("missing GHSA")?;
    ensure!(token(ecosystem, 32, b"-_") && path(name, b"._-@:") && path(manifest, b"._-@"));
    ensure!(matches!(severity, "low" | "medium" | "high" | "critical"));
    ensure!(
        advisory.len() == 19
            && advisory.starts_with("GHSA-")
            && advisory[5..]
                .split('-')
                .all(|part| token(part, 4, b"") && part.len() == 4)
    );
    let version = match vulnerability.get("first_patched_version") {
        Some(Value::Null) => None,
        Some(patch) => {
            let id = patch["identifier"].as_str().context("missing version")?;
            ensure!(
                token(id, 80, b".-_+~")
                    && id
                        .trim_start_matches('v')
                        .starts_with(|c: char| c.is_ascii_digit())
            );
            Some(id.into())
        }
        None => anyhow::bail!("missing patch information"),
    };
    Ok(Finding {
        number,
        package: Some(name.into()),
        ecosystem: Some(ecosystem.into()),
        manifest: Some(manifest.into()),
        advisory: Some(advisory.into()),
        severity: Some(severity.into()),
        version,
        ..Finding::default()
    })
}

fn pull(repo: &str, number: i32, item: &Value) -> Result<Option<Finding>> {
    let user = &item["user"];
    let id = user["id"].as_u64().context("missing author ID")?;
    let login = user["login"].as_str().context("missing author")?;
    if id != 49699333 && login != "dependabot[bot]" {
        return Ok(None);
    }
    ensure!(id == 49699333 && login == "dependabot[bot]" && user["type"] == "Bot");
    for branch in ["base", "head"] {
        ensure!(
            item[branch]["repo"]["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(repo))
        );
    }
    Ok(Some(Finding {
        number,
        pull_id: item["id"].as_i64().filter(|&n| n > 0),
        repository_id: item["base"]["repo"]["id"]
            .as_i64()
            .filter(|&n| n > 0 && item["head"]["repo"]["id"] == n),
        head: Some(sha(&item["head"]["sha"])?.into()),
        base: Some(sha(&item["base"]["sha"])?.into()),
        ..Finding::default()
    }))
}

// Any missing, unexpected or ambiguous record makes this source incomplete.
// A failed source must never retire a previously tracked item.
fn project(repo: &str, page: &Value, alerts: bool) -> Result<Vec<Finding>> {
    let rows = page.as_array().context("missing list")?;
    ensure!(rows.len() < 100);
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for row in rows {
        let number = i32::try_from(row["number"].as_i64().context("missing number")?)?;
        ensure!(number > 0 && seen.insert(number) && row["state"] == "open");
        let kind = if alerts { "dependabot/alerts" } else { "pulls" };
        ensure!(identifies(repo, &row["url"], &format!("{kind}/{number}")));
        if alerts {
            results.push(alert(number, row)?);
        } else if let Some(item) = pull(repo, number, row)? {
            results.push(item);
        }
    }
    Ok(results)
}

pub(crate) struct Expected<'a> {
    pub revision: Uuid,
    pub repository: i64,
    pub number: i32,
    pub updated_at: &'a str,
    pub pull: Option<(i64, &'a str)>,
}

impl Expected<'_> {
    // The full page already passed project(), including unique numbers,
    // GitHub resource identity, state and bot account checks.
    fn matches(&self, page: &Value, findings: &[Finding]) -> bool {
        findings.iter().any(|i| i.number == self.number)
            && page.as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["number"] == self.number
                        && row["updated_at"] == self.updated_at
                        && self.pull.is_none_or(|(id, head)| {
                            row["id"] == id
                                && row["head"]["sha"] == head
                                && row["head"]["repo"]["id"] == self.repository
                                && row["base"]["repo"]["id"] == self.repository
                        })
                })
            })
    }
}

pub(crate) struct Scan {
    pub alerts: Option<Vec<Finding>>,
    pub pulls: Option<Vec<Finding>>,
    pub matched: bool,
}

pub(crate) async fn scan(repo: &Repository<'_>, expected: Option<Expected<'_>>) -> Result<Scan> {
    let revision = expected.as_ref().map(|e| e.revision);
    if let Some(e) = &expected {
        repo.confirm(e.repository, revision).await?;
    }
    let (alerts, pulls) = tokio::join!(
        repo.get(Read::OpenAlerts(revision)),
        repo.get(Read::OpenPulls(revision))
    );
    let mut matched = false;
    let mut source = |page: Result<Value>, alerts: bool| {
        let data = page.ok()?;
        let mut findings = project(repo.name, &data, alerts).ok()?;
        if !alerts {
            findings.sort_by_key(|i| i.number);
        }
        if let Some(e) = &expected
            && e.pull.is_none() == alerts
        {
            matched = e.matches(&data, &findings);
        }
        Some(findings)
    };
    let scan = Scan {
        alerts: source(alerts, true),
        pulls: source(pulls, false),
        matched,
    };
    if let Some(e) = &expected {
        // A transfer or replacement of owner/name during the reads invalidates both.
        repo.confirm(e.repository, revision).await?;
    }
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPO: &str = "example/app";

    #[test]
    fn only_structured_upgrade_facts() {
        let package = json!({"name":"@scope/component","ecosystem":"npm"});
        let mut row = json!({
            "number":7,"state":"open","url":"https://api.github.com/repos/example/app/dependabot/alerts/7",
            "dependency":{"manifest_path":"ui/package-lock.json","package":package},
            "security_advisory":{"ghsa_id":"GHSA-xvch-5gv4-984h","summary":"PRIVATE"},
            "security_vulnerability":{"package":package,"severity":"high","first_patched_version":{"identifier":"1.2.3"}}
        });
        let findings = project(REPO, &json!([row]), true).unwrap();
        assert_eq!(findings[0].version.as_deref(), Some("1.2.3"));
        assert!(!json!(findings).to_string().contains("PRIVATE"));
        assert!(project("another/app", &json!([row]), true).is_err());
        assert!(project(REPO, &json!([row, row]), true).is_err());
        for (path, value) in [
            ("/dependency/manifest_path", "../outside"),
            ("/dependency/manifest_path", "/etc/passwd"),
            ("/dependency/manifest_path", "package.json\nPRIVATE"),
            ("/security_vulnerability/package/name", "unrelated"),
            (
                "/security_vulnerability/first_patched_version/identifier",
                "1.2.3;exit",
            ),
            ("/security_advisory/ghsa_id", "other"),
            ("/state", "fixed"),
        ] {
            let mut bad = row.clone();
            *bad.pointer_mut(path).unwrap() = json!(value);
            assert!(project(REPO, &json!([bad]), true).is_err());
        }
        row["security_vulnerability"]["first_patched_version"] = Value::Null;
        assert!(
            project(REPO, &json!([row]), true).unwrap()[0]
                .version
                .is_none()
        );
    }

    #[test]
    fn verified_bot_identity_and_complete_page() {
        let mut row = json!({
            "number":9,"state":"open","url":"https://api.github.com/repos/example/app/pulls/9",
            "user":{"login":"dependabot[bot]","type":"Bot","id":49699333},
            "head":{"repo":{"full_name":REPO},"sha":"a".repeat(40)},
            "base":{"repo":{"full_name":REPO},"sha":"b".repeat(40)},
            "title":"PRIVATE", "body":"PRIVATE"
        });
        let findings = project(REPO, &json!([row]), false).unwrap();
        assert_eq!(findings[0].number, 9);
        assert!(!json!(findings).to_string().contains("PRIVATE"));
        assert!(project(REPO, &json!(vec![row.clone(); 100]), false).is_err());
        row["user"]["id"] = json!(123);
        assert!(project(REPO, &json!([row]), false).is_err());
        row["user"]["login"] = json!("renovate[bot]");
        assert!(project(REPO, &json!([row]), false).unwrap().is_empty());
    }
}
