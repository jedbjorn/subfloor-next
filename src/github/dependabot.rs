//! Project only the typed facts needed to track an upstream item. Never
//! retain prose, links, refs, patches or the rest of the advisory response.
use super::broker::{Read, Repository, identifies, sha};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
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

/// Which packages one Dependabot PR updates. It names a single update in its
/// branch and several in its description, one line each. Read in memory while
/// a scan runs; none of the text is kept.
struct Update {
    branch: String,
    names: Option<HashSet<String>>,
}

fn plain(name: &str) -> String {
    name.trim_start_matches('@')
        .to_lowercase()
        .replace(['/', '_', ':'], "-")
}

impl Update {
    fn read(row: &Value) -> Self {
        let branch = plain(row["head"]["ref"].as_str().unwrap_or_default());
        let body = row["body"].as_str().unwrap_or_default();
        let names: HashSet<_> = body
            .lines()
            .filter_map(|line| {
                let (name, rest) = line.trim().strip_prefix("Updates `")?.split_once('`')?;
                rest.starts_with(" from ").then(|| plain(name))
            })
            .collect();
        // GitHub cuts a long description: a missing name then says nothing.
        let whole = !names.is_empty() && !body.contains("escription has been truncated");
        Self {
            branch: format!("-{}", branch.replace("npm-and-yarn", "npm")),
            names: whole.then_some(names),
        }
    }

    /// Whether it updates `package`, also when it does not say.
    fn covers(&self, package: &str) -> bool {
        let package = plain(package);
        let versioned = |name: &str| {
            self.branch.match_indices(name).any(|(at, _)| {
                self.branch[at + name.len()..]
                    .trim_start_matches('v')
                    .starts_with(|c: char| c.is_ascii_digit())
            })
        };
        if versioned(&format!("-{package}-")) {
            return true;
        }
        if let Some(names) = &self.names {
            return names.contains(&package);
        }
        // A group's branch ends in a hash, a joint update's says "and".
        let last = self.branch.rsplit('-').next().unwrap_or_default();
        let hash = last.len() == 10 && last.bytes().all(|b| b.is_ascii_hexdigit());
        hash || self.branch.contains("-and-") || !versioned("-")
    }
}

/// Each open alert that an open Dependabot PR already updates, with the PRs.
fn covered(alerts: &[Finding], pulls: &[Finding], page: &Value) -> BTreeMap<i32, Vec<i32>> {
    let updates: Vec<_> = page
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| pulls.iter().any(|p| row["number"] == p.number))
        .map(|row| {
            (
                row["number"].as_i64().unwrap_or_default() as i32,
                Update::read(row),
            )
        })
        .collect();
    alerts
        .iter()
        .filter_map(|alert| {
            let package = alert.package.as_deref()?;
            let mut by: Vec<_> = updates
                .iter()
                .filter(|(_, update)| update.covers(package))
                .map(|(number, _)| *number)
                .collect();
            by.sort_unstable();
            (!by.is_empty()).then_some((alert.number, by))
        })
        .collect()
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
    /// By alert number, the open PRs that already update its package.
    pub covered: BTreeMap<i32, Vec<i32>>,
}

impl Scan {
    /// The open PRs that already update this alert's package.
    pub(crate) fn covering(&self, alert: i32) -> Vec<Finding> {
        let by = self.covered.get(&alert).map_or(&[][..], Vec::as_slice);
        self.pulls
            .iter()
            .flatten()
            .filter(|p| by.contains(&p.number))
            .cloned()
            .collect()
    }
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
    let mut source = |page: &Result<Value>, alerts: bool| {
        let data = page.as_ref().ok()?;
        let mut findings = project(repo.name, data, alerts).ok()?;
        if !alerts {
            findings.sort_by_key(|i| i.number);
        }
        if let Some(e) = &expected
            && e.pull.is_none() == alerts
        {
            matched = e.matches(data, &findings);
        }
        Some(findings)
    };
    let (open, drafts) = (source(&alerts, true), source(&pulls, false));
    let covered = match (&open, &drafts, &pulls) {
        (Some(alerts), Some(found), Ok(page)) => covered(alerts, found, page),
        _ => BTreeMap::new(),
    };
    let scan = Scan {
        alerts: open,
        pulls: drafts,
        matched,
        covered,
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
    fn a_pull_request_covers_only_the_packages_it_updates() {
        let update = |branch: &str, body: &str| {
            Update::read(&json!({"head":{"ref":format!("dependabot/{branch}")},"body":body}))
        };
        for (branch, package, covers) in [
            ("npm_and_yarn/minimist-1.2.8", "minimist", true),
            ("npm_and_yarn/ui/minimist-1.2.8", "minimist", true),
            ("npm_and_yarn/minimist-1.2.8", "mini", false),
            ("npm_and_yarn/minimist-1.2.8", "left-pad", false),
            ("npm_and_yarn/types/node-20.1.0", "@types/node", true),
            ("npm_and_yarn/base-64-1.0.0", "base-64", true),
            ("pip/api/Flask_Login-0.6.3", "flask-login", true),
            ("maven/org.example-core-2.1.0", "org.example:core", true),
            (
                "github_actions/actions/checkout-v5",
                "actions/checkout",
                true,
            ),
            // Nothing says what these update, so they may update anything.
            ("npm_and_yarn/tools-0a1b2c3d4e", "minimist", true),
            ("npm_and_yarn/foo-and-bar-1.2.3", "foo", true),
            ("", "minimist", true),
        ] {
            assert_eq!(
                update(branch, "").covers(package),
                covers,
                "{branch} {package}"
            );
        }
        let body = "Bumps the tools group with 2 updates.\n\nUpdates `Foo` from 1.0.0 to 1.1.0\n\
                    Updates `@scope/bar` from 2.0.0 to 2.0.1\nPRIVATE";
        let group = update("npm_and_yarn/tools-0a1b2c3d4e", body);
        assert!(group.covers("foo") && group.covers("@scope/bar") && !group.covers("minimist"));
        let cut = format!("{body}\n\n_Description has been truncated_");
        assert!(update("npm_and_yarn/tools-0a1b2c3d4e", &cut).covers("minimist"));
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
