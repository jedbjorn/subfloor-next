//! A repository's own instruction files, AGENTS.md and CLAUDE.md. No shell is
//! given them: the app writes everything an agent starts with. The files are
//! never changed or removed.
//!
//! What a person wrote in them still matters once. Until an admin has had
//! them gone through, the app names them, and ADM reads them in one chat
//! (`skills/read-instructions`, or while it sets the project up) and puts
//! what holds where every shell finds it: checks, decisions and proposed
//! rules. The server owner's projects also count the files in the folders
//! above them, below the home folder.
use crate::{App, auth::LOCAL, files::ProjectRoots, runner};
use sqlx::PgPool;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const NAMES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
/// v1 wrote its own boot text into these files. It would tell the shell it
/// is a v1 shell.
const V1_BOOT: &str = "# Subfloor — Boot";
const READ_LIMIT: u64 = 1024 * 1024;

/// v1's generated file, which no shell here should follow.
fn v1_boot(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with(V1_BOOT)
}

/// A line that only pulls in AGENTS.md: an import or a bare link.
fn imports_agents(line: &str) -> bool {
    let line = line.trim().trim_start_matches(['-', '*']).trim();
    let target = line.strip_prefix('@').or_else(|| {
        line.strip_prefix('[')
            .and_then(|l| l.strip_suffix(')'))
            .and_then(|l| l.split_once("]("))
            .map(|(_, target)| target)
    });
    target.is_some_and(|t| t.trim_start_matches("./") == NAMES[0])
}

/// The files of one folder that say something of their own. `found` follows
/// `NAMES`.
fn folder(found: [Option<String>; 2], label: &str) -> Vec<String> {
    let [agents, claude] = found;
    let claude = claude.filter(|c| agents.as_ref() != Some(c)).map(|c| {
        if agents.is_none() {
            return c;
        }
        c.lines()
            .filter(|l| !imports_agents(l))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let mut docs = Vec::new();
    for (name, text) in NAMES.into_iter().zip([agents, claude]) {
        let Some(text) = text.filter(|t| !v1_boot(t)) else {
            continue;
        };
        // Only a heading left once the import is gone says nothing.
        if text
            .lines()
            .all(|l| l.trim().is_empty() || l.starts_with('#'))
        {
            continue;
        }
        docs.push(format!("{label}{name}"));
    }
    docs
}

/// A file in `dir`, unless a link leads outside `within`.
fn read(dir: &Path, name: &str, within: &Path, roots: &ProjectRoots) -> Option<String> {
    let path = dir.join(name).canonicalize().ok()?;
    let meta = path.metadata().ok()?;
    if !path.starts_with(within) || !roots.allows(&path) || !meta.is_file() {
        return None;
    }
    if meta.len() > READ_LIMIT {
        return Some("Too long to look into here.".into());
    }
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Folders strictly between the home folder and the project, outermost first.
fn parents(project: &Path, home: &Path) -> Vec<PathBuf> {
    if !project.starts_with(home) {
        return Vec::new();
    }
    let mut dirs: Vec<_> = project
        .ancestors()
        .skip(1)
        .take_while(|d| *d != home)
        .map(Path::to_owned)
        .collect();
    dirs.reverse();
    dirs
}

fn parent_docs(project: &Path, home: &Path) -> Vec<String> {
    let roots = ProjectRoots::default();
    parents(project, home)
        .iter()
        .flat_map(|dir| {
            let label = format!("~/{}/", dir.strip_prefix(home).unwrap_or(dir).display());
            folder(NAMES.map(|n| read(dir, n, home, &roots)), &label)
        })
        .collect()
}

/// The files with something written by hand, outermost folder first.
async fn written(repo: &Path, login: &str, roots: &ProjectRoots) -> Vec<String> {
    let Ok(repo) = repo.canonicalize() else {
        return Vec::new();
    };
    if !roots.allows(&repo) {
        return Vec::new();
    }
    let mut files = Vec::new();
    if login == LOCAL
        && let Some(home) = std::env::var_os("HOME").and_then(|h| Path::new(&h).canonicalize().ok())
    {
        files = parent_docs(&repo, &home);
    }
    let mut found = NAMES.map(|name| read(&repo, name, &repo, roots));
    // Tracked, but not in the checkout just now.
    if found.iter().any(Option::is_none)
        && let Ok(base) = runner::base_revision(&repo, Path::new("")).await
    {
        for (slot, name) in found.iter_mut().zip(NAMES) {
            if slot.is_none() {
                *slot = runner::file_at(&repo, &base, name, READ_LIMIT as usize)
                    .await
                    .ok()
                    .flatten();
            }
        }
    }
    files.extend(folder(found, ""));
    files
}

/// The project's instruction files nobody has gone through yet.
pub(crate) async fn waiting(app: &App, project: Uuid, login: &str) -> sqlx::Result<Vec<String>> {
    let path = sqlx::query_scalar::<_, String>(
        "SELECT path FROM projects WHERE id=$1 AND instructions_sorted_at IS NULL",
    )
    .bind(project)
    .fetch_optional(&app.db)
    .await?;
    Ok(match path {
        Some(path) => written(path.as_ref(), login, &ProjectRoots::of(app, login).await?).await,
        None => Vec::new(),
    })
}

/// They were gone through, or an admin needs nothing from them.
pub(crate) async fn sorted(db: &PgPool, project: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE projects SET instructions_sorted_at=now() WHERE id=$1")
        .bind(project)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(agents: &str, claude: &str) -> Vec<String> {
        folder([Some(agents.into()), Some(claude.into())], "")
    }

    #[test]
    fn a_folder_names_what_a_person_wrote_and_never_a_v1_boot() {
        assert_eq!(pair("Use tabs.", "Use tabs."), ["AGENTS.md"]);
        for only in [
            "@AGENTS.md\n",
            "# Claude\n\n@./AGENTS.md",
            "[rules](AGENTS.md)",
        ] {
            assert_eq!(pair("Use tabs.", only), ["AGENTS.md"], "{only}");
        }
        assert_eq!(pair("Use tabs.", "@AGENTS.md\n\nRun the linter."), NAMES);
        let boot = format!("{V1_BOOT}\nYou are a v1 shell.");
        assert!(pair(&boot, &boot).is_empty() && pair(&boot, "@AGENTS.md").is_empty());
        assert_eq!(pair(&boot, "Run the linter."), ["CLAUDE.md"]);
    }

    #[test]
    fn links_stay_inside_and_parents_stop_below_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let project = home.join("work/app");
        std::fs::create_dir_all(&project).unwrap();
        for (path, text) in [
            ("AGENTS.md", "home"),
            ("work/CLAUDE.md", "work rule"),
            ("work/private", "private"),
        ] {
            std::fs::write(home.join(path), text).unwrap();
        }
        std::os::unix::fs::symlink("../private", project.join("AGENTS.md")).unwrap();
        assert!(read(&project, "AGENTS.md", &project, &ProjectRoots::default()).is_none());
        assert_eq!(parent_docs(&project, &home), ["~/work/CLAUDE.md"]);
        assert!(parents(Path::new("/srv/app"), &home).is_empty());
    }
}
