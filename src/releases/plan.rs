//! `.subfloor/release.json`: how a project is built, tested and packaged. It
//! is read from the commit a release is made of, so it changes through review
//! like the code does.
use crate::environments::boxes::release::Requirements;
use crate::github::broker::{valid_asset, valid_tag};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(super) const FILE: &str = ".subfloor/release.json";
/// What the server adds to every release.
pub(super) const SUMS: &str = "SHA256SUMS";
pub(super) const SIGNATURE: &str = "SHA256SUMS.sig";
pub(super) const SIGNERS: &str = "allowed_signers";
/// GitHub takes files under 2 GiB.
const MAX_FILE: u64 = (2 << 30) - 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    #[serde(default = "tag")]
    pub tag: String,
    #[serde(default)]
    pub build: Vec<Step>,
    pub files: Vec<String>,
    #[serde(default)]
    pub test: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_box: Option<Requirements>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    pub name: String,
    pub run: String,
    #[serde(default)]
    pub on: On,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(super) enum On {
    #[default]
    #[serde(rename = "server")]
    Server,
    #[serde(rename = "test box")]
    TestBox,
}

fn tag() -> String {
    "v{version}".into()
}

impl Plan {
    /// The file's text, or one sentence about what to change in it.
    pub(super) fn read(text: &str) -> Result<Self, String> {
        let mut plan: Plan =
            serde_json::from_str(text).map_err(|e| format!("{FILE} can't be read: {e}."))?;
        let say = |what: &str| Err(format!("{FILE}: {what}"));
        if !plan.tag.contains("{version}") {
            return say("tag needs {version} in it.");
        }
        if plan.files.is_empty() {
            return say("name at least one file.");
        }
        for step in plan.build.iter().chain(&plan.test) {
            let name = step.name.trim();
            if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
                return say("every step needs a name of one line, up to 60 characters.");
            }
            if step.run.trim().is_empty() || step.run.contains('\0') {
                return say("every step needs a command in run.");
            }
        }
        if plan.build.iter().any(|s| s.on != On::Server) {
            return say("build steps run on the server. Only tests can run on a test box.");
        }
        if let Some(needs) = &mut plan.test_box {
            if !plan.test.iter().any(|s| s.on == On::TestBox) {
                return say("test_box needs at least one test on a test box.");
            }
            needs.resolve().map_err(|why| format!("{FILE}: {why}"))?;
        }
        for file in &plan.files {
            let parts = || file.split('/');
            if file.starts_with('/') || parts().any(|p| p.is_empty() || p == "." || p == "..") {
                return say("write files as paths inside the project, such as dist/*.tar.gz.");
            }
        }
        Ok(plan)
    }

    pub(super) fn tag_for(&self, version: &str) -> Result<String, String> {
        let tag = self.tag.replace("{version}", version);
        if valid_tag(&tag) {
            Ok(tag)
        } else {
            Err(format!("{FILE}: {tag} can't be a tag."))
        }
    }

    /// The built files in `root`, in the order of their names.
    pub(super) fn collect(&self, root: &Path, version: &str) -> Result<Vec<PathBuf>, String> {
        let mut found: Vec<PathBuf> = Vec::new();
        for pattern in &self.files {
            let pattern = pattern.replace("{version}", version);
            let parts: Vec<&str> = pattern.split('/').collect();
            let before = found.len();
            expand(root, &parts, &mut found);
            if found.len() == before {
                return Err(format!("The build made no file {pattern}."));
            }
        }
        found.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        found.dedup();
        for pair in found.windows(2) {
            if pair[0].file_name() == pair[1].file_name() {
                return Err(format!("Two built files have the name {}.", name(&pair[0])));
            }
        }
        for file in &found {
            let name = name(file);
            if !valid_asset(&name) || [SUMS, SIGNATURE, SIGNERS].contains(&name.as_str()) {
                return Err(format!("A release file can't be named {name}."));
            }
            if file.metadata().map_or(0, |m| m.len()) > MAX_FILE {
                return Err(format!("{name} is too large. GitHub takes up to 2 GiB."));
            }
        }
        Ok(found)
    }
}

pub(super) fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Regular files below `dir` that fit `parts`. Never through a link.
fn expand(dir: &Path, parts: &[&str], found: &mut Vec<PathBuf>) {
    let Some((first, rest)) = parts.split_first() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !fits(first, &entry.file_name().to_string_lossy()) {
            continue;
        }
        if rest.is_empty() && kind.is_file() {
            found.push(entry.path());
        } else if !rest.is_empty() && kind.is_dir() {
            expand(&entry.path(), rest, found);
        }
    }
}

/// `*` stands for any part of a name.
fn fits(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => name.strip_prefix(head).is_some_and(|rest| {
            (0..=rest.len())
                .filter(|i| rest.is_char_boundary(*i))
                .any(|i| fits(tail, &rest[i..]))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_repository_can_be_released() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let plan = Plan::read(include_str!("../../.subfloor/release.json")).unwrap();
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(plan.tag_for(version).unwrap(), format!("v{version}"));
        let needs = plan.test_box.as_ref().unwrap();
        assert_eq!(needs.platform, "linux");
        assert_eq!(needs.arch.as_deref(), Some(std::env::consts::ARCH));
        assert!(needs.user_namespaces && needs.tools.iter().any(|tool| tool == "cargo"));
        let tests: Vec<_> = plan.test.iter().map(|s| (s.run.as_str(), s.on)).collect();
        // What a copy without Git history skips on the server runs on the box.
        let expected = [
            ("scripts/release/test-all", On::Server),
            ("scripts/release/test-upgrade", On::TestBox),
            ("scripts/release/test-all update ops-fleet", On::TestBox),
        ];
        assert_eq!(tests, expected);
        for step in plan.build.iter().chain(&plan.test) {
            let script = step.run.split_whitespace().next().unwrap();
            assert!(root.join(script).is_file(), "{}", step.run);
        }
    }

    const GOOD: &str = r#"{"build":[{"name":"Build","run":"make"}],
        "files":["dist/app-{version}-*.tar.gz"],
        "test":[{"name":"Suites","run":"make test","on":"test box"}]}"#;

    #[test]
    fn release_requirements_are_optional_and_saved_with_the_build() {
        let old: Plan = serde_json::from_str(GOOD).unwrap();
        assert!(old.test_box.is_none());
        let with = |fields: &str| {
            GOOD.replace(
                "\"files\":",
                &format!("\"test_box\":{{{fields}}},\"files\":"),
            )
        };
        let plan = Plan::read(&with(r#""platform":"linux","arch":"build""#)).unwrap();
        let saved = serde_json::to_value(plan).unwrap();
        assert_eq!(saved["test_box"]["arch"], std::env::consts::ARCH);
        assert!(Plan::read(&with(r#""platform":"macos","arch":"arm64""#)).is_ok());
        for invalid in [
            r#""platform":"unix""#,
            r#""platform":"linux","arch":"x86_64 / arm64""#,
            r#""platform":"macos","user_namespaces":true"#,
            r#""platform":"linux","tools":["git --help"]"#,
            r#""platform":"linux","check":"make test""#,
        ] {
            assert!(Plan::read(&with(invalid)).is_err(), "{invalid}");
        }
        assert_eq!(
            Plan::read(&with(r#""platform":"windows""#)).unwrap_err(),
            ".subfloor/release.json: Use linux or macos for test_box.platform."
        );
        assert!(
            Plan::read(
                &with(r#""platform":"linux""#).replace("\"on\":\"test box\"", "\"on\":\"server\"")
            )
            .is_err()
        );
    }

    #[test]
    fn release_can_collect_committed_files_without_a_build() {
        let dir = tempfile::tempdir().unwrap();
        let artifact = dir.path().join("example.tar.gz");
        std::fs::write(&artifact, "example artifact").unwrap();
        for text in [
            r#"{"files":["example.tar.gz"]}"#,
            r#"{"build":[],"files":["example.tar.gz"]}"#,
        ] {
            let plan = Plan::read(text).unwrap();
            assert!(plan.build.is_empty());
            assert_eq!(plan.collect(dir.path(), "1.0").unwrap(), [artifact.clone()]);
        }
        assert!(Plan::read(r#"{"files":[]}"#).is_err());
    }

    #[test]
    fn a_plan_says_what_is_wrong_with_it() {
        let plan = Plan::read(GOOD).unwrap();
        assert_eq!(plan.tag_for("1.2.0").unwrap(), "v1.2.0");
        assert_eq!(plan.test[0].on, On::TestBox);
        for (from, to, says) in [
            (r#""run":"make"}"#, r#""run":" "}"#, "command in run"),
            ("dist/app", "../app", "inside the project"),
            ("dist/app", "/app", "inside the project"),
            (
                r#"{"build":[{"#,
                r#"{"tag":"latest","build":[{"#,
                "{version}",
            ),
            (r#"{"build":[{"#, r#"{"deploy":true,"build":[{"#, "deploy"),
            (
                r#""run":"make"}"#,
                r#""run":"make","on":"test box"}"#,
                "build steps",
            ),
        ] {
            let text = GOOD.replacen(from, to, 1);
            assert_ne!(text, GOOD, "{from}");
            let problem = Plan::read(&text).unwrap_err();
            assert!(problem.contains(says), "{problem}");
        }
    }

    #[test]
    fn only_whole_files_of_the_project_are_collected() {
        let dir = tempfile::tempdir().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir(&dist).unwrap();
        let plan = Plan::read(GOOD).unwrap();
        let missing = plan.collect(dir.path(), "1.0").unwrap_err();
        assert!(missing.contains("dist/app-1.0-*.tar.gz"), "{missing}");
        std::fs::write(dist.join("app-0.9-x86_64.tar.gz"), "old").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dist.join("app-1.0-link.tar.gz")).unwrap();
        assert!(plan.collect(dir.path(), "1.0").is_err());
        std::fs::write(dist.join("app-1.0-x86_64.tar.gz"), "new").unwrap();
        let found = plan.collect(dir.path(), "1.0").unwrap();
        assert_eq!(found, [dist.join("app-1.0-x86_64.tar.gz")]);
        let mut plan = plan;
        plan.files = vec!["dist/*".into()];
        std::fs::write(dist.join(SUMS), "").unwrap();
        assert!(plan.collect(dir.path(), "1.0").unwrap_err().contains(SUMS));
    }
}
