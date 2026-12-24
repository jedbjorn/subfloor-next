//! What agents ask you, and the commands that wait for you.
use super::{Client, RequestBuilder, Result, Uuid, Value, json, labels::single_line};
use anyhow::{Context, bail, ensure};
use serde::Deserialize;

#[derive(clap::Args)]
pub(super) struct Answer {
    /// The question's number from questions, such as Q57, or Q57.2 once it was rewritten
    question: String,
    /// The number of your choice
    #[arg(required_unless_present_any = ["comment", "you_decide", "defer"])]
    choice: Option<usize>,
    /// Your own words, with a choice or instead of one. Never enter secrets.
    #[arg(long, short = 'm')]
    comment: Option<String>,
    /// Let the agent take the choice it recommended
    #[arg(long, conflicts_with_all = ["choice", "defer"])]
    you_decide: bool,
    /// Put it off: a low-priority flag, and the agent goes on without that part
    #[arg(long, conflicts_with = "choice")]
    defer: bool,
}

// Never relay arbitrary error text, which could include private input.
async fn fetch(req: RequestBuilder) -> Result<Value> {
    let res = super::send(req).await.context("Check the local server.")?;
    match res.status().as_u16() {
        200 => Ok(res.json().await?),
        400 | 413 => bail!("Choose one of the listed answers, or write a shorter comment."),
        403 | 404 => bail!("Unavailable. Check the server and the ID."),
        409 => bail!("This is settled already, or it changed. Check the list."),
        _ => bail!("Unconfirmed. Check the chat before retrying."),
    }
}

#[derive(Deserialize)]
struct Question {
    id: Uuid,
    number: i64,
    version: i32,
    role: String,
    #[serde(default)]
    project_name: String,
    #[serde(default)]
    chat: String,
    question: String,
    options: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    label: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    recommended: bool,
}

#[derive(Deserialize)]
struct Held {
    id: Uuid,
    run_id: Uuid,
    project_name: String,
    role: String,
    title: String,
    fields: Vec<Command>,
}

#[derive(Deserialize)]
struct Command {
    question: String,
    options: Vec<Choice>,
}

/// Names from projects and chats on one line, without terminal controls.
fn place(parts: &[&str]) -> String {
    let parts: Vec<String> = parts
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(|p| single_line(p).to_string())
        .collect();
    parts.join(" · ")
}

impl Question {
    /// What the list calls it and `answer` takes: a rewritten question has a
    /// new name, so an answer never goes to a wording nobody saw.
    fn name(&self) -> String {
        match self.version {
            1 => format!("Q{}", self.number),
            n => format!("Q{}.{n}", self.number),
        }
    }

    fn show(&self) {
        let role = if self.role == "OPS" {
            "DevOps"
        } else {
            &self.role
        };
        println!(
            "{} · {}",
            self.name(),
            place(&[&self.project_name, role, &self.chat])
        );
        println!("  {}", single_line(&self.question));
        for (i, o) in self.options.iter().enumerate() {
            let mark = if o.recommended { " (recommended)" } else { "" };
            println!("  {}  {}{mark}", i + 1, place(&[&o.label, &o.description]));
        }
    }
}

async fn open(client: &Client, base: &str) -> Result<Value> {
    let mut result = fetch(client.get(format!("{base}/questions"))).await?;
    ensure!(
        result["questions"].is_array(),
        "Unexpected response. Check the server."
    );
    Ok(result["questions"].take())
}

pub(super) async fn list(client: &Client, base: &str, raw: bool) -> Result<()> {
    let questions = open(client, base).await?;
    let held = fetch(client.get(format!("{base}/held"))).await?;
    if raw {
        // Preserve the exact strings for JSON clients without writing terminal
        // controls or bidi overrides embedded in arbitrary project/chat names.
        use std::fmt::Write;
        let mut out = String::new();
        // One list of all that waits, as ever: a command has `fields`, a
        // question its `number`.
        let mut all = held.as_array().cloned().unwrap_or_default();
        all.extend(questions.as_array().cloned().unwrap_or_default());
        for unit in serde_json::to_string(&all)?.encode_utf16() {
            if (32..=126).contains(&unit) {
                out.push(unit as u8 as char);
            } else {
                write!(out, "\\u{unit:04x}")?;
            }
        }
        println!("{out}");
        return Ok(());
    }
    let questions = serde_json::from_value::<Vec<Question>>(questions)?;
    let held = serde_json::from_value::<Vec<Held>>(held)?;
    if questions.is_empty() && held.is_empty() {
        println!("Nothing waits for you.");
    }
    for h in &held {
        println!("{}", place(&[&h.project_name, &h.role, &h.title]));
        for command in &h.fields {
            println!("  {}", single_line(&command.question));
            // The third choice allows this command for good.
            let always = if command.options.len() > 2 {
                " [--always]"
            } else {
                ""
            };
            println!("  allow {} {}{always}", h.run_id, h.id);
            println!("  deny {} {}", h.run_id, h.id);
        }
    }
    for q in &questions {
        q.show();
    }
    if let Some(first) = questions.first() {
        println!(
            "\nanswer {} 1 --comment \"…\", or --you-decide, or --defer. Keep secrets out.",
            first.name()
        );
    }
    Ok(())
}

/// What `answer` sends for one question.
fn body(answer: &Answer, id: Uuid, version: i32, choices: usize) -> Result<Value> {
    let comment = answer.comment.clone().unwrap_or_default();
    Ok(if answer.defer {
        json!({"id":Uuid::new_v4(),"defer":[{"id":id,"version":version,"comment":comment}]})
    } else if answer.you_decide {
        json!({"id":Uuid::new_v4(),"answers":[{"id":id,"version":version,"agent":true,"comment":comment}]})
    } else {
        let choice = answer
            .choice
            .map(|n| {
                (1..=choices)
                    .contains(&n)
                    .then(|| n - 1)
                    .with_context(|| match choices {
                        0 => "This question has no choices. Use --comment.".to_owned(),
                        n => format!("Choose 1 to {n}."),
                    })
            })
            .transpose()?;
        json!({"id":Uuid::new_v4(),"answers":[{"id":id,"version":version,"choice":choice,"comment":comment}]})
    })
}

impl Answer {
    pub(super) async fn submit(self, client: &Client, base: &str) -> Result<()> {
        let name = self.question.trim_start_matches(['Q', 'q']);
        let (number, version) = name.split_once('.').unwrap_or((name, "1"));
        let (number, version) = number
            .parse::<i64>()
            .ok()
            .zip(version.parse::<i32>().ok())
            .context("Name a question from the list, such as Q57.")?;
        let questions = serde_json::from_value::<Vec<Question>>(open(client, base).await?)?;
        let question = questions
            .iter()
            .find(|q| q.number == number)
            .context("This question is not open. Check the list.")?;
        ensure!(
            question.version == version,
            "This question changed. It is {} now: check the list.",
            question.name()
        );
        let body = body(&self, question.id, version, question.options.len())?;
        // The same submission again changes nothing.
        let url = format!("{base}/questions/submit");
        let mut receipt = fetch(client.post(&url).json(&body)).await;
        if receipt.is_err() {
            receipt = fetch(client.post(&url).json(&body)).await;
        }
        let receipt = receipt?;
        let settled = &receipt["questions"][0];
        println!(
            "{}",
            match (
                settled["status"].as_str(),
                settled["flag"]["number"].as_i64()
            ) {
                (Some("deferred"), Some(flag)) => format!("Put off as flag #{flag}."),
                (Some("deferred"), None) => "Put off.".into(),
                (Some("answered"), _) => "Sent.".into(),
                _ => bail!("Unconfirmed. Check the chat."),
            }
        );
        Ok(())
    }
}

/// Settle a command that waits (`src/held.rs`): its choices are Allow, Deny
/// and, where offered, Always allow.
pub(super) async fn decide(
    client: &Client,
    base: &str,
    run: Uuid,
    id: Uuid,
    way: &str,
) -> Result<()> {
    let choice = match way {
        "allow" => 0,
        "deny" => 1,
        _ => 2,
    };
    let body = json!({"id":Uuid::new_v4(),"answers":[{"choices":[choice],"text":""}]});
    let receipt = fetch(
        client
            .post(format!("{base}/runs/{run}/held/{id}"))
            .json(&body),
    )
    .await?;
    ensure!(
        receipt["id"] == id.to_string() && receipt["status"].is_string(),
        "Unconfirmed. Check the chat."
    );
    println!("{}", if way == "deny" { "Denied." } else { "Allowed." });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_a_choice_words_or_neither() {
        let make = |choice, comment: Option<&str>, you_decide, defer| Answer {
            question: "Q1".into(),
            choice,
            comment: comment.map(Into::into),
            you_decide,
            defer,
        };
        let id = Uuid::new_v4();
        let sent = body(&make(Some(2), Some("Soon"), false, false), id, 2, 3).unwrap();
        assert_eq!(
            sent["answers"][0],
            json!({"id":id,"version":2,"choice":1,"comment":"Soon"})
        );
        assert!(body(&make(Some(4), None, false, false), id, 1, 3).is_err());
        assert!(body(&make(Some(0), None, false, false), id, 1, 3).is_err());
        let sent = body(&make(None, None, true, false), id, 1, 3).unwrap();
        assert_eq!(sent["answers"][0]["agent"], true);
        let sent = body(&make(None, None, false, true), id, 1, 3).unwrap();
        assert_eq!(sent["defer"][0]["id"], json!(id));
    }
}
