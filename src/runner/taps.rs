//! What an agent's own tools put in front of it: a file it read, the output
//! of a command. Each harness streams both to the host. They go to the
//! exposure scanner (`Progress::tool_output`), which never waits and changes
//! nothing. The daemon's own tools are scanned where they answer.
use super::Progress;
use crate::vault::detect::Direction;
use serde_json::Value;
use std::collections::HashMap;

/// The calls of one step by their ID: how the text arrives, and the path or
/// the command.
#[derive(Default)]
pub(super) struct Taps(HashMap<String, (Direction, String)>);

/// Calls remembered at most; a result without its call is still scanned.
const CALLS: usize = 4096;

/// The path a tool reads or the command it runs.
fn named(input: &Value) -> Option<(Direction, String)> {
    let one = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str());
    if let Some(command) = one(&["command", "cmd"]) {
        return Some((Direction::Command, command.to_owned()));
    }
    one(&["file_path", "filePath", "path", "notebook_path", "pattern"])
        .map(|path| (Direction::File, path.to_owned()))
}

/// Every text of a tool's content: a string, or a list of text parts.
fn texts<'a>(content: &'a Value, found: &mut Vec<&'a str>) {
    match content {
        Value::String(text) => found.push(text),
        Value::Array(parts) => parts.iter().for_each(|p| texts(p, found)),
        Value::Object(part) => {
            for key in ["text", "content"] {
                if let Some(inner) = part.get(key) {
                    texts(inner, found);
                }
            }
        }
        _ => {}
    }
}

impl Taps {
    fn call(&mut self, id: &Value, name: &Value, input: &Value) {
        let ours = name
            .as_str()
            .is_some_and(|n| n.starts_with("subfloor_") || n.starts_with("mcp__subfloor"));
        let Some(id) = id.as_str() else { return };
        if matches!(self.0.get(id), Some((Direction::Host, _))) {
            return;
        }
        if ours {
            self.keep(id, (Direction::Host, String::new()));
        } else if let Some(call) = named(input) {
            self.keep(id, call);
        }
    }

    fn keep(&mut self, id: &str, call: (Direction, String)) {
        if self.0.len() < CALLS || self.0.contains_key(id) {
            self.0.insert(id.to_owned(), call);
        }
    }

    fn result(&mut self, id: &Value, content: &Value, progress: &Progress) {
        let call = id.as_str().and_then(|id| self.0.remove(id));
        let (direction, detail) = call.unwrap_or((Direction::Command, String::new()));
        if matches!(direction, Direction::Host) {
            return;
        }
        let mut found = Vec::new();
        texts(content, &mut found);
        for text in found {
            progress.tool_output(direction, &detail, text);
        }
    }

    /// One Claude Code event, a helper's included. A replayed one was
    /// scanned in its own turn.
    pub(super) fn claude(&mut self, event: &Value, progress: &Progress) {
        if event["isReplay"] == true {
            return;
        }
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("tool_use") => self.call(&part["id"], &part["name"], &part["input"]),
                Some("tool_result") => {
                    self.result(&part["tool_use_id"], &part["content"], progress);
                }
                _ => {}
            }
        }
    }

    /// One OpenCode frame, a child session's included.
    pub(super) fn opencode(&mut self, frame: &Value, progress: &Progress) {
        if frame["method"] != "session/update" && frame["method"] != "opencode/session/child_update"
        {
            return;
        }
        let update = &frame["params"]["update"];
        let id = &update["toolCallId"];
        if matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            // The input can arrive after the call was announced.
            self.call(id, &update["name"], &update["rawInput"]);
            if matches!(update["status"].as_str(), Some("completed" | "failed")) {
                let content = match &update["content"] {
                    Value::Array(parts) if !parts.is_empty() => &update["content"],
                    _ => &update["rawOutput"]["output"],
                };
                self.result(id, content, progress);
            }
        }
    }
}

/// One Codex frame, a helper thread's included. A command carries its output.
pub(super) fn codex(frame: &Value, progress: &Progress) {
    let item = &frame["params"]["item"];
    if frame["method"] == "item/completed"
        && item["type"] == "commandExecution"
        && let Some(output) = item["aggregatedOutput"].as_str()
    {
        let command = item["command"].as_str().unwrap_or_default();
        progress.tool_output(Direction::Command, command, output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_call_is_named_by_its_command_or_path() {
        let name = |v| named(&v).map(|(d, s)| (matches!(d, Direction::File), s));
        assert_eq!(
            name(json!({"command":"cat .env","description":"x"})),
            Some((false, "cat .env".into()))
        );
        for key in ["file_path", "filePath", "path"] {
            assert_eq!(name(json!({key:"a/.env"})), Some((true, "a/.env".into())));
        }
        assert_eq!(name(json!({"url":"https://example.test"})), None);
    }

    #[test]
    fn every_text_of_a_result_is_read() {
        let all = |v: Value| {
            let mut found = Vec::new();
            texts(&v, &mut found);
            found.join("|")
        };
        assert_eq!(all(json!("one")), "one");
        assert_eq!(
            all(
                json!([{"type":"text","text":"a"},{"type":"image","source":{}},
            {"type":"content","content":{"type":"text","text":"b"}}])
            ),
            "a|b"
        );
        assert_eq!(all(Value::Null), "");
    }

    #[test]
    fn our_own_tools_are_not_scanned_twice() {
        let mut taps = Taps::default();
        let progress = Progress::quiet();
        let update = |v: Value| json!({"method":"session/update","params":{"update":v}});
        taps.opencode(
            &update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"subfloor_ask"})),
            &progress,
        );
        // The later update names no tool: the call stays ours.
        taps.opencode(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"in_progress","rawInput":{}})), &progress);
        assert!(matches!(taps.0["c"].0, Direction::Host));
        taps.opencode(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed","content":[]})), &progress);
        assert!(taps.0.is_empty());
    }
}
