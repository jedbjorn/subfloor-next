//! `shared/` is a project's one untracked place, for files that are needed for
//! a little while. What a worktree has there and Git does not goes to the
//! project's own `shared/` before the worktree goes. Nothing there is ever
//! overwritten, and what the server brought goes 30 days later unless someone
//! changed it.
use crate::App;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::HashSet,
    ffi::CString,
    fs::{self, File, Metadata},
    io::ErrorKind,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

pub(super) const FOLDER: &str = "shared";

/// One file to bring: from the worktree, to a path in the project's checkout.
#[derive(Debug)]
pub(super) struct Item {
    from: PathBuf,
    to: PathBuf,
    size: i64,
    modified: i64,
}

#[derive(Default, Debug)]
pub(super) struct Bring {
    /// Everything in shared/ that Git does not have, brought now or before.
    pub names: Vec<String>,
    items: Vec<Item>,
    /// Folders to make, outermost first.
    folders: Vec<PathBuf>,
}

fn modified(meta: &Metadata) -> i64 {
    meta.mtime()
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.mtime_nsec())
}

/// Without following a link. None when nothing is there.
fn look(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Cannot read {}", path.display())),
    }
}

fn digest(path: &Path) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize().into())
}

/// `name.ext` with the chat in it: `name-1a2b3c4d.ext`, then `-2` and so on.
fn renamed(name: &Path, chat: &str, count: u32) -> PathBuf {
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let mut new = format!("{stem}-{chat}");
    if count > 1 {
        new += &format!("-{count}");
    }
    if let Some(ext) = name.extension() {
        new += &format!(".{}", ext.to_string_lossy());
    }
    new.into()
}

/// What to bring from `worktree` to `project`. `git` names the paths Git has.
pub(super) fn plan(
    worktree: &Path,
    project: &Path,
    chat: Uuid,
    git: &HashSet<String>,
) -> Result<Bring> {
    let chat = &chat.simple().to_string()[..8];
    let mut bring = Bring::default();
    let root = worktree.join(FOLDER);
    if !look(&root)?.is_some_and(|m| m.is_dir()) {
        return Ok(bring);
    }
    let mut found = Vec::new();
    let mut folders = vec![root];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                folders.push(path);
            } else if meta.is_file() {
                let name = path.strip_prefix(worktree)?.to_owned();
                if !name.to_str().is_some_and(|n| git.contains(n)) {
                    found.push((name, path, meta));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    // Two files of this chat never get the same new name.
    let mut taken = HashSet::new();
    for (name, from, meta) in found {
        if let Some(name) = name.to_str() {
            bring.names.push(name.to_owned());
        }
        let mut folder = PathBuf::new();
        let parts: Vec<_> = name
            .parent()
            .into_iter()
            .flat_map(Path::components)
            .collect();
        for part in parts {
            let Component::Normal(part) = part else {
                bail!("Unexpected path in shared/");
            };
            let wanted = folder.join(part);
            // A link or a file where the folder should be: another name.
            let mut spot = wanted.clone();
            let mut count = 0;
            while look(&project.join(&spot))?.is_some_and(|m| !m.is_dir()) {
                ensure!(
                    !folder.as_os_str().is_empty(),
                    "The project's shared folder is a link or a file"
                );
                count += 1;
                ensure!(count < 100, "No free name in shared/");
                spot = folder.join(renamed(Path::new(part), chat, count));
            }
            if look(&project.join(&spot))?.is_none() && !bring.folders.contains(&spot) {
                bring.folders.push(spot.clone());
            }
            folder = spot;
        }
        let own = Path::new(name.file_name().context("No file name")?);
        let mut to = folder.join(own);
        let mut count = 0;
        let mut sum = None;
        let place = loop {
            let there = look(&project.join(&to))?;
            match there {
                None if taken.insert(to.clone()) => break Some(to),
                Some(there) if there.is_file() && there.len() == meta.len() => {
                    let own = match sum {
                        Some(sum) => sum,
                        None => *sum.insert(digest(&from)?),
                    };
                    if digest(&project.join(&to))? == own {
                        break None;
                    }
                }
                _ => {}
            }
            count += 1;
            ensure!(count < 100, "No free name in shared/");
            to = folder.join(renamed(own, chat, count));
        };
        if let Some(to) = place {
            bring.items.push(Item {
                from,
                to,
                size: i64::try_from(meta.len())?,
                modified: modified(&meta),
            });
        }
    }
    Ok(bring)
}

fn rename_new(from: &Path, to: &Path) -> Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths are NUL-terminated and live through the call.
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if done != 0 {
        return Err(std::io::Error::last_os_error()).context("Cannot name the copy");
    }
    Ok(())
}

/// Copy, check, then give it its name. A file that appeared there meanwhile
/// stays, and the whole removal waits.
fn copy(project: &Path, bring: &Bring) -> Result<()> {
    for folder in &bring.folders {
        if let Err(e) = fs::create_dir(project.join(folder))
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e).context("Cannot make a folder in shared/");
        }
    }
    for item in &bring.items {
        let to = project.join(&item.to);
        let part = to.with_file_name(format!(".subfloor-{}", Uuid::new_v4().simple()));
        let made = (|| {
            fs::copy(&item.from, &part)?;
            let file = File::options().write(true).open(&part);
            // A read-only file is complete already; its time is set through a
            // descriptor that may only read.
            let file = file.or_else(|_| File::open(&part))?;
            file.set_modified(fs::symlink_metadata(&item.from)?.modified()?)?;
            file.sync_all()?;
            ensure!(
                digest(&part)? == digest(&item.from)?,
                "The copy differs from the file"
            );
            rename_new(&part, &to)
        })();
        if let Err(error) = made {
            let _ = fs::remove_file(&part);
            return Err(error.context(format!("Cannot bring {} over", item.to.display())));
        }
    }
    Ok(())
}

/// Bring them over. The record goes first: a copy that is cut off leaves a
/// line about nothing, never a file nobody knows of.
pub(super) async fn bring(db: &PgPool, project: Uuid, path: &Path, bring: Bring) -> Result<()> {
    let text = |path: &Path| path.to_str().map(str::to_owned);
    for folder in &bring.folders {
        sqlx::query(
            "INSERT INTO shared_files(project_id,path) VALUES ($1,$2) ON CONFLICT (project_id,path)
             DO UPDATE SET size=NULL,modified_ns=NULL,arrived_at=now()",
        )
        .bind(project)
        .bind(text(folder).context("A folder name is not UTF-8")?)
        .execute(db)
        .await?;
    }
    for item in &bring.items {
        sqlx::query(
            "INSERT INTO shared_files(project_id,path,size,modified_ns) VALUES ($1,$2,$3,$4)
             ON CONFLICT (project_id,path) DO UPDATE
             SET size=EXCLUDED.size,modified_ns=EXCLUDED.modified_ns,arrived_at=now()",
        )
        .bind(project)
        .bind(text(&item.to).context("A file name is not UTF-8")?)
        .bind(item.size)
        .bind(item.modified)
        .execute(db)
        .await?;
    }
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || copy(&path, &bring)).await?
}

/// Remove what was brought 30 days ago and is still as it came.
pub(super) async fn expire(app: &App) -> Result<()> {
    type Due = (Uuid, String, Option<i64>, Option<i64>, String);
    let due: Vec<Due> = sqlx::query_as(
        "SELECT s.project_id,s.path,s.size,s.modified_ns,p.path FROM shared_files s
         JOIN projects p ON p.id=s.project_id WHERE s.arrived_at<now()-interval '30 days'
         ORDER BY s.size IS NULL,length(s.path) DESC,s.path",
    )
    .fetch_all(&app.db)
    .await?;
    for (project, name, size, modified, root) in due {
        let entry = size.zip(modified);
        let (root, own) = (PathBuf::from(root), PathBuf::from(&name));
        let done = tokio::task::spawn_blocking(move || expired(&root, &own, entry)).await?;
        if done {
            sqlx::query("DELETE FROM shared_files WHERE project_id=$1 AND path=$2")
                .bind(project)
                .bind(&name)
                .execute(&app.db)
                .await?;
        }
    }
    Ok(())
}

/// Whether the record of it can go too.
fn expired(root: &Path, name: &Path, entry: Option<(i64, i64)>) -> bool {
    if !name.starts_with(FOLDER) || !root.is_dir() {
        return false;
    }
    // Never through a link on the way.
    let mut folder = root.to_owned();
    for part in name.parent().into_iter().flat_map(Path::components) {
        folder.push(part);
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            _ => return true,
        }
    }
    let path = root.join(name);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return true;
    };
    match entry {
        Some((size, time)) => {
            let same = meta.is_file() && meta.len() == size as u64 && modified(&meta) == time;
            !same || fs::remove_file(&path).is_ok()
        }
        // Someone else's things in it: look again another time.
        None => !meta.is_dir() || fs::remove_dir(&path).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn place() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (work, project) = (root.path().join("work"), root.path().join("project"));
        fs::create_dir_all(work.join("shared/deep")).unwrap();
        fs::create_dir(&project).unwrap();
        (root, work, project)
    }

    fn run(work: &Path, project: &Path, git: &[&str]) -> Result<Vec<String>> {
        let chat = Uuid::from_u128(0x1a2b3c4d << 96);
        let git = git.iter().map(|n| n.to_string()).collect();
        let bring = plan(work, project, chat, &git)?;
        copy(project, &bring)?;
        Ok(bring
            .items
            .iter()
            .map(|i| i.to.display().to_string())
            .collect())
    }

    #[test]
    fn files_go_to_the_same_path_and_never_over_another() {
        let (_root, work, project) = place();
        fs::write(work.join("shared/deep/a.txt"), "one").unwrap();
        fs::write(work.join("shared/read-only"), "r").unwrap();
        fs::set_permissions(
            work.join("shared/read-only"),
            fs::Permissions::from_mode(0o444),
        )
        .unwrap();
        fs::write(work.join("shared/known.md"), "in Git").unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 5000);
        File::options()
            .write(true)
            .open(work.join("shared/deep/a.txt"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let brought = run(&work, &project, &["shared/known.md"]).unwrap();
        assert_eq!(brought, ["shared/deep/a.txt", "shared/read-only"]);
        let there = project.join("shared/deep/a.txt");
        assert_eq!(fs::metadata(&there).unwrap().modified().unwrap(), old);
        assert!(!project.join("shared/known.md").exists());
        // The same again: nothing. Another content: a name of its own.
        assert!(
            run(&work, &project, &["shared/known.md"])
                .unwrap()
                .is_empty()
        );
        fs::write(&there, "two").unwrap();
        assert_eq!(
            run(&work, &project, &["shared/known.md"]).unwrap(),
            ["shared/deep/a-1a2b3c4d.txt"]
        );
        assert_eq!(fs::read_to_string(&there).unwrap(), "two");
        fs::write(project.join("shared/deep/a-1a2b3c4d.txt"), "six").unwrap();
        assert_eq!(
            run(&work, &project, &["shared/known.md"]).unwrap(),
            ["shared/deep/a-1a2b3c4d-2.txt"]
        );
    }

    #[test]
    fn links_are_followed_on_neither_side() {
        let (root, work, project) = place();
        let outside = root.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("private"), "no").unwrap();
        symlink(&outside, work.join("shared/away")).unwrap();
        symlink(outside.join("private"), work.join("shared/file")).unwrap();
        fs::write(work.join("shared/deep/a"), "one").unwrap();
        fs::create_dir(project.join("shared")).unwrap();
        symlink(&outside, project.join("shared/deep")).unwrap();
        assert_eq!(
            run(&work, &project, &[]).unwrap(),
            ["shared/deep-1a2b3c4d/a"]
        );
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        // shared/ itself a link: the worktree waits.
        fs::remove_dir_all(project.join("shared")).unwrap();
        symlink(&outside, project.join("shared")).unwrap();
        assert!(run(&work, &project, &[]).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    }

    #[test]
    fn only_what_is_still_as_it_came_expires() {
        let (_root, work, project) = place();
        fs::write(work.join("shared/deep/a"), "one").unwrap();
        fs::write(work.join("shared/b"), "two").unwrap();
        run(&work, &project, &[]).unwrap();
        let entry = |name: &str| {
            let meta = fs::metadata(project.join(name)).unwrap();
            Some((meta.len() as i64, modified(&meta)))
        };
        let (a, b) = (entry("shared/deep/a"), entry("shared/b"));
        fs::write(project.join("shared/b"), "2nd").unwrap();
        assert!(!expired(&project, Path::new("shared/deep"), None));
        assert!(expired(&project, Path::new("shared/deep/a"), a));
        assert!(expired(&project, Path::new("shared/b"), b));
        assert!(expired(&project, Path::new("shared/deep"), None));
        assert!(!expired(&project, Path::new("shared"), None));
        assert!(!project.join("shared/deep").exists() && project.join("shared/b").exists());
    }
}
