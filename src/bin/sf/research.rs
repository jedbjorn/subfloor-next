//! Research from the command line: start a run and print its report, list
//! and manage your runs, pick your lead, and the server-wide web setting.
use super::{Client, Result, Uuid, Value, json, request};
use anyhow::bail;

#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub(super) struct Command {
    #[command(subcommand)]
    action: Option<Action>,
    /// The research question, at most 1 KiB
    question: Option<String>,
    /// Background the researcher may use, at most 4 KiB. Shared with web searches
    #[arg(long)]
    context: Option<String>,
    /// File the run under this project
    #[arg(long)]
    project: Option<Uuid>,
    /// Follow up on your earlier research number N
    #[arg(long, value_name = "N")]
    follow: Option<i64>,
    /// Wait for the report and print it
    #[arg(long)]
    wait: bool,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Show or set where research gets the web from. Native uses each
    /// harness's own web tools; a client needs its key in the vault
    Web {
        #[arg(value_enum)]
        choice: Option<Web>,
    },
    /// List your research runs
    List {
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Print one of your runs by number, with its report when finished
    Show {
        run: String,
        /// Wait for it to finish first
        #[arg(long)]
        wait: bool,
    },
    /// Stop a queued or running research run
    Cancel { run: String },
    /// Delete one of your research runs
    Delete { run: String },
    /// Show or pick a research lead (auto, flash, sol, luna, sonnet, haiku, opencode)
    Lead {
        choice: Option<String>,
        /// An exact listed model, required for opencode
        #[arg(long)]
        model: Option<String>,
        /// A thinking level listed for the model
        #[arg(long)]
        effort: Option<String>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Web {
    Native,
    Ollama,
    Brave,
    Tavily,
}

fn status_line(run: &Value) -> String {
    let mut line = format!(
        "Research #{} · {} · {}",
        run["number"],
        run["status"].as_str().unwrap_or("unknown"),
        run["title"].as_str().unwrap_or_default()
    );
    let lead = &run["lead"];
    if let Some(model) = lead["model"].as_str() {
        line.push_str(&format!(" · {model}"));
    }
    let counts = &run["counts"];
    if counts["searches"].as_i64().unwrap_or(0) + counts["fetches"].as_i64().unwrap_or(0) > 0 {
        line.push_str(&format!(
            " · {} searches, {} pages",
            counts["searches"], counts["fetches"]
        ));
    }
    line
}

fn finished(run: &Value) -> bool {
    !matches!(run["status"].as_str(), Some("queued" | "running"))
}

/// Print a run: status, the fixed message if any, then the report.
fn print(run: &Value) {
    println!("{}", status_line(run));
    if let Some(message) = run["message"].as_str() {
        eprintln!("{message}");
    }
    if let Some(report) = run["report"].as_str() {
        println!("\n{report}");
    }
}

async fn wait_for(client: &Client, base: &str, id: &str) -> Result<Value> {
    let mut last = String::new();
    loop {
        let run: Value = request(client.get(format!("{base}/research/{id}?wait=25")))
            .await?
            .json()
            .await?;
        if finished(&run) {
            return Ok(run);
        }
        let line = status_line(&run);
        if line != last {
            eprintln!("{line}");
            last = line;
        }
    }
}

async fn web(client: &Client, base: &str, choice: Option<Web>) -> Result<()> {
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

fn print_leads(leads: &Value) {
    let selected = leads["selected"].as_str();
    for lead in leads["leads"].as_array().into_iter().flatten() {
        let mark = if lead["id"].as_str() == selected {
            "*"
        } else {
            " "
        };
        let model = lead["model"].as_str().unwrap_or("");
        let state = lead["reason"].as_str().unwrap_or("available");
        println!(
            "{mark} {:<15} {:<28} {state}",
            lead["label"].as_str().unwrap_or_default(),
            model
        );
    }
    match leads["choice"]["lead"].as_str() {
        Some(pick) => println!("Your pick: {pick}"),
        None => println!("Your pick: automatic"),
    }
    if let Some(message) = leads["message"].as_str() {
        eprintln!("{message}");
    }
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let Some(action) = self.action else {
            let Some(question) = self.question else {
                bail!(
                    "Ask a question, e.g. sf research \"What changed in the latest stable Rust release?\""
                );
            };
            let mut body = json!({"question": question, "request_id": Uuid::new_v4()});
            if let Some(context) = self.context {
                body["context"] = json!(context);
            }
            if let Some(project) = self.project {
                body["project"] = json!(project);
            }
            if let Some(n) = self.follow {
                body["follow_up"] = json!(n);
            }
            let run: Value = request(client.post(format!("{base}/research")).json(&body))
                .await?
                .json()
                .await?;
            if !self.wait {
                println!("{}", status_line(&run));
                println!("Read it with sf research show {} --wait", run["number"]);
                return Ok(());
            }
            let id = run["id"].as_str().unwrap_or_default().to_owned();
            eprintln!("{}", status_line(&run));
            let done = wait_for(client, base, &id).await?;
            print(&done);
            return Ok(());
        };
        match action {
            Action::Web { choice } => web(client, base, choice).await,
            Action::List { project } => {
                let url = match project {
                    Some(p) => format!("{base}/research?project={p}"),
                    None => format!("{base}/research"),
                };
                let list: Value = request(client.get(url)).await?.json().await?;
                for run in list["runs"].as_array().into_iter().flatten() {
                    println!("{}", status_line(run));
                }
                Ok(())
            }
            Action::Show { run, wait } => {
                let done = if wait {
                    wait_for(client, base, &run).await?
                } else {
                    request(client.get(format!("{base}/research/{run}")))
                        .await?
                        .json()
                        .await?
                };
                print(&done);
                Ok(())
            }
            Action::Cancel { run } => {
                let out: Value = request(
                    client
                        .post(format!("{base}/research/{run}/cancel"))
                        .json(&json!({})),
                )
                .await?
                .json()
                .await?;
                println!("{}", status_line(&out));
                Ok(())
            }
            Action::Delete { run } => {
                request(client.delete(format!("{base}/research/{run}"))).await?;
                println!("Deleted");
                Ok(())
            }
            Action::Lead {
                choice,
                model,
                effort,
            } => {
                let url = format!("{base}/research/leads");
                let leads: Value = match choice.as_deref() {
                    None => request(client.get(&url)).await?.json().await?,
                    Some("auto" | "automatic") => {
                        request(client.put(&url).json(&json!({"choice": null})))
                            .await?
                            .json()
                            .await?
                    }
                    Some(pick) => {
                        let mut c = json!({"lead": pick});
                        if let Some(m) = model {
                            c["model"] = json!(m);
                        }
                        if let Some(e) = effort {
                            c["effort"] = json!(e);
                        }
                        request(client.put(&url).json(&json!({"choice": c})))
                            .await?
                            .json()
                            .await?
                    }
                };
                print_leads(&leads);
                Ok(())
            }
        }
    }
}
