//! The JSON blocks a model ends its reply with, for the host to act on: a
//! launch proposal, an offer to take the work to another role, a message.

use crate::vault::scrub;
use serde_json::Value;

/// What a block means to its reader.
pub(crate) enum Block<T> {
    /// It repeats the example from the instructions: it stays as text.
    Example,
    /// Something to act on, or None when it is not whole or not valid.
    Read(Option<T>),
}

/// The JSON of a block. Models put real line breaks into long texts, which
/// JSON does not allow: those are read as what they mean. The answer was
/// masked while its texts were still escaped, so they are masked again here.
pub(crate) fn json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    let mut value = parse(text)?;
    mask(&mut value, &scrub::current());
    serde_json::from_value(value).ok()
}

/// Mask every text in it.
fn mask(value: &mut Value, needles: &scrub::Needles) {
    match value {
        Value::String(text) => *text = needles.scrub(text).into_owned(),
        Value::Array(list) => list.iter_mut().for_each(|v| mask(v, needles)),
        Value::Object(map) => map.values_mut().for_each(|v| mask(v, needles)),
        _ => {}
    }
}

fn parse(text: &str) -> Option<Value> {
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    let mut fixed = String::with_capacity(text.len() + 16);
    let (mut inside, mut escaped) = (false, false);
    for c in text.chars() {
        match c {
            '\n' if inside => fixed.push_str("\\n"),
            '\r' if inside => fixed.push_str("\\r"),
            '\t' if inside => fixed.push_str("\\t"),
            _ => fixed.push(c),
        }
        inside ^= c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
    }
    serde_json::from_str(&fixed).ok()
}

/// `text` as a quote below a line that says why nothing came of it, so that
/// what the agent wrote is not lost, but for a vault value.
pub(crate) fn kept(why: &str, text: &str) -> String {
    quoted(why, text, &scrub::current())
}

fn quoted(why: &str, text: &str, needles: &scrub::Needles) -> String {
    let text = needles.scrub(text);
    let mut out = format!("{why}\n");
    for line in text.trim().lines() {
        out += format!("\n> {line}").trim_end();
    }
    out
}

/// The reply without its ```` ```fence ```` blocks, and each block as `read`
/// understood it. A block inside another fence is text, and one that cannot
/// be read stays in the reply.
pub(crate) fn take<T>(
    answer: &str,
    fence: &str,
    read: impl Fn(&str) -> Block<T>,
) -> (String, Vec<Option<T>>) {
    let open = format!("```{fence}");
    let mut text = Vec::new();
    let mut blocks = Vec::new();
    let mut outer: Option<(char, usize)> = None;
    let mut block: Option<Vec<&str>> = None;
    for line in answer.lines() {
        let trimmed = line.trim();
        if let Some(lines) = block.as_mut() {
            if trimmed == "```" {
                match read(&lines[1..].join("\n")) {
                    Block::Example => {
                        text.extend(lines.iter().copied());
                        text.push(line);
                    }
                    Block::Read(parsed) => {
                        if parsed.is_none() {
                            text.extend(lines.iter().copied());
                            text.push(line);
                        }
                        blocks.push(parsed);
                    }
                }
                block = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        if let Some((marker, width)) = outer {
            if trimmed.len() >= width
                && !trimmed.is_empty()
                && trimmed.trim_matches(marker).is_empty()
            {
                outer = None;
            }
            text.push(line);
            continue;
        }
        if trimmed == open {
            block = Some(vec![line]);
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.as_bytes()[0] as char;
            outer = Some((
                marker,
                trimmed.len() - trimmed.trim_start_matches(marker).len(),
            ));
        }
        text.push(line);
    }
    // An unfinished block is not one.
    if let Some(lines) = block {
        text.extend(lines);
        text.push("```");
        blocks.push(None);
    }
    (text.join("\n").trim().to_owned(), blocks)
}

/// `answer` in words only: without the blocks of these fences, whatever they
/// say. For an answer the host does not act on.
pub(crate) fn without(answer: &str, fences: &[&str]) -> String {
    let mut text = answer.trim().to_owned();
    for fence in fences {
        let (rest, blocks) = take(&text, fence, |_| Block::Read(Some(())));
        text = match blocks.last() {
            // An unfinished block runs to the end.
            Some(None) => {
                let at = rest.rfind(&format!("```{fence}")).unwrap_or(rest.len());
                rest[..at].trim_end().to_owned()
            }
            _ => rest,
        };
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_in_a_text_are_read_and_a_broken_block_stays() {
        let value: Value = json("{\n\"body\":\"One \\\"two\\\"\nthree\"\n}").unwrap();
        assert_eq!(value["body"], "One \"two\"\nthree");
        assert!(json::<Value>("{\"body\":").is_none());
        let read = |text: &str| Block::Read(json::<Value>(text));
        for answer in ["Hm.\n```f\nnot json\n```", "Hm.\n```f\n{\"a\":1"] {
            let (text, blocks) = take(answer, "f", read);
            assert!(matches!(blocks.as_slice(), [None]));
            assert!(text.starts_with(answer) && text.ends_with("```"), "{text}");
        }
        assert_eq!(kept("Not sent.", "a\n\nb\n"), "Not sent.\n\n> a\n>\n> b");
    }

    // While it is escaped the whole value is nowhere in the answer.
    #[test]
    fn a_key_with_line_breaks_and_quotes_is_masked_once_it_is_decoded() {
        let key = format!("{}\n\"{}\"\nend", "ab12".repeat(5), "cd34".repeat(5));
        let needles = scrub::Needles::new([&key]);
        let block = serde_json::json!({"body": format!("Use {key}."), "list": [&key]}).to_string();
        assert!(!needles.contains(&block));
        let mut value = parse(&block).unwrap();
        let shown = quoted("Not sent.", value["body"].as_str().unwrap(), &needles);
        assert_eq!(shown, "Not sent.\n\n> Use [redacted secret].");
        mask(&mut value, &needles);
        assert_eq!(value["body"], "Use [redacted secret].");
        assert_eq!(value["list"][0], "[redacted secret]");
    }

    #[test]
    fn words_are_what_is_left_without_the_blocks() {
        let answer = "Hm.\n```a\n{\"x\":1}\n```\nThen\n```b\nbroken\n```\nand\n```a\n{\"x\"";
        assert_eq!(without(answer, &["a", "b"]), "Hm.\nThen\nand");
        assert_eq!(without("```a\n1\n```", &["a"]), "");
    }
}
