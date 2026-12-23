//! The JSON blocks a model ends its reply with, for the host to act on: a
//! launch proposal, an offer to take the work to another role, a message.

/// What a block means to its reader.
pub(crate) enum Block<T> {
    /// It repeats the example from the instructions: it stays as text.
    Example,
    /// Something to act on, or None when it is not whole or not valid.
    Read(Option<T>),
}

/// The reply without its ```` ```fence ```` blocks, and each block as `read`
/// understood it. A block inside another fence is text.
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
                    Block::Read(parsed) => blocks.push(parsed),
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
    if block.is_some() {
        blocks.push(None);
    }
    (text.join("\n").trim().to_owned(), blocks)
}
