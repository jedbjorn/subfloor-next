//! A project's test files from this computer's disk, in bulk. Adding a folder
//! keeps its tree and sends only what is not there yet.
use super::{Client, Context, Result, Uuid, Value, json, request};
use anyhow::{bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// A large file takes a while on any disk.
const LONG: Duration = Duration::from_secs(24 * 3600);

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// List a project's test files, sizes, notes and who added them
    List { project: Uuid },
    /// Add a file or folder, keeping its tree. What is there already is skipped
    Add {
        project: Uuid,
        path: PathBuf,
        /// The folder among the test files to put it in
        #[arg(long)]
        to: Option<String>,
        /// A note on the added file or folder
        #[arg(long)]
        note: Option<String>,
        /// Replace files that are there with other content (admins)
        #[arg(long)]
        replace: bool,
    },
    /// Save a test file or folder to this computer
    Get {
        project: Uuid,
        name: String,
        #[arg(long, default_value = ".")]
        output: PathBuf,
    },
    /// Write the note of a test file or folder; an empty one removes it
    Note {
        project: Uuid,
        name: String,
        text: String,
    },
    /// Remove a test file or folder for good (admins)
    Rm { project: Uuid, name: String },
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let url = |project: Uuid| format!("{base}/projects/{project}/test-files");
        match self {
            Self::List { project } => print(&list(client, &url(project)).await?),
            Self::Add {
                project,
                path,
                to,
                note,
                replace,
            } => add(client, &url(project), &path, to, note, replace).await,
            Self::Get {
                project,
                name,
                output,
            } => get(client, &url(project), &name, &output).await,
            Self::Note {
                project,
                name,
                text,
            } => {
                request(
                    client
                        .post(format!("{}/note", url(project)))
                        .json(&json!({"path":name,"note":text})),
                )
                .await?;
                Ok(())
            }
            Self::Rm { project, name } => {
                let response =
                    request(client.delete(url(project)).query(&[("path", &name)])).await?;
                print(&response.json().await?)
            }
        }
    }
}

fn print(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

async fn list(client: &Client, url: &str) -> Result<Value> {
    Ok(request(client.get(url)).await?.json().await?)
}

/// The files below `path` with their names among the test files, and what was
/// left out because it is no plain file.
fn walk(path: &Path, name: String) -> Result<(Vec<(PathBuf, String)>, Vec<PathBuf>)> {
    let (mut found, mut left) = (Vec::new(), Vec::new());
    let mut next = vec![(path.to_owned(), name)];
    while let Some((path, name)) = next.pop() {
        let meta = fs::symlink_metadata(&path)
            .with_context(|| format!("Cannot read {}", path.display()))?;
        if meta.is_dir() {
            for entry in
                fs::read_dir(&path).with_context(|| format!("Cannot read {}", path.display()))?
            {
                let entry = entry?;
                match entry.file_name().to_str() {
                    Some(part) => next.push((entry.path(), format!("{name}/{part}"))),
                    None => left.push(entry.path()),
                }
            }
        } else if meta.is_file() {
            found.push((path, name));
        } else {
            left.push(path);
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    Ok((found, left))
}

fn hash(path: &Path) -> Result<String> {
    let mut file =
        fs::File::open(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut part = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut part)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&part[..n]);
    }
}

async fn add(
    client: &Client,
    url: &str,
    path: &Path,
    to: Option<String>,
    note: Option<String>,
    replace: bool,
) -> Result<()> {
    let full = path
        .canonicalize()
        .with_context(|| format!("Cannot read {}", path.display()))?;
    ensure!(
        !path.is_symlink(),
        "{} is a link. Name the file or folder itself.",
        path.display()
    );
    let name = full
        .file_name()
        .and_then(|n| n.to_str())
        .context("Name a file or folder inside another folder.")?;
    let target = match to.as_deref().unwrap_or_default().trim_matches('/') {
        "" => name.to_owned(),
        folder => format!("{folder}/{name}"),
    };
    let (found, left) = walk(&full, target.clone())?;
    let mut planned = Vec::new();
    for (from, name) in &found {
        planned.push(json!({"path":name,"sha256":hash(from)?}));
    }
    let plan: Value = request(
        client
            .post(format!("{url}/plan"))
            .timeout(LONG)
            .json(&json!({"files":planned})),
    )
    .await?
    .json()
    .await?;
    let names = |key: &str| -> Vec<&str> {
        plan[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let (new, same, changed) = (names("add"), names("same"), names("changed"));
    let send: std::collections::HashSet<&str> = new
        .iter()
        .chain(changed.iter().filter(|_| replace))
        .copied()
        .collect();
    let mut sent = 0u64;
    for (from, name) in found.iter().filter(|f| send.contains(f.1.as_str())) {
        let file = tokio::fs::File::open(from)
            .await
            .with_context(|| format!("Cannot read {}", from.display()))?;
        let size = file.metadata().await?.len();
        request(
            client
                .put(url)
                .query(&[("path", name.as_str()), ("replace", &replace.to_string())])
                .header(reqwest::header::CONTENT_LENGTH, size)
                .timeout(LONG)
                .body(reqwest::Body::from(file)),
        )
        .await
        .with_context(|| format!("{name} was not added"))?;
        sent += size;
    }
    let there = !same.is_empty() || !send.is_empty();
    if let Some(note) = note.filter(|_| there) {
        request(
            client
                .post(format!("{url}/note"))
                .json(&json!({"path":target,"note":note})),
        )
        .await?;
    }
    let replaced = if replace { changed.len() } else { 0 };
    println!(
        "Added {}, replaced {replaced}, already there {} ({sent} bytes sent).",
        new.len(),
        same.len()
    );
    for path in &left {
        println!("Left out, not a plain file: {}", path.display());
    }
    for refused in plan["refused"].as_array().into_iter().flatten() {
        println!(
            "Refused: {} {}",
            refused["path"].as_str().unwrap_or_default(),
            refused["reason"].as_str().unwrap_or_default()
        );
    }
    let mut kept = 0;
    if !replace {
        for name in &changed {
            println!("Not replaced, it differs from the one there: {name}");
            kept += 1;
        }
    }
    let refused = plan["refused"].as_array().map_or(0, Vec::len);
    if refused + kept > 0 {
        bail!("Some files were not added.");
    }
    Ok(())
}

async fn get(client: &Client, url: &str, name: &str, output: &Path) -> Result<()> {
    let name = name.trim_end_matches('/');
    let listing = list(client, url).await?;
    let parent = name.rfind('/').map_or(0, |at| at + 1);
    let wanted: Vec<&str> = listing["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["path"].as_str())
        .filter(|path| {
            path.strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .collect();
    ensure!(!wanted.is_empty(), "No test file or folder named {name}.");
    for path in wanted {
        // The server's names stay inside the folder: never `..` or a root.
        ensure!(
            path.split('/').all(|p| !matches!(p, "" | "." | "..")),
            "Unexpected name from the server."
        );
        let to = output.join(&path[parent..]);
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&to)
            .with_context(|| format!("Cannot create {}", to.display()))?;
        let mut response = request(
            client
                .get(format!("{url}/content"))
                .query(&[("path", path)])
                .timeout(LONG),
        )
        .await?;
        while let Some(part) = response.chunk().await? {
            file.write_all(&part)?;
        }
        println!("{}", to.display());
    }
    Ok(())
}
