use reqwest::{Client, RequestBuilder};
use serde_json::json;
use uuid::Uuid;

#[derive(clap::Args)]
pub(super) struct Command {
    /// Ask for advice or give DevOps a goal. Omit to show recent turns
    prompt: Option<String>,
    /// Read or continue an existing private DevOps chat
    #[arg(long)]
    conversation: Option<Uuid>,
    /// As a project's admin: talk to DevOps about this project
    #[arg(long)]
    project: Option<Uuid>,
    /// Repeat this ID and the original arguments to recover a submission
    #[arg(long, requires = "prompt")]
    request_id: Option<Uuid>,
    /// Change the lead for this chat
    #[arg(long, requires = "prompt", value_parser = ["codex", "claude", "opencode"])]
    provider: Option<String>,
    #[arg(long, requires = "provider")]
    model: Option<String>,
    #[arg(long, requires = "provider")]
    effort: Option<String>,
    /// Also make this provider and model the default for new DevOps chats
    #[arg(long, requires = "provider")]
    save_choice: bool,
}

impl Command {
    pub(super) fn build(self, client: &Client, base: &str) -> RequestBuilder {
        let Some(prompt) = self.prompt else {
            let named = [
                ("conversation_id", self.conversation),
                ("project", self.project),
            ];
            let named: Vec<_> = named.into_iter().filter(|(_, id)| id.is_some()).collect();
            return client.get(format!("{base}/ops")).query(&named);
        };
        let id = self.request_id.unwrap_or_else(Uuid::new_v4);
        let choice = self
            .provider
            .map(|provider| json!({"provider":provider,"model":self.model,"effort":self.effort}));
        eprintln!("If the reply is lost, repeat this command with --request-id {id}");
        client.post(format!("{base}/ops/runs")).json(&json!({
            "prompt":prompt, "conversation_id":self.conversation, "request_id":id,
            "choice":choice, "save_choice":self.save_choice, "project":self.project
        }))
    }
}
