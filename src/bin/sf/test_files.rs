//! A project's test files from this computer's disk, in bulk. Adding a folder
//! keeps its tree and sends only what is not there yet.
use super::{Client, Context, Result, Uuid, Value, json, request};
#[path = "../../test_files/walk.rs"]
mod walk;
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
    List {
        /// The project's ID, from `cli projects`
        #[arg(value_name = "PROJECT_ID")]
        project: Uuid,
    },
    /// Add a file or folder, keeping its tree. What is there already is skipped
    Add {
        /// The project's ID, from `cli projects`
        #[arg(value_name = "PROJECT_ID")]
        project: Uuid,
        path: PathBuf,
    },
    /// Save a test file or folder to this computer
    Get {
        /// The project's ID, from `cli projects`
        #[arg(value_name = "PROJECT_ID")]
        project: Uuid,
        name: String,
        #[arg(long, default_value = ".")]
        output: PathBuf,
    },
    /// Write the note of a test file or folder; an empty one removes it
    Note {
        /// The project's ID, from `cli projects`
        #[arg(value_name = "PROJECT_ID")]
        project: Uuid,
        name: String,
        text: String,
    },
    /// Remove a test file or folder for good (admins)
    Rm {
        /// The project's ID, from `cli projects`
        #[arg(value_name = "PROJECT_ID")]
        project: Uuid,
        name: String,
    },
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
        .context("Name a file or folder inside another folder, with a UTF-8 name.")?;
    let (found, mut left) = walk::walk(&full, name.to_owned(), |_| true);
    let listing = list(client, url).await?;
    let there: HashMap<&str, &str> = listing["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["path"].as_str()?, f["sha256"].as_str()?)))
        .collect();
    let (mut added, mut same) = (0, 0);
    for (from, name) in found {
        match put(client, url, &from, &name, there.get(name.as_str()).copied()).await {
            Ok(true) => added += 1,
            Ok(false) => same += 1,
            Err(e) => left.push((name, format!("{e:#}"))),
        }
    }
    println!("Added {added}, already there {same}.");
    for (name, why) in &left {
        println!("Not added: {name}: {why}");
    }
    ensure!(left.is_empty(), "Not added: {}.", left.len());
    Ok(())
}

/// Send one file, unless it is there already (false).
async fn put(
    client: &Client,
    url: &str,
    from: &Path,
    name: &str,
    there: Option<&str>,
) -> Result<bool> {
    if let Some(sha256) = there {
        ensure!(
            hash(from)? == sha256,
            "another file is there under this name; remove that one first"
        );
        return Ok(false);
    }
    let file = tokio::fs::File::open(from)
        .await
        .context("cannot be read")?;
    let size = file.metadata().await?.len();
    request(
        client
            .put(url)
            .query(&[("path", name)])
            .header(reqwest::header::CONTENT_LENGTH, size)
            .timeout(LONG)
            .body(reqwest::Body::from(file)),
    )
    .await?;
    Ok(true)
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
