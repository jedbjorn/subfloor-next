//! One-line operator labels for the host and the local CLI. The stored
//! title, original prompt, document body and machine receipts stay intact.

/// Keep in sync with web/src/references.ts. Escape the result for its
/// destination separately (for example an HTML node or Markdown heading).
pub(crate) fn single_line(raw: &str) -> String {
    let mut name = String::new();
    let mut space = false;
    for c in raw.chars() {
        if matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        if c.is_control() || c.is_whitespace() || c == '\u{feff}' {
            space = !name.is_empty();
            continue;
        }
        if space {
            name.push(' ');
            space = false;
        }
        name.push(c);
    }
    if name.is_empty() {
        return "Name unavailable".into();
    }
    name
}

#[test]
fn operator_names_stay_on_one_line_across_renderers() {
    assert_eq!(
        single_line("\tReçus\n  العربية\u{2028} <EU>\u{202e}!\u{061c} \x1b"),
        "Reçus العربية <EU>!"
    );
    assert_eq!(single_line("\u{2068}\n\u{200f}"), "Name unavailable");
}
