//! The leak guard over built files: as they are, and what their archives hold.
use crate::{
    github::boundary::{Checker, Finding},
    runner::{process, release},
};
use anyhow::Result;
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Large files are read in pieces that overlap by more than any one value.
const PIECE: usize = 8 << 20;
const OVERLAP: usize = 64 << 10;

pub(super) async fn files(
    checker: Checker,
    repo: &Path,
    commit: &str,
    files: &Path,
) -> Result<Vec<Finding>> {
    let scratch = process::release_scratch()?;
    unpacked(checker, repo, commit, files, scratch.path()).await
}

/// The same, with the archives unpacked in a folder of the caller's.
pub(crate) async fn unpacked(
    checker: Checker,
    repo: &Path,
    commit: &str,
    files: &Path,
    scratch: &Path,
) -> Result<Vec<Finding>> {
    let mut cmd = release::unpack(files, scratch);
    let (status, _, errors) =
        process::execute(&mut cmd, &[], |p| process::capture(p, 16 << 10)).await?;
    anyhow::ensure!(status.success(), "unpack: {}", errors.display());
    let all = places(files, scratch);
    let checker = Arc::new(checker);
    let found = tokio::task::spawn_blocking(move || {
        // Large release assets can be checked independently. Restore file
        // order before recording findings.
        let workers = all.len().min(4);
        std::thread::scope(|scope| {
            let all = &all;
            let checker = &checker;
            let jobs: Vec<_> = (0..workers)
                .map(|start| {
                    scope.spawn(move || {
                        let mut files = Vec::new();
                        for n in (start..all.len()).step_by(workers) {
                            let (path, place) = &all[n];
                            let mut found = Vec::new();
                            read(checker, path, place, &mut found)?;
                            if !found.is_empty() {
                                files.push((n, found));
                            }
                        }
                        Ok::<_, std::io::Error>(files)
                    })
                })
                .collect();
            let mut found = Vec::new();
            for job in jobs {
                found.extend(job.join().expect("release file checks")?);
            }
            found.sort_unstable_by_key(|(n, _)| *n);
            Ok::<_, std::io::Error>(
                found
                    .into_iter()
                    .flat_map(|(_, found)| found)
                    .collect::<Vec<_>>(),
            )
        })
    })
    .await??;
    // What the project's own files say in public is not private.
    let mut public = HashSet::new();
    let mut private = HashSet::new();
    let mut out: Vec<Finding> = Vec::new();
    for (finding, value) in found {
        if let Some(value) = value {
            let said = value.strip_prefix("home/").unwrap_or(&value).to_owned();
            if !private.contains(&said) && !public.contains(&said) {
                match release::mentions(repo, commit, &said).await? {
                    true => public.insert(said.clone()),
                    false => private.insert(said.clone()),
                };
            }
            if public.contains(&said) {
                continue;
            }
        }
        // Once per place: a program can hold the same path a thousand times.
        if !out.iter().any(|f| {
            f.place == finding.place && f.digest == finding.digest && f.kind == finding.kind
        }) {
            out.push(finding);
        }
    }
    Ok(out)
}

/// Every file and what its archives held, each with its name for a person.
pub(crate) fn places(files: &Path, scratch: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for (root, strip) in [(files, 0), (scratch, 1)] {
        let mut all = Vec::new();
        walk(root, &mut all);
        for path in all {
            let shown = path.strip_prefix(root).unwrap_or(&path);
            // `1/app.tar.gz/bin/app`: which round it came from says nothing.
            let place: PathBuf = shown.components().skip(strip).collect();
            let place = place.to_string_lossy().into_owned();
            out.push((path, place));
        }
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&entry.path(), out),
            Ok(kind) if kind.is_file() => out.push(entry.path()),
            _ => {}
        }
    }
    out.sort();
}

type Found = Vec<(Finding, Option<String>)>;

fn read(checker: &Checker, path: &Path, place: &str, out: &mut Found) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let mut held: Vec<u8> = Vec::new();
    loop {
        let before = held.len();
        file.by_ref().take(PIECE as u64).read_to_end(&mut held)?;
        if held.len() == before {
            return Ok(());
        }
        out.extend(checker.built(place, &String::from_utf8_lossy(&held)));
        let keep = held.len().saturating_sub(OVERLAP);
        held.drain(..keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_across_two_pieces_is_found() {
        let checker = Checker::sample(&["correct-horse-battery"]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app");
        let mut data = vec![0u8; PIECE - 7];
        data.extend_from_slice(b"correct-horse-battery");
        data.extend_from_slice(&[0; 100]);
        std::fs::write(&path, data).unwrap();
        let mut found = Vec::new();
        read(&checker, &path, "app", &mut found).unwrap();
        assert!(!found.is_empty() && found.iter().all(|(f, _)| f.place == "app"));
    }
}
