//! Research settings. The web switch is server-wide; only the owner changes it.
use super::{Client, Result, Value, json, request};

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// Show or set where research gets the web from. Native uses each
    /// harness's own web tools; a client needs its key in the vault
    Web {
        #[arg(value_enum)]
        choice: Option<Web>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum Web {
    Native,
    Ollama,
    Brave,
    Tavily,
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let Command::Web { choice } = self;
        let url = format!("{base}/research/settings");
        let mut current: Value = request(client.get(&url)).await?.json().await?;
        if let Some(choice) = choice {
            let backend = clap::ValueEnum::to_possible_value(&choice)
                .map(|v| v.get_name().to_owned())
                .unwrap_or_default();
            let body = json!({"revision": current["revision"], "backend": backend});
            current = request(client.put(&url).json(&body)).await?.json().await?;
        }
        let label = current["options"]
            .as_array()
            .and_then(|o| o.iter().find(|o| o["id"] == current["backend"]))
            .and_then(|o| o["label"].as_str())
            .unwrap_or("Unknown");
        println!("{label}");
        // The fixed reason research cannot use the chosen client.
        if let Some(message) = current["message"].as_str() {
            eprintln!("{message}");
        }
        Ok(())
    }
}
