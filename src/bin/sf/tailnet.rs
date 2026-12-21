//! Pair this server with its Tailscale login and route Serve to the private
//! socket, from the terminal. The server runs the same pairing checks as the
//! app's Pair Tailscale button: this only reads the signed-in device from the
//! server, asks the owner to confirm it and posts it back. A tagged device has
//! no user login, so the owner picks theirs from the tailnet's users (or names
//! it with --owner); only this local connection can do that, and the server
//! stores it like any other pairing. On a machine tagged tag:sf-server it first
//! offers owner access to devices tagged tag:sf-operator; a login is then
//! optional, for a phone.
//! When another app already uses HTTPS 443, Serve gets another port and every
//! other route stays exactly as it was.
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
    /// Your Tailscale login, for a tagged server (listed to pick from when left out)
    #[arg(long, value_name = "LOGIN", conflicts_with = "off")]
    owner: Option<String>,
    /// HTTPS port for Serve (default: 443, or the first free one if 443 is in use)
    #[arg(long, value_name = "N", conflicts_with = "off",
          value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,
    /// Give devices tagged tag:sf-operator full owner access (needs tag:sf-server here)
    #[arg(long, conflicts_with_all = ["off", "no_operators"])]
    operators: bool,
    /// Do not give devices tagged tag:sf-operator access
    #[arg(long, conflicts_with = "off")]
    no_operators: bool,
    /// Turn remote access off (the pairing and this server's own route are removed)
    #[arg(long)]
    off: bool,
}

const OPERATOR_TAG: &str = "tag:sf-operator";

/// Who a pairing lets in, for the terminal.
fn who(login: Option<&str>, operators: bool) -> String {
    match (login, operators) {
        (Some(login), true) => format!("{login} and devices tagged {OPERATOR_TAG}"),
        (Some(login), false) => login.to_owned(),
        (None, _) => format!("devices tagged {OPERATOR_TAG}"),
    }
}

/// What a browser shows for this host and port.
fn address(host: &str, port: u16) -> String {
    if port == 443 {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

/// `serve --https=N`, left out on 443 so the default command stays as it was.
fn https(port: u16) -> Option<String> {
    (port != 443).then(|| format!("--https={port}"))
}

fn port(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0)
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

fn ask(question: &str) -> Result<bool> {
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    Ok(read_line()?.trim_start().starts_with(['y', 'Y']))
}

fn confirm(address: &str, login: &str) -> Result<()> {
    ensure!(
        ask(&format!(
            "Give {login} full owner access through {address}?"
        ))?,
        "Stopped. Nothing changed."
    );
    Ok(())
}

fn read_line() -> Result<String> {
    let mut reply = String::new();
    std::io::stdin().read_line(&mut reply)?;
    Ok(reply)
}

/// The tailnet's logins as the server found them, in the order it sent.
fn listed(device: &Value) -> Vec<String> {
    device["logins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|login| valid_login(login))
        .map(String::from)
        .collect()
}

/// One login picks itself (the confirmation follows); several are numbered.
fn pick(logins: &[String]) -> Result<String> {
    if let [only] = logins {
        return Ok(only.clone());
    }
    for (n, login) in logins.iter().enumerate() {
        println!("  {}) {login}", n + 1);
    }
    print!("Which login is yours? [1-{}] ", logins.len());
    std::io::stdout().flush()?;
    let chosen = read_line()?
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|n| logins.get(n.checked_sub(1)?));
    chosen.cloned().with_context(|| {
        format!(
            "Choose a number from 1 to {}. Nothing changed.",
            logins.len()
        )
    })
}

/// Runs one `tailscale serve` command; a refusal names the command to retry
/// with sudo, then `then` (what to do after it).
async fn tailscale(args: &[String], then: &str) -> Result<()> {
    let binary = std::env::var_os("SF_TAILSCALE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| "/usr/bin/tailscale".into());
    let shown = args.join(" ");
    let child = tokio::process::Command::new(&binary)
        .args(args)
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
        bail!("Tailscale refused the route.\nTry: sudo tailscale {shown}{then}");
    }
    bail!("{said}\nTry: sudo tailscale {shown}{then}")
}

/// Runs the exact Serve command Subfloor shows in Settings → Connections.
async fn route(route: &str, port: u16) -> Result<()> {
    let args = ["serve".into(), "--bg".into()]
        .into_iter()
        .chain(https(port))
        .chain([route.to_owned()]);
    let again = "\nThen run this command again.";
    tailscale(&args.collect::<Vec<_>>(), again).await
}

/// Removes only this server's route; `off` on one port leaves the others alone.
async fn unroute(port: u16) -> Result<()> {
    let args = ["serve".into(), format!("--https={port}"), "off".into()];
    tailscale(&args, "").await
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
            // The route is removed only when the paired port still points here.
            let own = (serve["binding"] == "connected").then(|| port(&serve["port"]));
            request(
                client
                    .post(format!("{base}/connections/serve"))
                    .json(&json!({"enable":false,"host":paired})),
            )
            .await?;
            println!("Remote access is off.");
            if let Some(Some(port)) = own {
                unroute(port).await?;
            }
            return Ok(());
        }
        // A placeholder or typo is not an error when the tailnet can list the logins.
        let named = self.owner.clone().filter(|owner| valid_login(owner));
        let misnamed = self.owner.is_some() && named.is_none();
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
        let server = device["server"] == true;
        if self.operators && !server {
            bail!("Add tag:sf-server to this device in Tailscale, then run this again.");
        }
        let paired = serve["access"]["host"].as_str();
        let stored = &serve["access"];
        let stored_login = stored["owner"].as_str().filter(|owner| *owner != "local");
        let stored_operators = stored["operators"] == true;
        let operators = match (self.operators, self.no_operators) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        };
        let used: Vec<u16> = serve["used"]
            .as_array()
            .map(|ports| ports.iter().filter_map(port).collect())
            .unwrap_or_default();
        let tagged = device["tagged"] == true;
        let logins = listed(device);
        let pairing = paired != Some(host.as_str());
        let mut pick_one = false;
        let login = match (device["login"].as_str(), &named) {
            _ if misnamed && !(tagged && pairing && !logins.is_empty()) => {
                bail!("Use your Tailscale login, such as name@example.com.")
            }
            (Some(own), Some(named)) if own != named => {
                bail!("This device is signed in as {own}. Run again without --owner.")
            }
            (Some(own), _) => Some(own.to_owned()),
            (None, Some(named)) if tagged => Some(named.clone()),
            // Restarting or rerouting an existing pairing needs no login.
            (None, None) if tagged && !pairing => stored_login.map(String::from),
            // Picked from the tailnet's logins below; optional when operator devices get access.
            (None, None)
                if tagged && (!logins.is_empty() || (server && operators != Some(false))) =>
            {
                pick_one = !logins.is_empty();
                None
            }
            (None, None) if tagged => {
                bail!(
                    "This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."
                )
            }
            (None, _) => {
                bail!("Tailscale did not report this device's login. Check `tailscale status`.")
            }
        };
        let mut port = port(&serve["port"]);
        match paired {
            Some(paired)
                if paired != host
                    || login.as_deref() != stored_login
                    || operators.is_some_and(|o| o != stored_operators)
                    || self.port.is_some_and(|p| Some(p) != port) =>
            {
                let owner = who(stored_login, stored_operators);
                let paired = address(paired, port.unwrap_or(443));
                bail!(
                    "Already paired: {owner} through {paired}. Run with --off first to change it."
                )
            }
            Some(_) => {}
            None => {
                // Never pair blind: the port choice needs the current Serve config.
                ensure!(
                    serve["binding"] != "unknown",
                    "Could not read Tailscale Serve. Run `tailscale serve status`."
                );
                let chosen = match self.port {
                    Some(p) if used.contains(&p) => {
                        bail!("Port {p} already serves something else. Choose another --port.")
                    }
                    Some(p) => p,
                    None => {
                        port.context("No free HTTPS port for Serve. Run again with --port N.")?
                    }
                };
                port = Some(chosen);
                let address = address(&host, chosen);
                let terminal = std::io::stdin().is_terminal();
                // Without a terminal every choice comes from the flags.
                let decided = match operators {
                    Some(choice) => Some(choice),
                    None if !server => Some(false),
                    None if self.yes => Some(true),
                    None => None,
                };
                ensure!(
                    decided.is_some() || terminal,
                    "Run again with --yes to give devices tagged {OPERATOR_TAG} full owner access through {address}."
                );
                if pick_one && decided == Some(false) && !terminal {
                    let port = self
                        .port
                        .map(|p| format!(" --port {p}"))
                        .unwrap_or_default();
                    let commands = logins.iter().map(|login| {
                        format!("  ./scripts/subfloor cli tailnet --owner {login}{port} --yes")
                    });
                    bail!(
                        "Tailnet logins: {}.\nTo give one full owner access, run:\n{}",
                        logins.join(", "),
                        commands.collect::<Vec<_>>().join("\n")
                    )
                }
                if chosen != 443 && used.contains(&443) {
                    println!("Port 443 is in use here, so Subfloor will use https://{address}");
                }
                let operators = match decided {
                    Some(choice) => choice,
                    None => ask(&format!(
                        "Give devices tagged {OPERATOR_TAG} full owner access through {address}?"
                    ))?,
                };
                let mut login = login;
                let picked = pick_one
                    && (!operators
                        || (terminal
                            && !self.yes
                            && ask("Also give a Tailscale login access, for a phone?")?));
                if picked {
                    login = Some(pick(&logins)?);
                }
                match &login {
                    None if !operators => bail!(
                        "This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."
                    ),
                    // A login picked from a list is always confirmed, even with --yes.
                    Some(login) if !self.yes || picked => {
                        ensure!(
                            terminal,
                            "Run again with --yes to give {login} full owner access through {address}."
                        );
                        confirm(&address, login)?;
                    }
                    _ => {}
                }
                request(
                    client
                        .post(format!("{base}/connections/serve"))
                        .json(&json!({
                            "enable":true,"host":host,"login":login.as_deref().unwrap_or(""),
                            "port":chosen,"operators":operators
                        })),
                )
                .await?;
                println!(
                    "Paired {address} with {}.",
                    who(login.as_deref(), operators)
                );
                serve = serve_state(client, base).await?;
            }
        }
        let port = port.unwrap_or(443);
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
            route(target, port).await?;
            routed = true;
            serve = serve_state(client, base).await?;
            ensure!(
                serve["binding"] == "connected",
                "Tailscale accepted the route but it is not active. Run `tailscale serve status`."
            );
        }
        println!("Open https://{}", address(&host, port));
        if routed {
            println!("The first visit can take a minute while Tailscale gets a certificate.");
        }
        Ok(())
    }
}
