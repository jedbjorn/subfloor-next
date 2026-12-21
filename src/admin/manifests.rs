//! Static declarations only. File names are allowlisted, script bodies and
//! source URLs never leave the parser, and package managers are never run.
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const FILE_LIMIT: u64 = 256 * 1024;
const BYTE_LIMIT: usize = 2 * 1024 * 1024;
const DIRECTORY_LIMIT: usize = 64;

#[derive(Default, Serialize)]
pub(super) struct Inventory {
    dependencies: Vec<Dependency>,
    services: Vec<Service>,
    files: usize,
    skipped: usize,
    limited: bool,
    #[serde(skip)]
    directories: usize,
    #[serde(skip)]
    bytes: usize,
}

#[derive(Serialize)]
struct Dependency {
    name: String,
    version: String,
    kind: &'static str,
    file: String,
}

#[derive(Serialize)]
struct Service {
    name: String,
    kind: &'static str,
    file: String,
}

pub(super) fn scan(root: &Path) -> io::Result<Inventory> {
    let mut result = Inventory::default();
    result.directory(root, "", true)?;
    result.dependencies.sort_by(|a, b| a.name.cmp(&b.name));
    result.services.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 150
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

// Keep ordinary constraints. Sourced dependencies can contain credentials,
// absolute paths or private registry endpoints, including in an alias.
fn version(text: &str) -> &str {
    let text = text.trim();
    if matches!(
        text,
        "latest" | "next" | "beta" | "alpha" | "workspace" | "local" | "git"
    ) {
        text
    } else if text.starts_with("workspace:") {
        "workspace"
    } else if text.is_empty() {
        "unspecified"
    } else if text.len() <= 80
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || b" .^~<>=!,|*xX+-()".contains(&c))
    {
        text
    } else {
        "other source or tag"
    }
}

impl Inventory {
    // Keep an open directory handle during traversal. A rename or symlink
    // replacement must not redirect a later manifest read outside this tree.
    fn directory(&mut self, path: &Path, prefix: &str, descend: bool) -> io::Result<()> {
        self.directories += 1;
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let base = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        if !prefix.is_empty() && fs::symlink_metadata(base.join(".git")).is_ok() {
            return Ok(());
        }
        let mut children = Vec::new();
        for (index, entry) in fs::read_dir(&base)?.enumerate() {
            if index >= 1024 || self.files + self.skipped >= 64 || self.bytes >= BYTE_LIMIT {
                self.limited = true;
                break;
            }
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            if descend
                && kind.is_dir()
                && identifier(&name)
                && !matches!(
                    name.as_str(),
                    "node_modules"
                        | "target"
                        | "vendor"
                        | "build"
                        | "dist"
                        | "coverage"
                        | "venv"
                        | "__pycache__"
                        | "out"
                )
            {
                children.push(name);
                continue;
            }
            if !matches!(
                name.as_str(),
                "package.json"
                    | "Cargo.toml"
                    | "pyproject.toml"
                    | "requirements.txt"
                    | "requirements-dev.txt"
                    | "Procfile"
                    | "Dockerfile"
                    | "compose.yml"
                    | "compose.yaml"
                    | "docker-compose.yml"
                    | "docker-compose.yaml"
            ) {
                continue;
            }
            let file = format!("{prefix}{name}");
            if kind.is_file() && self.manifest(&entry.path(), &name, &file).is_ok() {
                self.files += 1;
            } else {
                self.skipped += 1;
            }
        }
        children.sort();
        for child in children {
            if self.directories >= DIRECTORY_LIMIT {
                self.limited = true;
                break;
            }
            let nested = prefix.is_empty()
                && matches!(child.as_str(), "apps" | "packages" | "services" | "crates");
            let child_path = base.join(&child);
            if self
                .directory(&child_path, &format!("{prefix}{child}/"), nested)
                .is_err()
            {
                self.limited = true;
            }
        }
        Ok(())
    }

    fn manifest(&mut self, path: &Path, name: &str, file: &str) -> io::Result<()> {
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let metadata = handle.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > FILE_LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if name == "Dockerfile" {
            self.service(file, "Container build", "Docker");
            return Ok(());
        }
        let mut text = String::new();
        handle.take(FILE_LIMIT + 1).read_to_string(&mut text)?;
        self.bytes += text.len();
        if text.len() > FILE_LIMIT as usize || self.bytes > BYTE_LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match name {
            "package.json" => self.node(file, &serde_json::from_str(&text)?),
            "Cargo.toml" | "pyproject.toml" => {
                let doc = toml::from_str::<Value>(&text).map_err(|_| io::ErrorKind::InvalidData)?;
                if name == "Cargo.toml" {
                    self.cargo(file, &doc);
                } else {
                    self.python(file, &doc);
                }
            }
            "requirements.txt" | "requirements-dev.txt" => {
                let kind = if name.contains("-dev") {
                    "Dev"
                } else {
                    "Runtime"
                };
                for line in text.lines() {
                    self.requirement(file, line, kind);
                }
            }
            "Procfile" => {
                for line in text.lines() {
                    if let Some((name, _)) = line.split_once(':')
                        && identifier(name)
                    {
                        self.service(file, name, "Process");
                    }
                }
            }
            _ => self.compose(file, &text),
        }
        Ok(())
    }

    fn dependency(&mut self, file: &str, name: &str, constraint: &str, kind: &'static str) {
        if self.dependencies.len() == 1000 {
            self.limited = true;
            return;
        }
        if identifier(name)
            || name
                .strip_prefix('@')
                .and_then(|s| s.split_once('/'))
                .is_some_and(|(scope, package)| identifier(scope) && identifier(package))
        {
            self.dependencies.push(Dependency {
                name: name.into(),
                version: version(constraint).into(),
                kind,
                file: file.into(),
            });
        }
    }

    fn service(&mut self, file: &str, name: &str, kind: &'static str) {
        if self.services.len() == 128 {
            self.limited = true;
            return;
        }
        self.services.push(Service {
            file: file.into(),
            name: name.into(),
            kind,
        });
    }

    fn packages(&mut self, file: &str, value: &Value, kind: &'static str) {
        let Some(map) = value.as_object() else { return };
        for (name, spec) in map {
            let constraint: &str = match spec {
                Value::String(s) => s,
                _ if spec["workspace"] == true => "workspace",
                _ if spec["path"].is_string() => "local",
                _ if spec["git"].is_string() => "git",
                _ => spec["version"].as_str().unwrap_or_default(),
            };
            self.dependency(file, name, constraint, kind);
        }
    }

    fn node(&mut self, file: &str, doc: &Value) {
        for (key, kind) in [
            ("dependencies", "Runtime"),
            ("devDependencies", "Dev"),
            ("peerDependencies", "Peer"),
            ("optionalDependencies", "Optional"),
        ] {
            self.packages(file, &doc[key], kind);
        }
        if let Some(scripts) = doc["scripts"].as_object() {
            for name in scripts.keys() {
                let prefix = name.split(':').next().unwrap_or_default();
                if matches!(
                    prefix,
                    "dev" | "start" | "serve" | "preview" | "build" | "test"
                ) && name.len() <= 100
                    && name.split(':').all(identifier)
                    && scripts[name].is_string()
                {
                    self.service(file, name, "npm script");
                }
            }
        }
    }

    fn cargo(&mut self, file: &str, doc: &Value) {
        for (section, kind) in [
            ("dependencies", "Runtime"),
            ("dev-dependencies", "Dev"),
            ("build-dependencies", "Build"),
        ] {
            self.packages(file, &doc[section], kind);
        }
        self.packages(file, &doc["workspace"]["dependencies"], "Workspace");
        if let Some(bins) = doc["bin"].as_array() {
            for bin in bins {
                if let Some(name) = bin["name"].as_str().filter(|s| identifier(s)) {
                    self.service(file, name, "Rust binary");
                }
            }
        }
    }

    fn requirement(&mut self, file: &str, line: &str, kind: &'static str) {
        let line = line.split(['#', ';']).next().unwrap_or_default().trim();
        if line.starts_with('-') || line.is_empty() || line.contains("://") {
            return;
        }
        let end = line
            .find([' ', '[', '~', '>', '<', '=', '!', '('])
            .unwrap_or(line.len());
        let (name, spec) = line.split_at(end);
        let spec = spec.split_once(']').map_or(spec, |(_, suffix)| suffix);
        self.dependency(file, name, spec, kind);
    }

    fn python(&mut self, file: &str, doc: &Value) {
        if let Some(list) = doc["project"]["dependencies"].as_array() {
            for item in list.iter().filter_map(Value::as_str) {
                self.requirement(file, item, "Runtime");
            }
        }
        if let Some(groups) = doc["project"]["optional-dependencies"].as_object() {
            for list in groups.values().filter_map(Value::as_array) {
                for item in list.iter().filter_map(Value::as_str) {
                    self.requirement(file, item, "Optional");
                }
            }
        }
        if let Some(scripts) = doc["project"]["scripts"].as_object() {
            for name in scripts.keys().filter(|s| identifier(s)) {
                self.service(file, name, "Python script");
            }
        }
    }

    // Only recognize ordinary block-style, unquoted Compose service names.
    // Stop at the next top-level key. Never parse environments or commands.
    fn compose(&mut self, file: &str, text: &str) {
        let mut services = false;
        let mut indent = None;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default().trim_end();
            if line.is_empty() {
                continue;
            }
            if !line.starts_with(' ') {
                services = line == "services:";
                indent = None;
            } else if services {
                let key = line.trim_start();
                let spaces = line.len() - key.len();
                if *indent.get_or_insert(spaces) == spaces
                    && let Some((name, _)) = key.split_once(':')
                    && identifier(name)
                {
                    self.service(file, name, "Compose");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn reports_declarations_without_commands_registry_urls_or_environment_values() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("package.json"),
            r#"{
            "scripts":{"dev":"echo SECRET","postinstall":"echo SECRET"},
            "dependencies":{"@local/lib":"git+https://user:SECRET@host/private"},
            "devDependencies":{"vite":"^8.0.0"}
        }"#,
        )
        .unwrap();
        fs::write(root.join("compose.yaml"), "services:\n  web:\n    environment:\n      KEY: SECRET\n  api:\n    image: SECRET\nvolumes:\n  SECRET:\n").unwrap();
        fs::write(root.join("Procfile"), "worker: echo SECRET\n").unwrap();
        fs::write(root.join(".env"), "SECRET").unwrap();
        let inventory = scan(root).unwrap();
        assert_eq!(inventory.files, 3);
        assert_eq!(inventory.dependencies.len(), 2);
        assert_eq!(inventory.dependencies[1].version, "^8.0.0");
        assert_eq!(inventory.services.len(), 4);
        let text = serde_json::to_string(&inventory).unwrap();
        assert!(!text.contains("SECRET") && !text.contains("postinstall"));
    }

    #[test]
    fn workspace_crates_and_python_declarations() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let child = root.join("crates/app");
        fs::create_dir_all(&child).unwrap();
        fs::write(
            child.join("Cargo.toml"),
            r#"
            [dependencies]
            serde = { version = "1", features = ["derive"] }
            library = { path = "../private" }
            [dev-dependencies]
            tempfile = "3"
        "#,
        )
        .unwrap();
        fs::write(
            root.join("pyproject.toml"),
            r#"
            [project]
            dependencies = ["httpx[http2]>=0.20", "a @ https://private"]
            [project.scripts]
            cli = "private:main"
        "#,
        )
        .unwrap();
        fs::write(
            root.join("requirements-dev.txt"),
            "--extra-index-url https://private\npytest==8.0 # private",
        )
        .unwrap();
        let result = scan(root).unwrap();
        assert_eq!(result.dependencies.len(), 5);
        assert!(
            result
                .dependencies
                .iter()
                .any(|d| d.name == "serde" && d.file == "crates/app/Cargo.toml")
        );
        assert!(
            result
                .dependencies
                .iter()
                .any(|d| d.name == "httpx" && d.version == ">=0.20")
        );
        assert!(!serde_json::to_string(&result).unwrap().contains("private"));
    }

    #[test]
    fn skips_links_nested_repositories_and_oversized_or_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir(&root).unwrap();
        let outside = dir.path().join("package.json");
        fs::write(&outside, r#"{"dependencies":{"outside":"1"}}"#).unwrap();
        symlink(&outside, root.join("package.json")).unwrap();
        symlink(dir.path(), root.join("client")).unwrap();
        fs::hard_link(&outside, root.join("Procfile")).unwrap();
        fs::create_dir_all(root.join("nested/.git")).unwrap();
        fs::write(root.join("nested/requirements.txt"), "outside").unwrap();
        fs::write(
            root.join("requirements.txt"),
            vec![b'x'; FILE_LIMIT as usize + 1],
        )
        .unwrap();
        fs::write(root.join("Cargo.toml"), "[bad").unwrap();
        let result = scan(&root).unwrap();
        assert!(result.dependencies.is_empty() && result.services.is_empty());
        assert_eq!(result.skipped, 4);
        assert_eq!(result.files, 0);
    }
}
