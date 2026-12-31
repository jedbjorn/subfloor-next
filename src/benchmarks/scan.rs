//! The files of a benchmarks folder, as the server and `sf` read it.
use std::{io::Read, path::Path, time::SystemTime};

/// The most one result holds, in bytes.
pub const LIMIT: usize = 16 * 1024;
/// The most files one folder is read for. `scan` finds one more to show it.
pub const FILES: usize = 500;

pub struct Found {
    /// Below the folder, with `/`.
    pub path: String,
    /// Up to one byte more than `LIMIT`, so a longer one shows.
    pub text: Vec<u8>,
    pub modified: Option<SystemTime>,
}

/// Every file but the folder's own README and hidden ones. Links are not
/// followed.
pub fn scan(folder: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    if std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        walk(folder, "", 0, &mut found);
    }
    found
}

fn walk(folder: &Path, below: &str, depth: usize, found: &mut Vec<Found>) {
    let Ok(list) = std::fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = list.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if found.len() > FILES || name.starts_with('.') || name.eq_ignore_ascii_case("README.md") {
            continue;
        }
        let path = format!("{below}{name}");
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth < 3 => {
                walk(&entry.path(), &format!("{path}/"), depth + 1, found);
            }
            Ok(kind) if kind.is_file() => {
                if let Some((text, modified)) = read(&entry.path()) {
                    found.push(Found {
                        path,
                        text,
                        modified,
                    });
                }
            }
            _ => {}
        }
    }
}

fn read(path: &Path) -> Option<(Vec<u8>, Option<SystemTime>)> {
    use std::os::unix::fs::OpenOptionsExt;
    // Never a link or a pipe put there since the folder was listed.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut text = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut text).ok()?;
    Some((text, meta.modified().ok()))
}
