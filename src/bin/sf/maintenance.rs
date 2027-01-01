#[path = "../../maintenance/event_input/envelope.rs"]
mod envelope;

use super::{Client, Context, RequestBuilder, Result, Uuid, Value, json, request};
use anyhow::{bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use envelope::{Envelope, MAX_BODY, MAX_ENVELOPE, MAX_HEADERS};
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Read};

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Read saved coverage and private maintenance receipts. No GitHub reads
    List,
    /// Import one signed GitHub delivery from the owner's trusted relay on stdin
    ///
    /// Supply a JSON object with delivery (X-GitHub-Delivery), event
    /// (X-GitHub-Event), signature (X-Hub-Signature-256) and body_base64
    /// (standard padded Base64 of the original JSON bytes, up to 256 KiB).
    /// Use a private pipe. Keep headers and payloads out of shell arguments.
    Import {
        /// Read only delivery, event and signature as one JSON line up to
        /// 1 KiB, followed by LF and the exact signed bytes through EOF
        #[arg(long)]
        raw: bool,
    },
    /// Reconcile open items once. Defaults to all enabled projects without starting a Build
    Sync {
        project: Option<Uuid>,
        /// Authorize at most one new reviewed Build on this project. Includes
        /// one possible repair and Live drive if configured. Never retries
        /// previous attempts. Skips alerts whose package an open PR updates
        #[arg(long, requires = "project")]
        pickup: bool,
        /// Reuse on retry to avoid spending this authorization twice
        #[arg(long)]
        request_id: Option<Uuid>,
    },
    /// Verify a tracked Dependabot PR. Use the project and item UUIDs
    /// from maintenance list. Includes independent review and one possible repair
    VerifyPr {
        project: Uuid,
        item: Uuid,
        /// Reuse on retry to avoid spending this authorization twice
        #[arg(long)]
        request_id: Option<Uuid>,
    },
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let url = format!("{base}/maintenance");
        if let Self::Import { raw } = self {
            ensure!(
                !std::io::stdin().is_terminal(),
                "Pipe a private delivery on stdin."
            );
            let envelope = input(std::io::stdin().lock(), raw)
                .context("Invalid delivery. Check sf maintenance import --help.")?;
            let req = client
                .post(format!("{url}/import"))
                .timeout(std::time::Duration::from_secs(90))
                .header("x-sf-import", "1")
                .json(&envelope);
            return import(req).await;
        }
        let action = match self {
            Self::Sync {
                project,
                pickup,
                request_id,
            } => Some((
                project,
                request_id,
                if pickup { "pickup" } else { "sync" },
                None,
            )),
            Self::VerifyPr {
                project,
                item,
                request_id,
            } => Some((Some(project), request_id, "verify_pr", Some(item))),
            _ => None,
        };
        if let Some((project, request_id, operation, item)) = action {
            let state = request(client.get(&url)).await?.json::<Value>().await?;
            let key = request_id.unwrap_or_else(Uuid::new_v4);
            let mut found = false;
            for p in state["projects"]
                .as_array()
                .context("Missing maintenance projects")?
            {
                let id = Uuid::parse_str(p["id"].as_str().context("Missing project ID")?)?;
                if project.is_some_and(|target| target != id)
                    || (project.is_none() && p["mode"] == "off")
                {
                    continue;
                }
                if !found {
                    eprintln!("If the reply is lost, repeat this command with --request-id {key}");
                }
                found = true;
                let mut form = json!({
                    "operation":operation,"request_id":key,"revision":p["revision"],"github_revision":p["github_revision"],
                    "environment_revision":p["environment_revision"],"model_revision":state["revision"],
                });
                let mut req = client.post(format!("{base}/projects/{id}/maintenance"));
                if let Some(item) = item {
                    form["item"] = json!(item);
                    req = req.timeout(std::time::Duration::from_secs(65));
                }
                request(req.json(&form)).await?;
            }
            if project.is_some() && !found {
                anyhow::bail!("Project unavailable for maintenance.");
            }
        }
        let board = request(client.get(url)).await?.json::<Value>().await?;
        println!("{}", serde_json::to_string_pretty(&board)?);
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Headers {
    delivery: String,
    event: String,
    signature: String,
}

fn input(reader: impl Read, raw: bool) -> Option<Envelope> {
    let mut bytes = Vec::new();
    let limit = if raw {
        MAX_HEADERS + 1 + MAX_BODY
    } else {
        MAX_ENVELOPE
    };
    reader
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > limit {
        return None;
    }
    let packet = if raw {
        let lf = bytes.iter().position(|c| *c == b'\n')?;
        if lf > MAX_HEADERS
            || bytes[..lf].iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{')
            || bytes.len() - lf - 1 > MAX_BODY
        {
            return None;
        }
        let fields: Headers = serde_json::from_slice(&bytes[..lf]).ok()?;
        Envelope {
            delivery: fields.delivery,
            event: fields.event,
            signature: fields.signature,
            body_base64: STANDARD.encode(&bytes[lf + 1..]),
        }
    } else {
        Envelope::parse(&bytes)?
    };
    packet.decode()?;
    Some(packet)
}

// Print the known receipt status. Held reasons are available in Maintenance.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Held,
    Queued,
    Synced,
    Duplicate,
    /// A watched pull request will be read now.
    Checking,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    status: Status,
}

async fn import(req: RequestBuilder) -> Result<()> {
    const UNKNOWN: &str = "Import unconfirmed. Check Maintenance on the local server.";
    let mut response = super::send(req)
        .await
        .map_err(|_| anyhow::anyhow!(UNKNOWN))?;
    let status = response.status().as_u16();
    match status {
        200 | 503 => {}
        400 | 413 => bail!("Delivery rejected. Check the signed input and event profile."),
        403 => bail!("Import requires the local server owner."),
        409 => bail!("Check project event settings and recent activity in Maintenance."),
        _ => bail!(UNKNOWN),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!(UNKNOWN))?
    {
        ensure!(bytes.len() + chunk.len() <= 4096, UNKNOWN);
        bytes.extend_from_slice(&chunk);
    }
    if status == 503 {
        let body: Value = serde_json::from_slice(&bytes).ok().context(UNKNOWN)?;
        let message = body["error"]
            .as_str()
            .filter(|text| !text.trim().is_empty() && !text.chars().any(char::is_control))
            .context(UNKNOWN)?;
        bail!("{message}");
    }
    let receipt: Receipt = serde_json::from_slice(&bytes).ok().context(UNKNOWN)?;
    println!("{}", serde_json::to_string(&receipt)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers() -> Value {
        json!({"delivery": Uuid::new_v4(), "event":"pull_request",
               "signature":format!("sha256={}", "a".repeat(64))})
    }

    #[test]
    fn both_formats_preserve_exact_bytes_and_bound_input() {
        let body = b" \n{\r\n    \"a\": 1\r\n}\n";
        let mut fields = headers();
        let raw = [fields.to_string().as_bytes(), b"\n", body].concat();
        let a = input(&raw[..], true).unwrap();
        assert_eq!(a.decode().unwrap().1, body);
        fields["body_base64"] = json!(STANDARD.encode(body));
        let b = input(fields.to_string().as_bytes(), false).unwrap();
        assert_eq!(a.decode(), b.decode());
        assert_eq!(a.signature, b.signature);
        assert!(input(fields.to_string().as_bytes(), true).is_none());

        let mut raw = format!("{}\n", headers()).into_bytes();
        raw.resize(raw.len() + MAX_BODY, b'x');
        assert!(input(&raw[..], true).is_some());
        raw.push(b'x');
        assert!(input(&raw[..], true).is_none());
        fields["body_base64"] = json!(STANDARD.encode(vec![b'x'; MAX_BODY + 1]));
        assert!(input(fields.to_string().as_bytes(), false).is_none());
        assert!(input(&vec![b' '; MAX_ENVELOPE + 1][..], false).is_none());
    }

    #[test]
    fn narrow_header_and_envelope_shape() {
        let mut fields = headers();
        fields["body_base64"] = json!("e30=");
        for (key, value) in [
            ("event", json!("push")),
            ("delivery", json!(Uuid::nil())),
            ("delivery", json!(Uuid::new_v4().simple().to_string())),
            ("signature", json!(format!("sha256={}", "A".repeat(64)))),
            ("signature", json!(format!("sha1={}", "a".repeat(40)))),
            ("body_base64", json!("e30")),
            ("secret", json!("PRIVATE")),
        ] {
            let mut denied = fields.clone();
            denied[key] = value;
            assert!(
                input(denied.to_string().as_bytes(), false).is_none(),
                "{key}"
            );
        }
        let duplicate = fields
            .to_string()
            .replacen('{', r#"{"event":"pull_request","#, 1);
        assert!(input(duplicate.as_bytes(), false).is_none());
        assert!(input(&b"{\"delivery\":\"PRIVATE\"}\n{}"[..], true).is_none());
    }
}
