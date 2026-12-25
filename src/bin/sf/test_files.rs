//! A project's test files from this computer's disk, in bulk. Adding a folder
//! keeps its tree and sends only what is not there yet.
use super::{Client, Context, Result, Uuid, Value, json, request};
use anyhow::ensure;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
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
    Add { project: Uuid, path: PathBuf },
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
            Self::Add { project, path } => add(client, &url(project), &path).await,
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

async fn add(client: &Client, url: &str, path: &Path) -> Result<()> {
    ensure!(
        !path.is_symlink(),
        "{} is a link. Name the file or folder itself.",
        path.display()
    );
    let full = path
        .canonicalize()
        .with_context(|| format!("Cannot read {}", path.display()))?;
    let name = full
        .file_name()
        .and_then(|n| n.to_str())
        .context("Name a file or folder inside another folder.")?;
    let (found, left) = walk(&full, name.to_owned())?;
    for path in &left {
        println!("Left out, not a plain file: {}", path.display());
    }
    let listing = list(client, url).await?;
    let there: HashMap<&str, &str> = listing["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["path"].as_str()?, f["sha256"].as_str()?)))
        .collect();
    let (mut added, mut same, mut differ) = (0, 0, 0);
    for (from, name) in &found {
        match there.get(name.as_str()) {
            Some(sha256) if *sha256 == hash(from)? => same += 1,
            Some(_) => {
                println!("Not added, another file is there: {name}");
                differ += 1;
            }
            None => {
                let file = tokio::fs::File::open(from)
                    .await
                    .with_context(|| format!("Cannot read {}", from.display()))?;
                let size = file.metadata().await?.len();
                request(
                    client
                        .put(url)
                        .query(&[("path", name)])
                        .header(reqwest::header::CONTENT_LENGTH, size)
                        .timeout(LONG)
                        .body(reqwest::Body::from(file)),
                )
                .await
                .with_context(|| format!("{name} was not added"))?;
                added += 1;
            }
        }
    }
    println!("Added {added}, already there {same}.");
    ensure!(
        differ == 0,
        "Remove a file first to add another in its place."
    );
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
