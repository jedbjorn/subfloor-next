//! Reply to one exact native question. Retries work after it leaves the list.
use super::{
    Client, RequestBuilder, Result, Uuid, Value, json, labels::single_line, reference_label,
};
use anyhow::{Context, bail, ensure};
use serde::Deserialize;
use std::io::{BufRead, IsTerminal, Read};

#[derive(clap::Args)]
pub(super) struct Answer {
    /// Run UUID from questions
    run: Uuid,
    /// Question UUID from the same entry
    question: Uuid,
    /// One reply per field, in order. Use choice numbers (1 or 1,3) or - for
    /// one line from stdin. Combine as 1,- when multiple answers are allowed.
    /// Never enter secrets. Replies grant no permissions.
    #[arg(value_name = "REPLY", required_unless_present = "skip", num_args = 1..=8)]
    replies: Vec<String>,
    /// Decline all fields in this request
    #[arg(long, conflicts_with = "replies")]
    skip: bool,
    /// Repeat this UUID only with the same replies or skip
    #[arg(long)]
    request_id: Option<Uuid>,
}

// Never relay arbitrary error text, which could include private input.
async fn fetch(req: RequestBuilder) -> Result<Value> {
    let res = super::send(req).await.context("Check the local server.")?;
    match res.status().as_u16() {
        200 => Ok(res.json().await?),
        400 | 413 => bail!("Answer every field in order using its allowed choices or custom text."),
        403 | 404 => bail!("Question unavailable. Check the server and both IDs."),
        409 => bail!("This question expired, closed or already received a reply. Check the chat."),
        _ => bail!("Question request unconfirmed. Check the chat before retrying."),
    }
}

#[derive(Deserialize)]
struct Batch {
    id: Uuid,
    run_id: Uuid,
    server_ms: u64,
    expires_ms: u64,
    project_name: String,
    title: String,
    role: String,
    provider: String,
    stage: Option<String>,
    round: Option<u64>,
    kind: String,
    #[serde(default)]
    work_ref: Value,
    #[serde(default)]
    feature_ref: Value,
    #[serde(default)]
    unit_ref: Value,
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    header: String,
    question: String,
    options: Vec<Choice>,
    min: usize,
    max: usize,
    custom: bool,
}

#[derive(Deserialize)]
struct Choice {
    label: String,
    description: String,
}

impl Batch {
    fn show(&self) {
        let seconds = self
            .expires_ms
            .saturating_sub(self.server_ms)
            .div_ceil(1000);
        println!(
            "{} · {} ({}) · {}s left",
            single_line(&self.project_name),
            single_line(&self.role),
            single_line(&self.provider),
            seconds
        );
        println!("  Chat · {}", single_line(&self.title));
        let kind = if self.kind == "sprint" {
            "Sprint"
        } else {
            "Quick fix"
        };
        for (item, label) in [
            (&self.work_ref, kind),
            (&self.feature_ref, "Feature"),
            (&self.unit_ref, "DEV unit"),
        ] {
            if let Some(line) = reference_label(item, label) {
                println!("  {line}");
            }
        }
        if let (Some(stage), Some(round)) = (&self.stage, self.round) {
            println!("  Round {round} · {}", single_line(stage));
        }
        for (index, field) in self.fields.iter().enumerate() {
            let header = optional_label(&field.header, "", " · ");
            let mut how = if field.options.is_empty() {
                "- for text".to_owned()
            } else if field.min == field.max {
                format!("choose {}", field.min)
            } else {
                format!("choose {}–{}", field.min, field.max)
            };
            if field.custom && !field.options.is_empty() {
                how.push_str(", - for text");
            }
            println!(
                "  {}. {header}{} ({how})",
                index + 1,
                single_line(&field.question)
            );
            for (i, option) in field.options.iter().enumerate() {
                let description = optional_label(&option.description, " · ", "");
                println!(
                    "     {}  {}{description}",
                    i + 1,
                    single_line(&option.label)
                );
            }
        }
        println!("  answer {} {} REPLY...", self.run_id, self.id);
    }
}

fn optional_label(raw: &str, before: &str, after: &str) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        format!("{before}{}{after}", single_line(raw))
    }
}

pub(super) async fn list(client: &Client, base: &str, raw: bool) -> Result<()> {
    let result = fetch(client.get(format!("{base}/questions"))).await?;
    ensure!(result.is_array(), "Unexpected response. Check the server.");
    if raw {
        // Preserve the exact strings for JSON clients without writing terminal
        // controls or bidi overrides embedded in arbitrary project/chat names.
        use std::fmt::Write;
        let mut out = String::new();
        for unit in serde_json::to_string(&result)?.encode_utf16() {
            if (32..=126).contains(&unit) {
                out.push(unit as u8 as char);
            } else {
                write!(out, "\\u{unit:04x}")?;
            }
        }
        println!("{out}");
        return Ok(());
    }
    let batches = serde_json::from_value::<Vec<Batch>>(result)?;
    if batches.is_empty() {
        println!("No live questions.");
        return Ok(());
    }
    for batch in batches {
        batch.show();
    }
    println!(
        "Give one reply per question. Join choices with commas or use --skip for the whole request."
    );
    println!("Keep secrets out of chat. Replies grant no permissions.");
    Ok(())
}

fn replies(args: &[String], mut input: impl BufRead, interactive: bool) -> Result<Vec<Value>> {
    let mut answers = Vec::new();
    let mut total = 0;
    for (i, arg) in args.iter().enumerate() {
        let mut choices = Vec::new();
        let mut custom = false;
        for value in arg.split(',') {
            if value == "-" && !custom {
                custom = true;
            } else {
                let number = value.parse::<usize>().ok().filter(|n| (1..=20).contains(n));
                let index = number.context("Use choice numbers starting at 1 or - for text.")? - 1;
                ensure!(!choices.contains(&index), "Choose each option only once.");
                choices.push(index);
            }
        }
        let mut text = String::new();
        if custom {
            if interactive {
                eprint!("Field {} · Type one line without secrets > ", i + 1);
            }
            input.by_ref().take(4099).read_line(&mut text)?;
            if text.ends_with('\n') {
                text.pop();
                if text.ends_with('\r') {
                    text.pop();
                }
            }
            total += text.len();
            ensure!(
                !text.trim().is_empty() && !text.contains(char::is_control) && text.len() <= 4096,
                "Field {} requires one plain line of up to 4096 bytes on stdin.",
                i + 1
            );
            ensure!(
                total <= 16384,
                "Keep custom replies within 16384 bytes total."
            );
        }
        answers.push(json!({"choices":choices,"text":text}));
    }
    Ok(answers)
}

impl Answer {
    pub(super) async fn submit(self, client: &Client, base: &str) -> Result<()> {
        let key = self.request_id.unwrap_or_else(Uuid::new_v4);
        let body = if self.skip {
            json!({"id":key,"skip":true})
        } else {
            let input = std::io::stdin();
            let answers = replies(&self.replies, input.lock(), input.is_terminal())?;
            json!({"id":key,"answers":answers})
        };
        let url = format!("{base}/runs/{}/questions/{}", self.run, self.question);
        eprintln!("If the reply is lost, repeat the same input with --request-id {key}");
        let receipt = fetch(client.post(url).json(&body)).await?;
        let status = &receipt["status"];
        ensure!(
            receipt["id"] == self.question.to_string()
                && matches!(
                    status.as_str(),
                    Some("submitted" | "sent" | "skipped" | "interrupted" | "expired")
                ),
            "Unconfirmed reply. Check the chat."
        );
        println!("{}", json!({"id":self.question,"status":status}));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_one_line_per_custom_reply_in_field_order() {
        let fields = ["-", "3,1", "2,-"].map(String::from);
        let answers = replies(&fields, "June\r\nNext year".as_bytes(), false).unwrap();
        assert_eq!(
            json!(answers),
            json!([
                {"choices":[],"text":"June"},
                {"choices":[2,0],"text":""},
                {"choices":[1],"text":"Next year"}
            ])
        );
        assert!(replies(&fields, "June\n".as_bytes(), false).is_err());
    }

    #[test]
    fn bound_custom_text_in_utf8_bytes() {
        let fields = ["-"; 5].map(String::from);
        let input = format!("{}x\r\n", "水".repeat(1365)).repeat(5);
        assert!(replies(&fields[..4], input.as_bytes(), false).is_ok());
        assert!(replies(&fields, input.as_bytes(), false).is_err());
        assert!(replies(&fields[..1], "水".repeat(1366).as_bytes(), false).is_err());
    }
}
