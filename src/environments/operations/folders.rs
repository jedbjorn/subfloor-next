//! Folders that server DevOps names: the host resolves and checks each one,
//! adds it as a project, and reads its repository.
use super::*;
use crate::{changes::What, runner::process};
use std::{
    path::{Component, Path, PathBuf},
    time::Duration,
};

const GIT_TIMEOUT: Duration = Duration::from_secs(20);

/// The server account's home, resolved.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .and_then(|h| h.canonicalize().ok())
}

/// A path as the owner reads it: `~/…` inside the home.
pub(super) fn shown(path: &Path) -> String {
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

const OFF_LIMITS: &str = "Choose a folder in the server account's home, outside hidden folders, Subfloor's state and credential stores.";

/// Places no operation reads or adds: Subfloor's state and vault key, and
/// the provider homes this server was started with. Every hidden folder in
/// the home (SSH, GnuPG, cloud and provider configuration, ~/.local) is
/// refused by `place` as well.
fn protected(app: &App) -> Vec<PathBuf> {
    let mut list = vec![app.cfg.state.clone()];
    if let Some(key) = &app.cfg.vault_key_file {
        list.push(key.clone());
    }
    for key in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "OPENCODE_CONFIG_DIR",
        "GNUPGHOME",
        "PASSWORD_STORE_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ] {
        if let Some(value) = std::env::var_os(key).map(PathBuf::from)
            && value.is_absolute()
        {
            list.push(value.canonicalize().unwrap_or(value));
        }
    }
    list
}

/// Resolve a project folder named by the model: it may neither be nor contain
/// a protected place. The host canonicalizes it, so a symbolic link is judged
/// by where it leads.
pub(super) fn place(app: &App, raw: &str) -> Api<PathBuf> {
    let home = home().ok_or_else(|| bad("This server account has no home folder."))?;
    check(raw, &home, &protected(app))
}

fn check(raw: &str, home: &Path, protected: &[PathBuf]) -> Api<PathBuf> {
    let home = home.to_path_buf();
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return Err(bad("Name a folder, such as ~/Repos/app."));
    }
    let path = if raw == "~" {
        home.clone()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    };
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(bad("Use a full folder path, such as ~/Repos/app."));
    }
    let path = path
        .canonicalize()
        .map_err(|_| bad(&format!("{} isn't a folder on this server.", shown(&path))))?;
    if !path.is_dir() {
        return Err(bad(&format!("{} isn't a folder.", shown(&path))));
    }
    let inside = path.strip_prefix(&home).map_err(|_| bad(OFF_LIMITS))?;
    if inside
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    {
        return Err(bad(OFF_LIMITS));
    }
    if path == home {
        return Err(bad("Choose the project's own folder, not the home folder."));
    }
    for place in protected {
        if path.starts_with(place) || place.starts_with(&path) {
            return Err(bad(OFF_LIMITS));
        }
    }
    Ok(path)
}

fn git(dir: &Path) -> tokio::process::Command {
    let mut cmd = process::command(Path::new("/usr/bin/git"), dir);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "gc.auto=0",
            "-c",
            "protocol.allow=never",
        ]);
    cmd
}

pub(super) async fn query(dir: &Path, args: &[&str], limit: usize) -> Option<String> {
    let mut cmd = git(dir);
    cmd.args(args);
    tokio::time::timeout(GIT_TIMEOUT, process::output(&mut cmd, limit))
        .await
        .ok()?
        .ok()
}

impl Session<'_> {
    pub(super) async fn progress(&self, text: &str) {
        let _ = sqlx::query(
            "UPDATE runs SET progress=$2 WHERE id=$1 AND status='running' AND NOT cancel_requested",
        )
        .bind(self.run)
        .bind(text)
        .execute(&self.app.db)
        .await;
        self.app.private_changed_in(&self.login, What::of(self.run));
    }

    /// Save a receipt for a step that changed nothing in the database.
    pub(super) async fn note(&mut self, receipt: &str) -> Api<()> {
        // Recording a result must never cause the operation to run again.
        let tx = self.lock(None, false).await?;
        self.commit(tx, receipt).await
    }

    pub(super) async fn add_project(
        &mut self,
        folder: &str,
        projects: &[(String, Known)],
    ) -> Api<()> {
        let root = place(self.app, folder)?;
        if let Some((handle, p)) = projects.iter().find(|(_, p)| Path::new(&p.path) == root) {
            return Err(conflict(&format!(
                "{} is already project {handle} {}.",
                shown(&root),
                json!(p.name)
            )));
        }
        let mut tx = self.begin(None).await?;
        let value = crate::api::add_existing(&mut tx, &root).await?;
        let known = Known {
            id: value["id"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .ok_or_else(stale)?,
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            path: value["path"].as_str().unwrap_or_default().to_owned(),
        };
        self.commit(
            tx,
            &format!(
                "Added project {} from {}: {}, on Local.",
                json!(known.name),
                shown(&root),
                crate::team::name(value["mode"].as_str().unwrap_or_default())
            ),
        )
        .await?;
        crate::github::found::ask(known.id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_stay_in_the_home_outside_protected_places() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let home = base.join("home");
        let state = home.join("subfloor-state");
        let codex = home.join("codex-home");
        for dir in [
            "home/Repos/app/src",
            "home/.ssh",
            "home/.config/gh",
            "home/subfloor-state/profiles",
            "home/codex-home",
            "outside/secret",
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(base.join("outside"), home.join("Repos/escape")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("Repos/keys")).unwrap();
        std::os::unix::fs::symlink(&state, home.join("Repos/state-link")).unwrap();
        let guarded = [state.clone(), codex.clone()];
        let ok = |path: &Path| check(path.to_str().unwrap(), &home, &guarded);
        let refused = |path: &Path| ok(path).unwrap_err().1;
        for folder in [home.join("Repos/app"), home.join("Repos")] {
            assert_eq!(ok(&folder).ok(), Some(folder));
        }
        assert!(refused(&home).contains("own folder"));
        for path in [
            state.clone(),
            state.join("profiles"),
            codex,
            home.join(".ssh"),
            home.join(".config/gh"),
            base.join("outside/secret"),
            "/".into(),
            home.join("Repos/escape"),
            home.join("Repos/keys"),
            home.join("Repos/state-link"),
        ] {
            assert_eq!(refused(&path), OFF_LIMITS, "{}", path.display());
        }
        for raw in [
            "Repos/app",
            "",
            "~user/Repos",
            &format!("{}/Repos/../Repos/app", home.display()),
        ] {
            assert!(
                refused(Path::new(raw)).contains("full folder path") || raw.is_empty(),
                "{raw}"
            );
        }
        assert!(refused(&home.join("Repos/missing")).contains("isn't a folder"));
    }
}
