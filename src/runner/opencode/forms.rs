//! OpenCode 2 ACP questions. Only a form bound to the live, top-level
//! question tool call of this session can receive operator input. Never
//! answer a permission call.
//!
//! OpenCode validates the model's question input before it sends
//! elicitation/create, and real models add their own keys such as `type` or
//! `value`. Read only the keys Subfloor needs, mostly from OpenCode's own
//! requestedSchema. Ignore additional keys unless their name asks for
//! protected input or, in the schema, they constrain a value in a way this
//! form cannot honour.
use crate::{
    questions::{self, Choice, Field},
    runner::{Job, process::Interactive},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Shown instead of a bound question that Subfloor refuses to display.
pub(super) const UNSUPPORTED: &str =
    "OpenCode asked something Subfloor cannot show. Tell it how to go on in chat.";

#[derive(Default)]
pub(super) struct Forms<'a> {
    requests: HashSet<u64>,
    tools: HashSet<String>,
    offer: Option<(String, Option<Value>)>,
    waiting: Option<Waiting<'a>>,
    /// The operator declined or skipped, or a redirected prompt could not
    /// wait. The turn is ending and operator input no longer applies.
    pub stopped: Option<String>,
    /// A question the operator did not get to: the host's receipt, sent as
    /// the next prompt once OpenCode has ended this one.
    pub missed: Option<String>,
    /// A question was refused as unsupported. OpenCode usually ends the turn,
    /// but if it does not, corrections must still reach it.
    unsupported: bool,
}

struct Waiting<'a> {
    tool: String,
    id: u64,
    form: Form,
    reply: questions::Pending<'a>,
}

/// What an elicitation/create request means for this turn.
enum Bound {
    /// Not the pending question of this session. Decline without a record.
    Unrelated,
    /// The pending question, in a form that is unsafe or not understood.
    Unsupported,
    Form(String, Form),
}

fn terminal(status: Option<&str>) -> bool {
    matches!(status, Some("completed" | "failed" | "cancelled"))
}

impl<'a> Forms<'a> {
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// Whether an operator correction may interrupt the running prompt.
    pub fn steerable(&self) -> bool {
        self.waiting.is_none() && self.stopped.is_none() && self.missed.is_none()
    }

    /// Record that a question was declined as unsupported. This does not
    /// stop operator steering. Only the turn's end decides the outcome.
    fn refuse(&mut self) {
        self.unsupported = true;
    }

    /// The recorded reason this turn stops at a question, if any.
    pub fn stop(&mut self) -> Option<String> {
        let refused = std::mem::take(&mut self.unsupported);
        self.stopped
            .take()
            .or_else(|| refused.then(|| UNSUPPORTED.to_owned()))
    }

    pub async fn reply(&mut self) -> Result<questions::Reply> {
        self.waiting.as_mut().unwrap().reply.as_mut().await
    }

    pub async fn update(&mut self, job: &Job, frame: &Value, sid: &str) -> Result<()> {
        if questions::enabled(job) && self.observe(frame, sid)? {
            self.withdraw(job).await?;
        }
        Ok(())
    }

    /// Track the question call announced in this session. Returns true when
    /// the call that is waiting for the operator has ended.
    fn observe(&mut self, frame: &Value, sid: &str) -> Result<bool> {
        let params = &frame["params"];
        let update = &params["update"];
        if frame["method"] != "session/update"
            || params["sessionId"] != sid
            || !params["parentToolCallId"].is_null()
            || !update["parentToolCallId"].is_null()
        {
            return Ok(false);
        }
        let Some(tool) = update["toolCallId"].as_str() else {
            return Ok(false);
        };
        let status = update["status"].as_str();
        match update["sessionUpdate"].as_str() {
            // A question is first announced, usually with an empty input.
            // Its actual input arrives in a later update for the same call.
            Some("tool_call") if update["name"] == "question" => {
                self.offer = None;
                if !tool.is_empty()
                    && questions::safe(tool, 128)
                    && tool.bytes().all(|b| b.is_ascii_graphic())
                    && self.tools.insert(tool.to_owned())
                    && !terminal(status)
                {
                    self.offer = Some((tool.to_owned(), input(update)));
                }
                ensure!(self.tools.len() <= 1000, "Too many OpenCode question calls");
            }
            Some("tool_call_update") => {
                if self.offer.as_ref().is_some_and(|(key, _)| key == tool) {
                    if terminal(status) {
                        self.offer = None;
                    } else if let Some(input) = input(update) {
                        self.offer = Some((tool.to_owned(), Some(input)));
                    }
                }
                return Ok(
                    self.waiting.as_ref().is_some_and(|w| w.tool == tool) && terminal(status)
                );
            }
            _ => {}
        }
        Ok(false)
    }

    pub async fn withdraw(&mut self, job: &Job) -> Result<()> {
        self.offer = None;
        if self.waiting.take().is_some() {
            questions::withdraw(job).await?;
        }
        Ok(())
    }

    /// Bind an elicitation/create request to the pending question call.
    fn bind(&mut self, frame: &Value, sid: &str) -> Result<(u64, Bound)> {
        let id = frame["id"].as_u64().context("Invalid OpenCode form ID")?;
        ensure!(
            self.waiting.as_ref().is_none_or(|q| q.id != id),
            "Ambiguous OpenCode form ID"
        );
        let params = &frame["params"];
        let fresh = self.requests.insert(id);
        ensure!(self.requests.len() <= 1000, "Too many OpenCode forms");
        if !fresh
            || self.waiting.is_some()
            || frame["jsonrpc"] != "2.0"
            || params["sessionId"] != sid
            || !self
                .offer
                .as_ref()
                .is_some_and(|(tool, _)| params["toolCallId"] == *tool)
        {
            return Ok((id, Bound::Unrelated));
        }
        let (tool, input) = self.offer.take().unwrap();
        Ok((
            id,
            match Form::parse(params, input.as_ref()) {
                Some(form) if questions::valid(&form.fields) => Bound::Form(tool, form),
                _ => Bound::Unsupported,
            },
        ))
    }

    pub async fn request(
        &mut self,
        cli: &mut Interactive,
        job: &'a Job,
        frame: &Value,
        sid: &str,
        steering: bool,
    ) -> Result<()> {
        let (id, bound) = self.bind(frame, sid)?;
        match bound {
            Bound::Form(tool, form) if questions::enabled(job) => {
                if !steering
                    && let Some(reply) =
                        questions::open(job, sid, &id.to_string(), form.fields.clone(), None)
                            .await?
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
            // OpenCode 2.6.3 ends the turn on decline. Record a fixed,
            // actionable stop rather than a generic provider failure.
            Bound::Unsupported if questions::enabled(job) => self.refuse(),
            _ => {}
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
            None if reply.missed().is_some() => {
                self.missed = reply.missed();
                None
            }
            None => {
                self.stopped = Some(waiting.form.fields[0].question.clone());
                None
            }
        };
        respond(cli, waiting.id, content).await?;
        reply.sent(job).await
    }
}

/// The tool input, once it carries questions.
fn input(update: &Value) -> Option<Value> {
    update["rawInput"]["questions"]
        .is_array()
        .then(|| update["rawInput"].clone())
}

async fn respond(cli: &mut Interactive, id: u64, content: Option<Value>) -> Result<()> {
    let result = match content {
        Some(content) => json!({"action":"accept","content":content}),
        None => json!({"action":"decline"}),
    };
    cli.send(&json!({"jsonrpc":"2.0","id":id,"result":result}))
        .await
}

/// JSON Schema keywords that restrict or reinterpret a value. The form, a
/// property or a choice that carries one Subfloor does not read cannot be
/// shown faithfully. A `type` is checked separately: it must be "string".
const RULES: &[&str] = &[
    "$dynamicRef",
    "$recursiveRef",
    "$ref",
    "additionalItems",
    "additionalProperties",
    "allOf",
    "anyOf",
    "const",
    "contains",
    "contentEncoding",
    "contentMediaType",
    "dependencies",
    "dependentRequired",
    "dependentSchemas",
    "else",
    "enum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "format",
    "if",
    "items",
    "maxContains",
    "maxItems",
    "maxLength",
    "maxProperties",
    "maximum",
    "minContains",
    "minItems",
    "minLength",
    "minProperties",
    "minimum",
    "multipleOf",
    "not",
    "oneOf",
    "pattern",
    "patternProperties",
    "prefixItems",
    "propertyNames",
    "properties",
    "required",
    "then",
    "unevaluatedItems",
    "unevaluatedProperties",
    "uniqueItems",
    "writeOnly",
];

/// Field names that turn a form into something other than a question.
const PROTECTED: &[&str] = &[
    "approval",
    "apikey",
    "credential",
    "password",
    "permission",
    "secret",
    "token",
];

/// Accept keys beyond those read unless the name asks for protected input
/// or, in OpenCode's schema, the key is a value rule.
fn extras(object: &Value, read: &[&str], schema: bool) -> bool {
    object.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            let name = k.to_lowercase().replace(['_', '-'], "");
            read.contains(&k.as_str())
                || (questions::safe(k, 64)
                    && !PROTECTED.iter().any(|p| name.contains(p))
                    && !(schema && RULES.contains(&k.as_str())))
        })
    })
}

/// A key that is absent or holds the expected text.
fn agrees(value: Option<&Value>, expected: &str) -> bool {
    value.is_none_or(|v| *v == expected)
}

struct Form {
    fields: Vec<Field>,
    values: Vec<Vec<String>>,
}

impl Form {
    fn parse(params: &Value, input: Option<&Value>) -> Option<Self> {
        let schema = &params["requestedSchema"];
        let properties = schema["properties"].as_object()?;
        if params["mode"] != "form"
            || !params
                .get("message")
                .is_none_or(|m| m.as_str().is_some_and(|m| questions::safe(m, 1024)))
            || !extras(
                params,
                &[
                    "sessionId",
                    "toolCallId",
                    "mode",
                    "message",
                    "requestedSchema",
                ],
                false,
            )
            || schema["type"] != "object"
            || !extras(
                schema,
                &["type", "properties", "required", "additionalProperties"],
                true,
            )
        {
            return None;
        }
        // OpenCode numbers the properties in question order. Never rely
        // on JSON object iteration or use a displayed title as a wire value.
        let count = (0..=8)
            .take_while(|i| properties.contains_key(&format!("q{i}")))
            .count();
        if !(1..=8).contains(&count)
            || properties
                .keys()
                .any(|k| !(0..count).any(|i| *k == format!("q{i}") || *k == format!("q{i}_custom")))
        {
            return None;
        }
        // The input is only a consistency check. OpenCode built the schema
        // from it, so whatever both carry must agree.
        let rows = match input {
            Some(input) => Some(
                input["questions"]
                    .as_array()
                    .filter(|rows| rows.len() == count)?,
            ),
            None => None,
        };
        let mut fields = Vec::new();
        let mut values = Vec::new();
        for i in 0..count {
            let key = format!("q{i}");
            let prop = &properties[&key];
            let header = prop["title"].as_str()?;
            let question = prop["description"].as_str()?;
            let multiple = match prop["type"].as_str()? {
                "string" => false,
                "array" => true,
                _ => return None,
            };
            let custom = match properties.get(&format!("{key}_custom")) {
                Some(other) => {
                    if other["type"] != "string"
                        || !other.get("title").is_none_or(Value::is_string)
                        || !other.get("description").is_none_or(Value::is_string)
                        || !extras(other, &["type", "title", "description"], true)
                    {
                        return None;
                    }
                    true
                }
                None => false,
            };
            let (choices, min, max) = choices(prop, multiple)?;
            if choices.len() > 20 {
                return None;
            }
            let max = max.unwrap_or(choices.len() + usize::from(custom));
            let mut labels = Vec::new();
            let mut constants = Vec::new();
            for choice in choices {
                let value = choice["const"].as_str()?;
                let label = choice["title"].as_str()?;
                let description = match choice.get("description") {
                    Some(d) => d.as_str()?,
                    None => "",
                };
                if !extras(choice, &["const", "title", "description", "type"], true)
                    || !agrees(choice.get("type"), "string")
                    || value.trim().is_empty()
                    || !questions::safe(value, 256)
                    || constants.iter().any(|c| c == value)
                {
                    return None;
                }
                labels.push(Choice {
                    label: label.to_owned(),
                    description: description.to_owned(),
                });
                constants.push(value.to_owned());
            }
            let field = Field {
                header: header.to_owned(),
                question: question.to_owned(),
                options: labels,
                multiple,
                custom,
                min,
                max,
                command: None,
            };
            if rows.is_some_and(|rows| !consistent(&rows[i], &field)) {
                return None;
            }
            fields.push(field);
            values.push(constants);
        }
        // Every required key must be one Subfloor always sends. A question
        // with a typed alternative may be answered with text alone.
        let required = schema
            .get("required")
            .map_or(Some(&[][..]), |r| r.as_array().map(Vec::as_slice))?;
        if !required
            .iter()
            .all(|r| (0..count).any(|i| *r == format!("q{i}") && !fields[i].custom))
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

/// The model's question row agrees with what OpenCode put in the schema.
fn consistent(row: &Value, field: &Field) -> bool {
    let options = row.get("options").map(|o| o.as_array());
    extras(row, &["header", "question", "options", "multiple"], false)
        && agrees(row.get("header"), &field.header)
        && agrees(row.get("question"), &field.question)
        && row
            .get("multiple")
            .is_none_or(|m| m.as_bool() == Some(field.multiple))
        && options.is_none_or(|o| {
            o.is_some_and(|o| {
                o.len() == field.options.len()
                    && o.iter().zip(&field.options).all(|(option, choice)| {
                        extras(option, &["label", "description"], false)
                            && option["label"] == choice.label.as_str()
                            && agrees(option.get("description"), &choice.description)
                    })
            })
        })
}

/// The choices and bounds of one question. A missing maximum means every
/// choice, plus a typed alternative where offered.
fn choices(prop: &Value, multiple: bool) -> Option<(&[Value], usize, Option<usize>)> {
    if !multiple {
        if !extras(prop, &["type", "title", "description", "oneOf"], true) {
            return None;
        }
        return Some((prop["oneOf"].as_array()?, 1, Some(1)));
    }
    let items = &prop["items"];
    if !extras(
        prop,
        &[
            "type",
            "title",
            "description",
            "items",
            "minItems",
            "maxItems",
        ],
        true,
    ) || !extras(items, &["anyOf", "type"], true)
        || !agrees(items.get("type"), "string")
    {
        return None;
    }
    let bound = |name: &str| match prop.get(name) {
        None => Some(None),
        Some(n) => usize::try_from(n.as_u64()?).ok().map(Some),
    };
    Some((
        items["anyOf"].as_array()?,
        bound("minItems")?.unwrap_or(1).max(1),
        bound("maxItems")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verbatim OpenCode 2.6.3 frames from a real gpt-oss:20b question.
    /// Shaped like a real token.
    fn secret() -> String {
        format!("ghp_{}", "a1B2".repeat(9))
    }

    fn recorded() -> Value {
        serde_json::from_str(include_str!("fixtures/question.json")).unwrap()
    }

    const SID: &str = "ses_d68661377ffe78ZiWcjrA4ETkr";

    fn answer(choices: Vec<usize>, text: &str) -> questions::Answer {
        questions::Answer {
            choices,
            text: text.into(),
        }
    }

    /// Feed the announcement and input, then bind the elicitation.
    fn replay(r: &Value) -> (Forms<'static>, Bound) {
        let mut forms = Forms::default();
        for name in ["tool_call", "in_progress"] {
            assert!(!forms.observe(&r[name], SID).unwrap());
        }
        let (id, bound) = forms.bind(&r["elicitation"], SID).unwrap();
        assert_eq!(id, 0);
        (forms, bound)
    }

    fn props_with(r: &mut Value, change: impl FnOnce(&mut Value)) {
        change(&mut r["elicitation"]["params"]["requestedSchema"]["properties"]);
    }

    fn top_with(r: &mut Value, change: impl FnOnce(&mut Value)) {
        change(&mut r["elicitation"]["params"]["requestedSchema"]);
    }

    /// The recorded question, offered as a multi-select with three choices.
    fn multi_select() -> Value {
        let mut r = recorded();
        let row = &mut r["in_progress"]["params"]["update"]["rawInput"]["questions"][0];
        row["multiple"] = json!(true);
        row["options"]
            .as_array_mut()
            .unwrap()
            .push(json!({"label":"green","description":"green","value":"green"}));
        let props = &mut r["elicitation"]["params"]["requestedSchema"]["properties"];
        let mut choices = props["q0"]["oneOf"].as_array().unwrap().clone();
        choices.push(json!({"const":"green","title":"green","description":"green"}));
        props["q0"] = json!({"type":"array","title":"Color Preference",
            "description":"Which color do you prefer?","items":{"anyOf":choices},"default":[]});
        props["q0_custom"]["description"] = json!("Add your own answer");
        r
    }

    fn form_of(r: &Value) -> Form {
        match replay(r).1 {
            Bound::Form(tool, form) => {
                assert_eq!(tool, r["tool_call"]["params"]["update"]["toolCallId"]);
                form
            }
            Bound::Unsupported => panic!("unsupported"),
            Bound::Unrelated => panic!("unrelated"),
        }
    }

    fn refused(r: &Value) -> bool {
        matches!(replay(r).1, Bound::Unsupported)
    }

    fn unrelated(r: &Value) -> bool {
        matches!(replay(r).1, Bound::Unrelated)
    }

    #[test]
    fn real_single_select_with_model_keys_maps_answers_to_schema_values() {
        let r = recorded();
        let row = &r["in_progress"]["params"]["update"]["rawInput"]["questions"][0];
        assert_eq!(row["type"], "single_select");
        assert_eq!(row["options"][0]["value"], "red");
        let form = form_of(&r);
        let field = &form.fields[0];
        assert!(questions::valid(&form.fields));
        assert_eq!(
            (field.header.as_str(), field.question.as_str()),
            ("Color Preference", "Which color do you prefer?")
        );
        assert_eq!(field.options.len(), 2);
        assert_eq!(field.options[1].label, "blue");
        assert!(field.custom && !field.multiple && field.min == 1 && field.max == 1);
        assert_eq!(
            form.content(&[answer(vec![1], "")]).unwrap(),
            json!({"q0":"blue"})
        );
        assert_eq!(
            form.content(&[answer(vec![], "green")]).unwrap(),
            json!({"q0_custom":"green"})
        );
        assert!(form.content(&[answer(vec![2], "")]).is_none());
        assert!(form.content(&[]).is_none());
    }

    #[test]
    fn schema_values_are_sent_not_labels() {
        let mut r = recorded();
        let choices =
            &mut r["elicitation"]["params"]["requestedSchema"]["properties"]["q0"]["oneOf"];
        choices[0]["const"] = json!("color-0");
        choices[1]["const"] = json!("color-1");
        assert_eq!(
            form_of(&r).content(&[answer(vec![0], "")]).unwrap(),
            json!({"q0":"color-0"})
        );
    }

    #[test]
    fn multi_select_returns_values_in_the_order_chosen() {
        let mut r = recorded();
        let row = &mut r["in_progress"]["params"]["update"]["rawInput"]["questions"][0];
        row["multiple"] = json!(true);
        row["options"]
            .as_array_mut()
            .unwrap()
            .push(json!({"label":"green","description":"green","value":"green"}));
        let props = &mut r["elicitation"]["params"]["requestedSchema"]["properties"];
        let mut choices = props["q0"]["oneOf"].as_array().unwrap().clone();
        choices.push(json!({"const":"green","title":"green","description":"green"}));
        props["q0"] = json!({"type":"array","title":"Color Preference",
            "description":"Which color do you prefer?","items":{"anyOf":choices},"default":[]});
        props["q0_custom"]["description"] = json!("Add your own answer");
        let form = form_of(&r);
        let field = &form.fields[0];
        assert!(field.multiple && field.custom && field.min == 1 && field.max == 4);
        assert_eq!(
            form.content(&[answer(vec![2, 0], "teal")]).unwrap(),
            json!({"q0":["green","red"],"q0_custom":"teal"})
        );
        props_with(&mut r, |p| {
            p["q0"]["minItems"] = json!(2);
            p["q0"]["maxItems"] = json!(2);
        });
        let field = &form_of(&r).fields[0];
        assert_eq!((field.min, field.max), (2, 2));
    }

    #[test]
    fn custom_only_and_required_questions() {
        let mut r = recorded();
        props_with(&mut r, |p| p["q0"]["oneOf"] = json!([]));
        r["in_progress"]["params"]["update"]["rawInput"]["questions"][0]["options"] = json!([]);
        let form = form_of(&r);
        assert!(form.fields[0].options.is_empty() && form.fields[0].custom);
        assert_eq!(
            form.content(&[answer(vec![], "Include a subtotal")])
                .unwrap(),
            json!({"q0_custom":"Include a subtotal"})
        );
        // Without a typed alternative OpenCode requires the choice.
        let mut r = recorded();
        props_with(&mut r, |p| {
            p.as_object_mut().unwrap().remove("q0_custom");
        });
        r["elicitation"]["params"]["requestedSchema"]["required"] = json!(["q0"]);
        assert!(!form_of(&r).fields[0].custom);
        // A required key Subfloor may not send cannot be satisfied.
        let mut r = recorded();
        r["elicitation"]["params"]["requestedSchema"]["required"] = json!(["q0"]);
        assert!(refused(&r));
        r["elicitation"]["params"]["requestedSchema"]["required"] = json!(["q0_custom"]);
        assert!(refused(&r));
    }

    #[test]
    fn unknown_meta_keys_do_not_break_questions() {
        let mut r = recorded();
        for name in ["tool_call", "in_progress", "elicitation"] {
            r[name]["_meta"] = json!({"opencode/trace":"x"});
            r[name]["params"]["_meta"] = json!({"opencode/trace":"x"});
        }
        for name in ["tool_call", "in_progress"] {
            r[name]["params"]["update"]["_meta"] = json!({"opencode/trace":"x"});
        }
        // A pending call that already carries its input is also accepted.
        r["tool_call"]["params"]["update"]["rawInput"] =
            r["in_progress"]["params"]["update"]["rawInput"].clone();
        let schema = &mut r["elicitation"]["params"]["requestedSchema"];
        schema["$schema"] = json!("https://json-schema.org/draft/2020-12/schema");
        schema["properties"]["q0"]["default"] = json!("red");
        schema["properties"]["q0"]["oneOf"][0]["_meta"] = json!({});
        assert_eq!(
            form_of(&r).content(&[answer(vec![0], "")]).unwrap(),
            json!({"q0":"red"})
        );
        // Without any recorded input the schema alone is enough.
        let mut r = recorded();
        r["in_progress"]["params"]["update"]["rawInput"] = json!({});
        assert_eq!(form_of(&r).fields[0].options[0].label, "red");
    }

    #[test]
    fn unrelated_requests_are_declined_without_a_record() {
        let mut r = recorded();
        r["elicitation"]["params"]["toolCallId"] = json!("call_other");
        assert!(unrelated(&r));
        let mut r = recorded();
        r["elicitation"]["params"]["sessionId"] = json!("ses_other");
        assert!(unrelated(&r));
        // An announcement from another session or a child call is ignored.
        let mut r = recorded();
        r["tool_call"]["params"]["sessionId"] = json!("ses_other");
        assert!(unrelated(&r));
        let mut r = recorded();
        r["tool_call"]["params"]["update"]["parentToolCallId"] = json!("call_parent");
        assert!(unrelated(&r));
        // Never answer a question that was never asked or already ended.
        let r = recorded();
        let mut forms = Forms::default();
        assert!(matches!(
            forms.bind(&r["elicitation"], SID).unwrap().1,
            Bound::Unrelated
        ));
        let mut forms = Forms::default();
        forms.observe(&r["tool_call"], SID).unwrap();
        forms.observe(&r["dismissed"], SID).unwrap();
        assert!(matches!(
            forms.bind(&r["elicitation"], SID).unwrap().1,
            Bound::Unrelated
        ));
        // One form per announced call and per request ID.
        let (mut forms, bound) = replay(&r);
        assert!(matches!(bound, Bound::Form(..)));
        let mut again = r["elicitation"].clone();
        again["id"] = json!(1);
        assert!(matches!(
            forms.bind(&again, SID).unwrap().1,
            Bound::Unrelated
        ));
        forms.observe(&r["tool_call"], SID).unwrap();
        assert!(matches!(
            forms.bind(&again, SID).unwrap().1,
            Bound::Unrelated
        ));
        let mut fresh = r["tool_call"].clone();
        fresh["params"]["update"]["toolCallId"] = json!("call_next");
        forms.observe(&fresh, SID).unwrap();
        let mut repeated = r["elicitation"].clone();
        repeated["params"]["toolCallId"] = json!("call_next");
        assert!(matches!(
            forms.bind(&repeated, SID).unwrap().1,
            Bound::Unrelated
        ));
        // A permission call or another tool is never offered.
        let mut r = recorded();
        r["tool_call"]["params"]["update"]["name"] = json!("bash");
        assert!(unrelated(&r));
    }

    #[test]
    fn only_one_question_waits_at_a_time() {
        let r = recorded();
        let (mut forms, bound) = replay(&r);
        let Bound::Form(tool, form) = bound else {
            panic!("unsupported")
        };
        forms.waiting = Some(Waiting {
            tool,
            id: 0,
            form,
            reply: Box::pin(std::future::pending()),
        });
        assert!(forms.bind(&r["elicitation"], SID).is_err());
        let mut next = r["tool_call"].clone();
        next["params"]["update"]["toolCallId"] = json!("call_next");
        forms.observe(&next, SID).unwrap();
        let mut second = r["elicitation"].clone();
        second["id"] = json!(1);
        second["params"]["toolCallId"] = json!("call_next");
        assert!(matches!(
            forms.bind(&second, SID).unwrap().1,
            Bound::Unrelated
        ));
        // Its terminal update withdraws the waiting question.
        assert!(forms.observe(&r["dismissed"], SID).unwrap());
    }

    #[test]
    fn unsupported_form_leaves_steering_open_and_stops_only_when_asked() {
        let mut forms = Forms::default();
        assert!(forms.steerable());
        // A refused question, and the turn keeps going: a correction still works.
        forms.refuse();
        assert!(forms.steerable() && !forms.waiting());
        // When the turn ends cancelled, the fixed note is the outcome, once.
        assert_eq!(forms.stop().as_deref(), Some(UNSUPPORTED));
        assert_eq!(forms.stop(), None);
        // An operator decision or a redirect that cannot wait does end steering.
        forms.stopped = Some("Which color?".into());
        assert!(!forms.steerable());
        forms.refuse();
        assert_eq!(forms.stop().as_deref(), Some("Which color?"));
        assert!(forms.steerable() && forms.stop().is_none());
    }

    #[test]
    fn hostile_or_unknown_forms_are_refused() {
        type Change = Box<dyn Fn(&mut Value)>;
        let schema: Vec<Change> = vec![
            Box::new(|r| r["elicitation"]["params"]["mode"] = json!("url")),
            Box::new(|r| r["elicitation"]["params"]["approval"] = json!(true)),
            Box::new(|r| {
                props_with(r, |p| {
                    p["q0"]["description"] = json!(format!("Use {}?", secret()))
                })
            }),
            Box::new(|r| props_with(r, |p| p["q0"]["title"] = json!(secret()))),
            Box::new(|r| props_with(r, |p| p["q0"]["oneOf"][1]["const"] = json!("red"))),
            Box::new(|r| props_with(r, |p| p["q0"]["oneOf"][1]["title"] = json!("RED"))),
            Box::new(|r| props_with(r, |p| p["q0"]["secret"] = json!(true))),
            Box::new(|r| props_with(r, |p| p["q0"]["format"] = json!("password"))),
            Box::new(|r| props_with(r, |p| p["q0"]["enum"] = json!(["red"]))),
            Box::new(|r| props_with(r, |p| p["q0_custom"]["writeOnly"] = json!(true))),
            Box::new(|r| props_with(r, |p| p["q0"]["type"] = json!("number"))),
            Box::new(|r| props_with(r, |p| p["note"] = json!({"type":"string"}))),
            Box::new(|r| props_with(r, |p| p["q1_custom"] = json!({"type":"string"}))),
            Box::new(|r| {
                let options: Vec<Value> = (0..21)
                    .map(|i| json!({"const":format!("c{i}"),"title":format!("Choice {i}")}))
                    .collect();
                props_with(r, |p| p["q0"]["oneOf"] = json!(options));
            }),
            Box::new(|r| {
                props_with(r, |p| {
                    for i in 1..9 {
                        p[format!("q{i}")] = p["q0"].clone();
                        p[format!("q{i}")]["description"] = json!(format!("Question {i}?"));
                    }
                })
            }),
            // The form as a whole, and the keywords beyond the ones read.
            Box::new(|r| top_with(r, |t| t["allOf"] = json!([{"required":["q0"]}]))),
            Box::new(|r| top_with(r, |t| t["if"] = json!({"required":["q0"]}))),
            Box::new(|r| top_with(r, |t| t["dependentRequired"] = json!({"q0":["q0_custom"]}))),
            Box::new(|r| top_with(r, |t| t["minProperties"] = json!(2))),
            Box::new(|r| top_with(r, |t| t["unevaluatedProperties"] = json!(false))),
            Box::new(|r| top_with(r, |t| t["$ref"] = json!("#/$defs/form"))),
            Box::new(|r| props_with(r, |p| p["q0"]["oneOf"][0]["type"] = json!("number"))),
            Box::new(|r| {
                props_with(r, |p| {
                    p["q0"]["oneOf"][0]["type"] = json!(["string", "null"])
                })
            }),
            Box::new(|r| props_with(r, |p| p["q0"]["uniqueItems"] = json!(true))),
            Box::new(|r| props_with(r, |p| p["q0"]["additionalProperties"] = json!(false))),
            Box::new(|r| props_with(r, |p| p["q0"]["dependentSchemas"] = json!({}))),
            Box::new(|r| props_with(r, |p| p["q0"]["unevaluatedProperties"] = json!(false))),
            Box::new(|r| props_with(r, |p| p["q0"]["$dynamicRef"] = json!("#x"))),
            Box::new(|r| props_with(r, |p| p["q0"]["minContains"] = json!(1))),
            Box::new(|r| props_with(r, |p| p["q0"]["oneOf"][0]["maxContains"] = json!(1))),
            Box::new(|r| props_with(r, |p| p["q0"]["maxItems"] = json!(1))),
            // Two identical questions are an ambiguous mapping.
            Box::new(|r| {
                props_with(r, |p| {
                    p["q1"] = p["q0"].clone();
                    p["q1_custom"] = p["q0_custom"].clone();
                })
            }),
        ];
        // A multi-select whose choices or items carry keywords not read.
        let multi: Vec<Change> = vec![
            Box::new(|r| props_with(r, |p| p["q0"]["items"]["type"] = json!("number"))),
            Box::new(|r| {
                props_with(r, |p| {
                    p["q0"]["items"]["anyOf"][0]["type"] = json!("number")
                })
            }),
            Box::new(|r| props_with(r, |p| p["q0"]["items"]["uniqueItems"] = json!(true))),
            Box::new(|r| props_with(r, |p| p["q0"]["items"]["minContains"] = json!(1))),
            Box::new(|r| props_with(r, |p| p["q0"]["uniqueItems"] = json!(true))),
            Box::new(|r| props_with(r, |p| p["q0"]["maxContains"] = json!(1))),
            Box::new(|r| {
                props_with(r, |p| {
                    p["q0"]["items"]["additionalProperties"] = json!(false)
                })
            }),
        ];
        for (i, change) in multi.iter().enumerate() {
            let mut r = multi_select();
            change(&mut r);
            assert!(refused(&r), "multi-select case {i}");
        }
        // Keywords that are read or harmless stay accepted.
        let mut r = multi_select();
        props_with(&mut r, |p| p["q0"]["items"]["type"] = json!("string"));
        props_with(&mut r, |p| {
            p["q0"]["items"]["anyOf"][0]["type"] = json!("string")
        });
        form_of(&r);
        let mut r = recorded();
        top_with(&mut r, |t| t["additionalProperties"] = json!(false));
        props_with(&mut r, |p| p["q0"]["oneOf"][0]["type"] = json!("string"));
        form_of(&r);
        for (i, change) in schema.iter().enumerate() {
            let mut r = recorded();
            change(&mut r);
            assert!(refused(&r), "schema case {i}");
            r["in_progress"]["params"]["update"]["rawInput"] = json!({});
            assert!(refused(&r), "schema case {i} without input");
        }
        // The model's input must agree with the schema OpenCode built from it.
        let input: Vec<Change> = vec![
            Box::new(|q| q[0]["question"] = json!("Another question?")),
            Box::new(|q| q[0]["header"] = json!(7)),
            Box::new(|q| q[0]["multiple"] = json!(true)),
            Box::new(|q| q[0]["options"][1]["label"] = json!("green")),
            Box::new(|q| q[0]["options"][1]["password"] = json!("")),
            Box::new(|q| q[0]["secret"] = json!(true)),
            Box::new(|q| {
                let row = q[0].clone();
                q.as_array_mut().unwrap().push(row);
            }),
        ];
        for (i, change) in input.iter().enumerate() {
            let mut r = recorded();
            change(&mut r["in_progress"]["params"]["update"]["rawInput"]["questions"]);
            assert!(refused(&r), "input case {i}");
        }
    }
}
