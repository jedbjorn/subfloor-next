#[path = "../../diagnostics/schema.rs"]
mod schema;

use super::{Client, RequestBuilder, Uuid, json};
use anyhow::{Context, Result, bail, ensure};
use schema::{Clear, Import, Snapshot, Summary};
use std::io::Read;

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Import one already redacted production window from stdin
    ///
    /// Feed a JSON object up to 2048 bytes. Keep raw logs, identifiers and
    /// production credentials off this host. Provide every field below.
    /// Use the project UUID and UTC window end in Unix seconds within the
    /// past 24 hours, strictly later than any existing observation.
    /// window_minutes is 1 to 60. Each version part is 0 to 9999 without
    /// leading zeroes. availability is up, degraded, down or unknown.
    /// coverage is complete, partial, reset or unknown. Each error count
    /// covers only this window and ranges from 0 to 1000000.
    ///
    /// {"project_id":"PROJECT_ID","observed_at":0,"window_minutes":15,"version":"1.2.3","availability":"up","coverage":"complete","errors":{"timeout":0,"upstream":0,"database":0,"application":0,"other":0}}
    Import(Edit),
    /// Show the imported summary. Only adjacent, equal, complete windows have deltas
    Show { project_id: Uuid },
    /// Forget both windows. Copies sent in private chats follow normal chat retention
    Clear(Edit),
}

#[derive(clap::Args)]
pub(super) struct Edit {
    project_id: Uuid,
    /// Expected revision from show. Omit to use the latest revision
    #[arg(long)]
    revision: Option<Uuid>,
}

fn from_stdin(project: Uuid) -> Result<Snapshot> {
    let mut bytes = vec![];
    std::io::stdin()
        .take((schema::MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow::anyhow!(schema::INVALID))?;
    ensure!(bytes.len() <= schema::MAX_BYTES, schema::INVALID);
    schema::parse::<Snapshot>(&bytes)
        .filter(|s| s.valid(project, schema::now()))
        .context(schema::INVALID)
}

// Never relay arbitrary response text to the terminal, even on an error
// or if an unexpected service is listening on the configured local port.
async fn fetch(request: RequestBuilder, project: Uuid) -> Result<Summary> {
    const ERROR: &str = "Diagnostics unavailable. Check the local server.";
    let mut response = super::send(request)
        .await
        .map_err(|_| anyhow::anyhow!(ERROR))?;
    match response.status().as_u16() {
        200 => {}
        400 => bail!(schema::INVALID),
        403 => bail!("Diagnostics require a local server owner with project admin permission."),
        409 => bail!("Check the latest revision and use a later observation when importing."),
        _ => bail!(ERROR),
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| anyhow::anyhow!(ERROR))? {
        ensure!(data.len() + chunk.len() <= schema::MAX_BYTES, ERROR);
        data.extend_from_slice(&chunk);
    }
    let s = schema::parse::<Summary>(&data).context(ERROR)?;
    ensure!(
        s.project_id == project && s.server_time.abs_diff(schema::now()) <= 60,
        ERROR
    );
    Summary::new(project, s.revision, s.server_time, s.current, s.previous).context(ERROR)
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let project = match &self {
            Self::Show { project_id } => *project_id,
            Self::Import(e) | Self::Clear(e) => e.project_id,
        };
        let url = format!("{base}/projects/{project}/diagnostics");
        let (edit, input) = match self {
            Self::Show { .. } => {
                let report = fetch(client.get(&url), project).await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            Self::Import(edit) => (edit, Some(from_stdin(project)?)),
            Self::Clear(edit) => (edit, None),
        };
        let revision = match edit.revision {
            Some(id) => id,
            None => fetch(client.get(&url), project).await?.revision,
        };
        let req = match input {
            Some(snapshot) => client
                .post(format!("{url}/import"))
                .json(&Import { revision, snapshot }),
            None => client
                .post(format!("{url}/clear"))
                .json(&Clear { revision }),
        };
        let result = fetch(req, project).await?;
        println!("{}", json!({"ok":true,"revision":result.revision}));
        Ok(())
    }
}
