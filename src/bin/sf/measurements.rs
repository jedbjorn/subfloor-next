//! Add many measurements to a project's features from one JSON file: the key
//! numbers of earlier work. Safe to run twice. No media goes with them.
use super::{Client, Context, Result, Uuid, Value, request};
use anyhow::{bail, ensure};
use serde_json::json;
use std::path::PathBuf;

/// The server takes up to 500 and 4 MiB at once.
const BATCH: usize = 200;

#[derive(clap::Args)]
pub(super) struct Command {
    project: Uuid,
    /// A JSON array. Each entry: feature (number), title, body (short
    /// Markdown), measured (YYYY-MM-DD), and if known spec (number), commit,
    /// machine, repeat and source
    file: PathBuf,
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let text = std::fs::read_to_string(&self.file)
            .with_context(|| format!("Could not read {}", self.file.display()))?;
        let entries: Vec<Value> =
            serde_json::from_str(&text).context("The file is not a JSON array of measurements")?;
        ensure!(!entries.is_empty(), "The file has no measurements.");
        let url = format!("{base}/projects/{}/measurements", self.project);
        let (mut added, mut there, mut refused) = (0, 0, 0);
        for (start, batch) in entries.chunks(BATCH).enumerate() {
            let reply = request(client.post(&url).json(&json!({ "measurements": batch })))
                .await?
                .json::<Value>()
                .await?;
            for (i, result) in reply["results"]
                .as_array()
                .context("The server sent no results")?
                .iter()
                .enumerate()
            {
                // Entries are counted from 1, as they stand in the file. A
                // refused one is not named further: it may hold a secret.
                let entry = start * BATCH + i + 1;
                let number = &result["number"];
                match result["status"].as_str() {
                    Some("added") => {
                        added += 1;
                        println!("{entry}: added as Measurement #{number}");
                    }
                    Some("there") => {
                        there += 1;
                        println!("{entry}: already there as Measurement #{number}");
                    }
                    _ => {
                        refused += 1;
                        let reason = result["reason"].as_str().unwrap_or("Refused.");
                        println!("{entry}: refused. {reason}");
                    }
                }
            }
        }
        println!("{added} added, {there} already there, {refused} refused.");
        if refused > 0 {
            bail!(
                "Fix the refused entries and run the file again; the others are not added twice."
            );
        }
        Ok(())
    }
}
