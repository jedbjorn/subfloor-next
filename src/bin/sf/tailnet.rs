//! Pair this server with its Tailscale login and route Serve to the private
//! socket, from the terminal. The server runs the same pairing checks as the
//! app's Pair Tailscale button: this only reads the signed-in device from the
//! server, asks the owner to confirm it and posts it back. A tagged device has
//! no user login, so the owner names theirs with --owner; only this local
//! connection can do that, and the server stores it like any other pairing.
use super::{Client, Context, Result, Value, json, request};
use anyhow::{bail, ensure};
use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

#[derive(clap::Args)]
pub(super) struct Command {
    /// Confirm without asking: give this login full owner access
    #[arg(long, short)]
    yes: bool,
    /// Your Tailscale login, for a tagged server (it has no login of its own)
    #[arg(long, value_name = "LOGIN", conflicts_with = "off")]
    owner: Option<String>,
    /// Turn remote access off (the stored pairing is removed)
    #[arg(long)]
    off: bool,
}

/// The server's own login check: one `@`, no spaces or control characters.
fn valid_login(login: &str) -> bool {
    login.len() <= 255
        && !login.chars().any(|c| c.is_control() || c.is_whitespace())
        && login
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'))
}

async fn serve_state(client: &Client, base: &str) -> Result<Value> {
    let status = request(client.get(format!("{base}/connections")))
        .await?
        .json::<Value>()
        .await?;
    match status.get("serve") {
        Some(serve) if !serve.is_null() => Ok(serve.clone()),
        _ => bail!("Run this on the server itself."),
    }
}

fn confirm(host: &str, login: &str) -> Result<()> {
    print!("Give {login} full owner access through {host}? [y/N] ");
    std::io::stdout().flush()?;
    let mut reply = String::new();
    std::io::stdin().read_line(&mut reply)?;
    ensure!(
        reply.trim_start().starts_with(['y', 'Y']),
        "Stopped. Nothing changed."
    );
    Ok(())
}

/// Runs the exact Serve command Subfloor shows in Settings → Connections.
async fn route(route: &str) -> Result<()> {
    let binary = std::env::var_os("SF_TAILSCALE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| "/usr/bin/tailscale".into());
    let child = tokio::process::Command::new(&binary)
        .args(["serve", "--bg", route])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Tailscale is not at /usr/bin/tailscale. Set SF_TAILSCALE to its full path.")?;
    let out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .map_err(|_| {
            anyhow::anyhow!("Tailscale did not answer. Run `tailscale serve status`.")
        })??;
    if out.status.success() {
        return Ok(());
    }
    // `tailscale serve` explains a tailnet without HTTPS on one of its lines.
    let said = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    let said = said.trim();
    if said.is_empty() {
        bail!(
            "Tailscale refused the route.\nTry: sudo tailscale serve --bg {route}\nThen run this command again."
        );
    }
    bail!("{said}\nTry: sudo tailscale serve --bg {route}\nThen run this command again.")
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let mut serve = serve_state(client, base).await?;
        if serve["managed"] == true {
            bail!("The host settings SF_TAILNET_HOST and SF_OWNER manage this pairing.");
        }
        if self.off {
            let Some(paired) = serve["access"]["host"].as_str() else {
                println!("Remote access is already off.");
                return Ok(());
            };
            request(
                client
                    .post(format!("{base}/connections/serve"))
                    .json(&json!({"enable":false,"host":paired})),
            )
            .await?;
            println!("Remote access is off.");
            return Ok(());
        }
        if let Some(owner) = &self.owner {
            ensure!(
                valid_login(owner),
                "Use your Tailscale login, such as name@example.com."
            );
        }
        let device = &serve["device"];
        match device["state"].as_str().unwrap_or("") {
            "connected" => {}
            "missing" => {
                bail!("Tailscale is not installed here. Install it, then run: sudo tailscale up")
            }
            "pending" => bail!(
                "This device waits for approval in Tailscale. Approve it, then run this again."
            ),
            _ => bail!("Tailscale is not connected. Run: sudo tailscale up"),
        }
        let Some(host) = device["host"].as_str().map(String::from) else {
            bail!("Tailscale did not give this device a name. Check `tailscale status`.");
        };
        let paired = serve["access"]["host"].as_str();
        let login = match (device["login"].as_str(), &self.owner) {
            (Some(own), Some(named)) if own != named => {
                bail!("This device is signed in as {own}. Run again without --owner.")
            }
            (Some(own), _) => own.to_owned(),
            (None, Some(named)) if device["tagged"] == true => named.clone(),
            // Restarting or rerouting an existing pairing needs no login.
            (None, None) if device["tagged"] == true && paired == Some(host.as_str()) => {
                serve["access"]["owner"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            }
            (None, None) if device["tagged"] == true => {
                bail!(
                    "This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."
                )
            }
            (None, _) => {
                bail!("Tailscale did not report this device's login. Check `tailscale status`.")
            }
        };
        match paired {
            Some(paired) if paired != host || serve["access"]["owner"] != login.as_str() => {
                let owner = serve["access"]["owner"].as_str().unwrap_or_default();
                bail!(
                    "Already paired: {owner} through {paired}. Run with --off first to change it."
                )
            }
            Some(_) => {}
            None => {
                if !self.yes {
                    ensure!(
                        std::io::stdin().is_terminal(),
                        "Run again with --yes to give {login} full owner access through {host}."
                    );
                    confirm(&host, &login)?;
                }
                request(
                    client
                        .post(format!("{base}/connections/serve"))
                        .json(&json!({
                            "enable":true,"host":host,"login":login
                        })),
                )
                .await?;
                println!("Paired {host} with {login}.");
                serve = serve_state(client, base).await?;
            }
        }
        let mut routed = false;
        if serve["binding"] != "connected" {
            match serve["binding"].as_str().unwrap_or("") {
                "missing" => {}
                "in_use" | "public" => bail!(
                    "Tailscale already routes HTTPS here. Check `tailscale serve status`, \
                     then repair or remove that route."
                ),
                _ => bail!("Could not read Tailscale Serve. Run `tailscale serve status`."),
            }
            let target = serve["route"]
                .as_str()
                .context("The server did not name its Serve socket. Update and restart it.")?;
            route(target).await?;
            routed = true;
            serve = serve_state(client, base).await?;
            ensure!(
                serve["binding"] == "connected",
                "Tailscale accepted the route but it is not active. Run `tailscale serve status`."
            );
        }
        println!("Open https://{host}");
        if routed {
            println!("The first visit can take a minute while Tailscale gets a certificate.");
        }
        Ok(())
    }
}
