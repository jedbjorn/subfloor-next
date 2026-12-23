//! Bring a v1 export into a project: a preview, then the same command with
//! the preview's token. Prints counts and v1 numbers, never a record's text.
use super::{Client, Context, Result, Uuid, Value, request};
use anyhow::ensure;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

#[derive(clap::Args)]
pub(super) struct Command {
    project: Uuid,
    /// The JSON file scripts/subfloor-v1-export wrote
    file: PathBuf,
    /// Import what the preview showed, with the token it printed
    #[arg(long, value_name = "TOKEN")]
    confirm: Option<String>,
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let size = std::fs::metadata(&self.file)
            .context("Couldn't read the export file")?
            .len();
        ensure!(size <= 16 * 1024 * 1024, "The export file exceeds 16 MiB.");
        let bytes = std::fs::read(&self.file).context("Couldn't read the export file")?;
        let step = if self.confirm.is_some() {
            "import"
        } else {
            "preview"
        };
        let mut req = client
            .post(format!("{base}/projects/{}/legacy/{step}", self.project))
            .header("content-type", "application/json")
            .timeout(Duration::from_secs(300))
            .body(bytes);
        if let Some(token) = &self.confirm {
            req = req.header("x-legacy-preview", token);
        }
        let report = request(req).await?.json::<Value>().await?;
        print!("{}", describe(&report));
        if let Some(token) = report["token"].as_str() {
            println!("Nothing was saved. To import exactly this, run the command again with");
            println!("  --confirm {token}");
        }
        Ok(())
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn describe(report: &Value) -> String {
    let mut out = String::new();
    let mut line = |text: String| out += &(text + "\n");
    let n = |value: &Value| value.as_u64().unwrap_or_default() as usize;
    let items = || report["items"].as_array().into_iter().flatten();
    let kind = |item: &Value| item["kind"].as_str().unwrap_or_default().to_owned();
    let preview = report["state"] == "preview";
    let topup = &report["topup"];
    if topup.is_object() {
        line(format!(
            "{}: {} new, {} updated, {} kept as they are in Next, {} unchanged.",
            if preview {
                "Preview of newer v1 records"
            } else {
                "Newer v1 records are in"
            },
            topup["new"],
            topup["updated"],
            topup["kept"],
            topup["unchanged"]
        ));
        for (outcome, label) in [
            ("new", "New"),
            ("updated", "Updated"),
            ("kept", "Changed in both, kept"),
        ] {
            let mut found = BTreeMap::<String, Vec<String>>::new();
            for item in items().filter(|i| i["outcome"] == outcome) {
                found
                    .entry(kind(item))
                    .or_default()
                    .push(format!("#{}", item["source_id"]));
            }
            for (kind, mut numbers) in found {
                let count = plural(numbers.len(), &kind);
                let more = numbers.len().saturating_sub(20);
                numbers.truncate(20);
                let more = if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                };
                line(format!(
                    "  {label}: {count} (v1 {}{more})",
                    numbers.join(", ")
                ));
            }
        }
        if n(&topup["missing"]) > 0 {
            line(format!(
                "{} imported earlier, not in this file. Nothing is removed.",
                plural(n(&topup["missing"]), "record")
            ));
        }
    } else {
        let counts = &report["counts"];
        line(
            if preview {
                "Preview of the v1 import:"
            } else {
                "Imported from v1:"
            }
            .into(),
        );
        for (key, word) in [
            ("streams", "stream"),
            ("features", "feature"),
            ("documents", "document"),
            ("decisions", "decision"),
            ("flags", "flag"),
            ("tasks", "task"),
            ("skills", "skill"),
        ] {
            line(format!("  {}", plural(n(&counts[key]), word)));
        }
        if n(&counts["changed"]) > 0 {
            line(format!(
                "{} changed to fit Next, with no text lost.",
                plural(n(&counts["changed"]), "record")
            ));
        }
    }
    line("Decisions arrive as proposals and skills switched off.".into());
    let left = report["flagged_skills"].as_array().map_or(0, Vec::len);
    if left > 0 {
        line(format!(
            "{} left out: the secret check flagged the text. Fix it in v1 and export again.",
            plural(left, "skill")
        ));
    }
    let flagged = report["flagged"].as_array().cloned().unwrap_or_default();
    if !flagged.is_empty() {
        line(format!(
            "The secret check flagged {}. Values are not shown.",
            plural(flagged.len(), "place")
        ));
        for place in flagged.iter().take(12).filter_map(Value::as_str) {
            line(format!("  {place}"));
        }
        if flagged.len() > 12 {
            line(format!("  and {} more", flagged.len() - 12));
        }
    }
    if !preview {
        line(
            if report["can_undo"] == true {
                "Undo removes the whole import, until anything else changes."
            } else {
                "Undo is no longer available: the project changed after the import."
            }
            .into(),
        );
    }
    out
}
