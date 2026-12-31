use super::{Client, RequestBuilder, Uuid, json};

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Stop the identified queued or running check
    Cancel { check: Uuid },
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
        Some(Command::Cancel { check }) => client
            .post(format!("{url}/cancel"))
            .json(&json!({"id":check})),
    }
}
