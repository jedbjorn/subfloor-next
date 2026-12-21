use super::{Client, Context, RequestBuilder, Result, Uuid, Value, json, request};

#[derive(clap::Args)]
pub(super) struct Settings {
    project: Uuid,
    /// Grant project members PR and optional CI lookups via the server owner's
    /// GitHub CLI, including private results. Changing repos clears receipts.
    #[arg(long, value_name = "OWNER/REPO")]
    repository: Option<String>,
    /// Revoke lookups and clear this project's PR receipts
    #[arg(long, conflicts_with_all = ["repository", "ci"])]
    disconnect: bool,
    /// Changing the repository defaults to off
    #[arg(long, value_parser = ["off", "advisory", "required"])]
    ci: Option<String>,
    /// Repeat for each required check. Use check:APP_ID:NAME or status:CREATOR_ID:CONTEXT
    #[arg(long, requires = "ci")]
    require: Vec<String>,
}

impl Settings {
    pub(super) async fn build(self, client: &Client, base: &str) -> Result<RequestBuilder> {
        let url = format!("{base}/projects/{}/github", self.project);
        if !self.disconnect && self.repository.is_none() && self.ci.is_none() {
            return Ok(client.get(url));
        }
        let saved = request(client.get(&url)).await?.json::<Value>().await?;
        let repository = if self.disconnect {
            ""
        } else {
            self.repository.as_deref().unwrap_or(
                saved["repository"]
                    .as_str()
                    .context("Missing repository setting")?,
            )
        };
        let mut required = vec![];
        for key in self.require {
            let mut fields = key.splitn(3, ':');
            let source = fields.next().unwrap();
            let issuer: u64 = fields.next().context("Missing issuer ID")?.parse()?;
            let name = fields
                .next()
                .context("Expected check:APP_ID:NAME or status:CREATOR_ID:CONTEXT")?;
            required.push(json!({"source":source, "issuer":issuer, "name":name}));
        }
        Ok(client.post(url).json(&json!({
            "revision":saved["revision"], "repository":repository,
            "ci":self.ci.as_deref().unwrap_or("off"), "required":required
        })))
    }
}

pub(super) async fn pull(
    client: &Client,
    base: &str,
    run: Uuid,
    number: Option<i32>,
) -> Result<RequestBuilder> {
    let url = format!("{base}/runs/{run}/github");
    let Some(number) = number else {
        return Ok(client.get(url));
    };
    let saved = request(client.get(&url)).await?.json::<Value>().await?;
    Ok(client.post(url).json(&json!({
        "number":number, "expected":saved["receipt"]["id"], "revision":saved["settings"]["revision"]
    })))
}
