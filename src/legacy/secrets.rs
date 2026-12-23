//! The check for likely secrets in v1 text. Every import path uses it.
use serde_json::Value;

/// Likely secrets in an export: where and what kind, never the value.
pub(crate) fn scan(bytes: &[u8]) -> Vec<String> {
    let data: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let mut found = Vec::new();
    fn walk(value: &Value, at: &str, found: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                for kind in kinds(text) {
                    found.push(format!("{at}: {kind}"));
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    let label = match item.get("id").and_then(Value::as_i64) {
                        Some(id) => format!("{} {id}", singular(at)),
                        None => format!("{} {}", singular(at), i + 1),
                    };
                    walk(item, &label, found);
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields {
                    let label = if at.is_empty() || item.is_array() {
                        key.clone()
                    } else {
                        format!("{at} {key}")
                    };
                    walk(item, &label, found);
                }
            }
            _ => {}
        }
    }
    walk(&data, "", &mut found);
    found
}

fn singular(list: &str) -> String {
    list.strip_suffix('s').unwrap_or(list).to_owned()
}

/// Kinds of likely secrets in one text, each kind once. The shapes are the
/// shared detector's (`vault::detect`); a vault value is one more kind.
pub(crate) fn kinds(text: &str) -> Vec<&'static str> {
    let mut kinds = crate::vault::detect::kinds(text);
    if crate::vault::scrub::contains_secret(text) {
        kinds.push("a value stored in the vault");
    }
    kinds
}
