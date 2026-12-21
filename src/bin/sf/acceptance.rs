use super::{Client, RequestBuilder, Uuid, json};

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Run the previewed dev procedure for the exact integrated HEAD
    Check {
        commit: String,
        /// Revision from the preview, including dev and GitHub settings
        #[arg(long)]
        revision: String,
        /// Also confirm this merged PR and any configured CI on GitHub
        #[arg(long)]
        pr: Option<i32>,
        #[arg(long)]
        request_id: Option<Uuid>,
    },
    /// Stop the identified queued or running check
    Cancel { check: Uuid },
    /// Record your decision for a current passing commit. Deployment stays external
    Decide {
        check: Uuid,
        commit: String,
        #[arg(value_parser=["needed","none","released"])]
        decision: String,
        #[arg(long)]
        revision: String,
        #[arg(long)]
        request_id: Option<Uuid>,
    },
}

fn key(request: Option<Uuid>) -> Uuid {
    let id = request.unwrap_or_else(Uuid::new_v4);
    eprintln!("If the reply is lost, repeat this command with --request-id {id}");
    id
}

pub(super) fn build(
    client: &Client,
    base: &str,
    run: Uuid,
    command: Option<Command>,
) -> RequestBuilder {
    let url = format!("{base}/runs/{run}/acceptance");
    match command {
        None => client.get(url),
        Some(Command::Check {
            commit,
            revision,
            pr,
            request_id,
        }) => client.post(url).json(&json!({
            "request_id": key(request_id), "commit": commit, "revision": revision, "number": pr
        })),
        Some(Command::Cancel { check }) => client
            .post(format!("{url}/cancel"))
            .json(&json!({"id":check})),
        Some(Command::Decide {
            check,
            commit,
            decision,
            revision,
            request_id,
        }) => client.post(format!("{url}/decision")).json(&json!({
            "id": check, "commit": commit, "decision": decision,
            "revision": revision, "request_id": key(request_id)
        })),
    }
}
