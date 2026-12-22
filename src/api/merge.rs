//! The one chat command that grants merge authority: `merge #N` or
//! `/merge N`, alone on its line, typed by the operator in that project's
//! chat. Parsed exactly, with no model in the loop. A model's reply never
//! reaches this parser, and text with anything else in it is an Ask.

/// The pull request number of an exact merge command, or None.
pub(crate) fn parse(text: &str) -> Option<i32> {
    let line = text.trim();
    if line.is_empty() || line.len() > 64 || !line.bytes().all(|c| (b' '..=b'~').contains(&c)) {
        return None;
    }
    let line = line.strip_suffix(['.', '!']).unwrap_or(line);
    let mut words = line.split(' ').filter(|w| !w.is_empty());
    let (verb, number) = (words.next()?, words.next()?);
    if words.next().is_some() {
        return None;
    }
    let digits = if verb.eq_ignore_ascii_case("merge") {
        number.strip_prefix('#')?
    } else if verb.eq_ignore_ascii_case("/merge") {
        number.strip_prefix('#').unwrap_or(number)
    } else {
        return None;
    };
    if digits.is_empty()
        || digits.len() > 9
        || digits.starts_with('0')
        || !digits.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_the_exact_command() {
        for (text, number) in [
            ("merge #12", 12),
            ("Merge #12", 12),
            ("  MERGE   #7  ", 7),
            ("merge #12.", 12),
            ("merge #12!", 12),
            ("/merge 12", 12),
            ("/merge #12", 12),
            ("/Merge 123456789", 123_456_789),
        ] {
            assert_eq!(parse(text), Some(number), "{text}");
        }
        for text in [
            "",
            "merge",
            "merge 12",
            "merge #",
            "merge #0",
            "merge #012",
            "merge #-1",
            "merge #+1",
            "merge #1.5",
            "merge #1234567890",
            "merge #12 now",
            "please merge #12",
            "merge #12 and #13",
            "merge #12\nthen deploy",
            "merge #12?",
            "merge #12..",
            "merge\t#12\u{7}",
            "/merge",
            "/merge twelve",
            "/merge 12 13",
            "/mergeall 12",
            "merge#12",
            "I think you should merge #12",
            "Sure, I'll merge #12 when ready.",
            "`merge #12`",
            "> merge #12",
            "merge ＃12",
            "merge #١٢",
            "merge\u{a0}#12",
            "merge\u{2028}#12",
            "merge\t#12",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }
}
