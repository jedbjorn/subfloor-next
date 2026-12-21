//! OpenCode 2 ACP questions. Only a form matching a live, top-level
//! question tool can receive operator input. Never answer a permission call.
use crate::{
    questions::{self, Choice, Field},
    runner::{Job, process::Interactive},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Forms<'a> {
    requests: HashSet<u64>,
    tools: HashSet<String>,
    offer: Option<(String, Option<Value>)>,
    waiting: Option<Waiting<'a>>,
    pub stopped: Option<String>,
}

struct Waiting<'a> {
    tool: String,
    id: u64,
    form: Form,
    reply: questions::Pending<'a>,
}

impl<'a> Forms<'a> {
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub async fn reply(&mut self) -> Result<questions::Reply> {
        self.waiting.as_mut().unwrap().reply.as_mut().await
    }

    pub async fn update(&mut self, job: &Job, frame: &Value, sid: &str) -> Result<()> {
        let params = &frame["params"];
        let update = &params["update"];
        if !questions::enabled(job)
            || frame["method"] != "session/update"
            || params["sessionId"] != sid
            || !params["parentToolCallId"].is_null()
            || !update["parentToolCallId"].is_null()
        {
            return Ok(());
        }
        let Some(tool) = update["toolCallId"].as_str() else {
            return Ok(());
        };
        // A question is first announced, then its actual input arrives
        // as a separate in-progress notification in this session.
        let question = params.as_object().is_some_and(|o| o.len() == 2)
            && update["title"] == "question"
            && update["kind"] == "other"
            && update["locations"].as_array().is_some_and(Vec::is_empty);
        match update["sessionUpdate"].as_str() {
            Some("tool_call") if update["name"] == "question" => {
                self.offer = None;
                if !tool.is_empty()
                    && questions::safe(tool, 128)
                    && tool.bytes().all(|b| b.is_ascii_graphic())
                    && self.tools.insert(tool.to_owned())
                    && question
                    && update.as_object().is_some_and(|o| o.len() == 8)
                    && update["status"] == "pending"
                    && update["rawInput"] == json!({})
                {
                    self.offer = Some((tool.to_owned(), None));
                }
                ensure!(self.tools.len() <= 64, "Too many OpenCode question calls");
            }
            Some("tool_call_update") => {
                if self.offer.as_ref().is_some_and(|(key, _)| key == tool) {
                    if question
                        && update["status"] == "in_progress"
                        && update.as_object().is_some_and(|o| o.len() == 7)
                    {
                        self.offer = Some((tool.to_owned(), Some(update["rawInput"].clone())));
                    } else {
                        self.offer = None;
                    }
                }
                if self.waiting.as_ref().is_some_and(|w| w.tool == tool)
                    && matches!(
                        update["status"].as_str(),
                        Some("completed" | "failed" | "cancelled")
                    )
                {
                    self.withdraw(job).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub async fn withdraw(&mut self, job: &Job) -> Result<()> {
        self.offer = None;
        if self.waiting.take().is_some() {
            questions::withdraw(job).await?;
        }
        Ok(())
    }

    pub async fn request(
        &mut self,
        cli: &mut Interactive,
        job: &'a Job,
        frame: &Value,
        sid: &str,
        steering: bool,
    ) -> Result<()> {
        let id = frame["id"].as_u64().context("Invalid OpenCode form ID")?;
        ensure!(
            self.waiting.as_ref().is_none_or(|q| q.id != id),
            "Ambiguous OpenCode form ID"
        );
        let params = &frame["params"];
        let fresh = self.requests.insert(id);
        ensure!(self.requests.len() <= 64, "Too many OpenCode forms");
        if questions::enabled(job)
            && fresh
            && self.waiting.is_none()
            && frame["jsonrpc"] == "2.0"
            && frame.as_object().is_some_and(|o| o.len() == 4)
            && params["sessionId"] == sid
            && self
                .offer
                .as_ref()
                .is_some_and(|(tool, _)| params["toolCallId"] == *tool)
            && let Some((tool, Some(input))) = self.offer.take()
            && let Some(form) = Form::parse(params, &input)
            && questions::valid(&form.fields)
        {
            if !steering
                && let Some(reply) =
                    questions::open(job, sid, &id.to_string(), form.fields.clone(), None).await?
            {
                self.waiting = Some(Waiting {
                    tool,
                    id,
                    form,
                    reply,
                });
                return Ok(());
            }
            // A redirected prompt has no steering acknowledgement until
            // session/prompt returns. It cannot also wait for an answer.
            self.stopped = Some(form.fields[0].question.clone());
        }
        respond(cli, id, None).await
    }

    pub async fn send(
        &mut self,
        cli: &mut Interactive,
        job: &Job,
        reply: questions::Reply,
    ) -> Result<()> {
        let waiting = self.waiting.take().unwrap();
        let content = match &reply.answers {
            Some(answers) => Some(
                waiting
                    .form
                    .content(answers)
                    .context("Invalid OpenCode answers")?,
            ),
            None => {
                self.stopped = Some(waiting.form.fields[0].question.clone());
                None
            }
        };
        respond(cli, waiting.id, content).await?;
        reply.sent(job).await
    }
}

async fn respond(cli: &mut Interactive, id: u64, content: Option<Value>) -> Result<()> {
    let result = match content {
        Some(content) => json!({"action":"accept","content":content}),
        None => json!({"action":"decline"}),
    };
    cli.send(&json!({"jsonrpc":"2.0","id":id,"result":result}))
        .await
}

struct Form {
    fields: Vec<Field>,
    values: Vec<Vec<String>>,
}

impl Form {
    fn parse(params: &Value, input: &Value) -> Option<Self> {
        let rows = input["questions"].as_array()?;
        let schema = &params["requestedSchema"];
        let properties = schema["properties"].as_object()?;
        if params.as_object()?.len() != 5
            || params["mode"] != "form"
            || params["message"] != "Questions"
            || input.as_object()?.len() != 1
            || !(1..=8).contains(&rows.len())
            || schema.as_object()?.len() != 3
            || schema["type"] != "object"
        {
            return None;
        }
        let mut fields = Vec::new();
        let mut values = Vec::new();
        let mut required = Vec::new();
        // OpenCode numbers the properties in question order. Never rely
        // on JSON object iteration or use a displayed title as a wire value.
        for (i, row) in rows.iter().enumerate() {
            let key = format!("q{i}");
            let prop = properties.get(&key)?;
            let header = row["header"].as_str()?;
            let question = row["question"].as_str()?;
            let options = row["options"].as_array()?;
            let multiple = row
                .get("multiple")
                .unwrap_or(&Value::Bool(false))
                .as_bool()?;
            if row.as_object()?.len() != 3 + usize::from(row.get("multiple").is_some())
                || prop["title"] != header
                || prop["description"] != question
                || options.len() > 20
            {
                return None;
            }
            let custom = if let Some(other) = properties.get(&format!("{key}_custom")) {
                let description = if multiple {
                    "Add your own answer"
                } else {
                    "Type your own answer"
                };
                if *other
                    != json!({"type":"string","title":format!("{header} (other)"),"description":description})
                {
                    return None;
                }
                true
            } else {
                required.push(key);
                false
            };
            let (choices, min, max) = choices(prop, multiple, options.len() + usize::from(custom))?;
            if choices.len() != options.len() {
                return None;
            }
            let mut labels = Vec::new();
            let mut constants = Vec::new();
            for (option, choice) in options.iter().zip(choices) {
                let value = choice["const"].as_str()?;
                if choice.as_object()?.len() != 3
                    || option.as_object()?.len() != 2
                    || choice["title"] != option["label"]
                    || choice["description"] != option["description"]
                    || value.trim().is_empty()
                    || !questions::safe(value, 256)
                    || constants.iter().any(|c| c == value)
                {
                    return None;
                }
                labels.push(Choice {
                    label: option["label"].as_str()?.to_owned(),
                    description: option["description"].as_str()?.to_owned(),
                });
                constants.push(value.to_owned());
            }
            fields.push(Field {
                header: header.to_owned(),
                question: question.to_owned(),
                options: labels,
                multiple,
                custom,
                min,
                max,
            });
            values.push(constants);
        }
        if properties.len() != fields.len() * 2 - required.len()
            || schema["required"] != json!(required)
        {
            return None;
        }
        Some(Self { fields, values })
    }

    fn content(&self, answers: &[questions::Answer]) -> Option<Value> {
        if self.fields.len() != answers.len() {
            return None;
        }
        let mut content = json!({});
        for (i, answer) in answers.iter().enumerate() {
            let key = format!("q{i}");
            if !answer.text.is_empty() {
                content[format!("{key}_custom")] = json!(answer.text);
            }
            if !answer.choices.is_empty() {
                let values = answer
                    .choices
                    .iter()
                    .map(|&idx| self.values[i].get(idx))
                    .collect::<Option<Vec<_>>>()?;
                content[key] = if self.fields[i].multiple {
                    json!(values)
                } else {
                    json!(values[0])
                };
            }
        }
        Some(content)
    }
}

fn choices(prop: &Value, multiple: bool, capacity: usize) -> Option<(&[Value], usize, usize)> {
    if !multiple {
        if prop["type"] != "string" || prop.as_object()?.len() != 4 {
            return None;
        }
        return Some((prop["oneOf"].as_array()?, 1, 1));
    }
    if prop["type"] != "array"
        || prop["items"].as_object()?.len() != 1
        || prop.as_object()?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "type" | "title" | "description" | "items" | "minItems" | "maxItems"
            )
        })
    {
        return None;
    }
    let bound = |name: &str, default| match prop.get(name) {
        None => Some(default),
        Some(n) => usize::try_from(n.as_u64()?).ok(),
    };
    Some((
        prop["items"]["anyOf"].as_array()?,
        bound("minItems", 1)?.max(1),
        bound("maxItems", capacity)?,
    ))
}
