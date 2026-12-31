//! Benchmarks measured before.
use super::{Client, Context, Result, Uuid, Value, request};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::{path::PathBuf, time::UNIX_EPOCH};

#[path = "../../benchmarks/scan.rs"]
mod scan;

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Read a folder laid out as feature-<number>/[spec-<number>/]<name>.md.
    /// Each file is dated by its modification time; an older one never
    /// replaces a newer one
    Import { project: Uuid, folder: PathBuf },
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        match self {
            Self::Import { project, folder } => {
                anyhow::ensure!(folder.is_dir(), "{} is not a folder", folder.display());
                let found = scan::scan(&folder);
                anyhow::ensure!(
                    found.len() <= scan::FILES,
                    "This folder holds more than {} files. Import its folders one at a time",
                    scan::FILES
                );
                for files in found.chunks(100) {
                    let files: Vec<Value> = files
                        .iter()
                        .map(|file| {
                            let modified = file
                                .modified
                                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                                .context("A file has no modification time")?;
                            Ok(json!({"path":file.path,"text":STANDARD.encode(&file.text),
                                "modified":modified.as_secs()}))
                        })
                        .collect::<Result<_>>()?;
                    let req = client
                        .post(format!("{base}/projects/{project}/benchmarks"))
                        .json(&json!({ "files": files }));
                    for result in request(req).await?.json::<Vec<Value>>().await? {
                        let path = result["path"].as_str().unwrap_or_default();
                        match result["result"].as_str() {
                            Some("added") => println!("added    {path}"),
                            Some("same") => println!("there    {path}"),
                            Some("older") => println!("older    {path}: a newer result is there"),
                            _ => println!(
                                "refused  {path}: {}",
                                result["why"].as_str().unwrap_or_default()
                            ),
                        }
                    }
                }
                println!("{} files", found.len());
            }
        }
        Ok(())
    }
}
