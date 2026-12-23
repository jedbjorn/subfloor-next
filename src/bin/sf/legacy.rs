//! Bring a v1 export into a project: a preview, then the same command with
//! the preview's token. Prints counts and v1 numbers, never a record's text,
//! but for the titles of the flags the owner named to keep.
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
    /// Also propose again the decisions clear-v1-decisions removed
    #[arg(long)]
    decisions_again: bool,
}

#[derive(clap::Args)]
pub(super) struct Clear {
    project: Uuid,
    /// Remove what the preview showed, with the token it printed
    #[arg(long, value_name = "TOKEN")]
    confirm: Option<String>,
}

impl Clear {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let req = client
            .post(format!(
                "{base}/projects/{}/legacy/clear-decisions",
                self.project
            ))
            .timeout(Duration::from_secs(300))
            .json(&serde_json::json!({"confirm": self.confirm}));
        let report = request(req).await?.json::<Value>().await?;
        print!("{}", cleared(&report));
        if let Some(token) = report["token"].as_str() {
            println!("Nothing was removed. To remove exactly these, run the command again with");
            println!("  --confirm {token}");
        }
        Ok(())
    }
}

#[derive(clap::Args)]
pub(super) struct ClearFlags {
    project: Uuid,
    /// Flags to leave exactly as they are, by their number in Next, such as 12,34
    #[arg(long, value_name = "NUMBERS", value_delimiter = ',')]
    keep: Vec<i32>,
    /// Remove what the preview showed, with the token it printed and the same --keep
    #[arg(long, value_name = "TOKEN")]
    confirm: Option<String>,
}

impl ClearFlags {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let req = client
            .post(format!(
                "{base}/projects/{}/legacy/clear-flags",
                self.project
            ))
            .timeout(Duration::from_secs(300))
            .json(&serde_json::json!({"confirm": self.confirm, "keep": self.keep}));
        let report = request(req).await?.json::<Value>().await?;
        print!("{}", cleared_flags(&report));
        if let Some(token) = report["token"].as_str() {
            let keep: Vec<String> = self.keep.iter().map(i32::to_string).collect();
            let keep = match keep.is_empty() {
                true => String::new(),
                false => format!("--keep {} ", keep.join(",")),
            };
            println!("Nothing was removed. To remove exactly these, run the command again with");
            println!("  {keep}--confirm {token}");
        }
        Ok(())
    }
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
        let again = if self.decisions_again {
            "?decisions=again"
        } else {
            ""
        };
        let mut req = client
            .post(format!(
                "{base}/projects/{}/legacy/{step}{again}",
                self.project
            ))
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

fn cleared(report: &Value) -> String {
    let n = |key: &str| report[key].as_u64().unwrap_or_default() as usize;
    let preview = report["state"] == "preview";
    let mut out = String::new();
    let mut line = |text: String| out += &(text + "\n");
    let project = report["project"]["name"].as_str().unwrap_or_default();
    let total = n("proposed") + n("superseded");
    if total == 0 {
        line(format!(
            "{project}: no untouched decisions from v1 to remove."
        ));
    } else {
        line(format!(
            "{project}: {} from v1 {}, {} proposed and {} superseded.",
            plural(total, "untouched decision"),
            if preview { "would go" } else { "removed" },
            n("proposed"),
            n("superseded")
        ));
    }
    line(format!(
        "Kept: {} from v1 that someone accepted, retired, filed or referred to in Next, and {} made in Next.",
        n("kept"),
        n("own")
    ));
    if total == 0 {
        return out;
    }
    if n("linked") > 0 {
        line(format!(
            "Lost with them: the v1 feature link of {}. The features stay.",
            plural(n("linked"), "decision")
        ));
    }
    let documents: Vec<String> = report["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|source| format!("\"V1 decision #{source}\""))
        .collect();
    if !documents.is_empty() {
        line(format!(
            "Docs stay, also those with the full text of a long decision: {}. Retire them in Docs if they should go too.",
            documents.join(", ")
        ));
    }
    line(
        "There is no undo here. v1 still has them, and import-v1 --decisions-again proposes them again."
            .into(),
    );
    out
}

fn cleared_flags(report: &Value) -> String {
    let n = |key: &str| report[key].as_u64().unwrap_or_default() as usize;
    let list = |key: &str| report[key].as_array().into_iter().flatten();
    let mut out = String::new();
    let mut line = |text: String| out += &(text + "\n");
    let project = report["project"]["name"].as_str().unwrap_or_default();
    let total = n("open") + n("resolved");
    if total == 0 {
        line(format!("{project}: no flags from v1 to remove."));
    } else {
        line(format!(
            "{project}: {} from v1 {}, {} open and {} resolved. {} changed in Next.",
            plural(total, "flag"),
            if report["state"] == "preview" {
                "would go"
            } else {
                "removed"
            },
            n("open"),
            n("resolved"),
            match n("touched") {
                0 => "None was".into(),
                1 => "1 of them was".into(),
                n => format!("{n} of them were"),
            }
        ));
    }
    let named = list("keep").count();
    line(format!(
        "Kept: {} made in Next, and {named} you named{}",
        plural(n("own"), "flag"),
        if named == 0 { "." } else { ":" }
    ));
    for flag in list("keep") {
        line(format!(
            "  #{} · {} ({})",
            flag["number"],
            flag["title"].as_str().unwrap_or_default(),
            if flag["resolved"] == true {
                "resolved"
            } else {
                "open"
            }
        ));
    }
    if total == 0 {
        return out;
    }
    let active: Vec<String> = list("active")
        .map(|feature| format!("#{}", feature["number"]))
        .collect();
    if !active.is_empty() {
        line(format!(
            "At work on a feature with some of these: {}. That work goes on. It may still name them.",
            active.join(", ")
        ));
    }
    let documents: Vec<String> = list("documents")
        .map(|source| format!("\"V1 flag #{source}\""))
        .collect();
    if !documents.is_empty() {
        line(format!(
            "Docs stay, also those with the full text of a long flag: {}. Retire them in Docs if they should go too.",
            documents.join(", ")
        ));
    }
    line("There is no undo here. v1 still has them, and a newer export leaves them out.".into());
    out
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
        if n(&topup["removed"]) > 0 {
            line(format!(
                "{} removed in Next stay removed. Add --decisions-again to propose them again.",
                plural(n(&topup["removed"]), "decision")
            ));
        }
        if n(&topup["removed_flags"]) > 0 {
            line(format!(
                "{} removed in Next stay removed.",
                plural(n(&topup["removed_flags"]), "flag")
            ));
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
