//! Shared transport for the local CLI and server. These fields are untrusted.
//! Only the server verifies the exact decoded bytes with the host secret.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_BODY: usize = 256 * 1024;
pub const MAX_HEADERS: usize = 1024;
pub const MAX_ENVELOPE: usize = MAX_BODY.div_ceil(3) * 4 + MAX_HEADERS;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub delivery: String,
    pub event: String,
    pub signature: String,
    pub body_base64: String,
}

impl Envelope {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        // Serde also accepts positional arrays for structs.
        if bytes.len() > MAX_ENVELOPE
            || bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{')
        {
            return None;
        }
        serde_json::from_slice(bytes).ok()
    }

    pub fn decode(&self) -> Option<(Uuid, Vec<u8>)> {
        let delivery = Uuid::parse_str(&self.delivery).ok()?;
        let hex = self.signature.strip_prefix("sha256=")?;
        if delivery.is_nil()
            || delivery.to_string() != self.delivery
            || !matches!(
                self.event.as_str(),
                "dependabot_alert" | "pull_request" | "check_run" | "check_suite" | "status"
            )
            || hex.len() != 64
            || !hex
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return None;
        }
        let body = STANDARD.decode(&self.body_base64).ok()?;
        (1..=MAX_BODY)
            .contains(&body.len())
            .then_some((delivery, body))
    }
}
