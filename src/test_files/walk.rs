//! The files to add from a disk, for the server and for `sf test-files`.
//! Whatever is found and cannot be added is named with the reason.
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Each file with the name it gets, and each thing left out with why.
pub(crate) type Found = (Vec<(PathBuf, String)>, Vec<(String, String)>);

/// What is below `source`, which is called `name`. A folder `enter` refuses is
/// not listed.
pub(crate) fn walk(source: &Path, name: String, enter: impl Fn(&Path) -> bool) -> Found {
    let (mut found, mut left) = (Vec::new(), Vec::new());
    let unreadable = |e: std::io::Error| format!("cannot be read: {e}");
    let mut next = vec![(source.to_owned(), name)];
    while let Some((path, name)) = next.pop() {
        match fs::symlink_metadata(&path) {
            Err(e) => left.push((name, unreadable(e))),
            Ok(meta) if meta.is_dir() && !enter(&path) => {
                left.push((name, "cannot be read by you here".into()))
            }
            Ok(meta) if meta.is_dir() => match fs::read_dir(&path) {
                Err(e) => left.push((name, unreadable(e))),
                Ok(entries) => {
                    for entry in entries {
                        match entry.map(|entry| (entry.file_name().into_string(), entry.path())) {
                            Err(e) => left.push((name.clone(), unreadable(e))),
                            Ok((Ok(part), path)) => next.push((path, format!("{name}/{part}"))),
                            Ok((Err(part), _)) => left.push((
                                format!("{name}/{}", part.to_string_lossy()),
                                "its name is not valid UTF-8".into(),
                            )),
                        }
                    }
                }
            },
            Ok(meta) if meta.is_file() => found.push((path, name)),
            Ok(meta) if meta.is_symlink() => left.push((name, "is a link".into())),
            Ok(_) => left.push((name, "is not a plain file".into())),
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    left.sort();
    (found, left)
}
