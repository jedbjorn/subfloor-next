//! Pair this server with its Tailscale login and route Serve to the server's
//! loopback proxy port, from the terminal. The server runs the same pairing
//! checks as the app's Pair Tailscale button: this only reads the signed-in
//! device from the server, asks the owner to confirm it and posts it back. A
//! tagged device has no user login, so the owner picks theirs from the
//! tailnet's users (or names it with --owner); only this local connection can
//! do that, and the server stores it like any other pairing. On a machine
//! tagged tag:sf-server it first offers owner access to devices tagged
//! tag:sf-operator; a login is then optional, for a phone.
//! Every choice has a flag. Without a terminal a missing choice stops the
//! command with exit code 3 and one line naming the flag; nothing that grants
//! access is ever guessed. The route comes before the pairing, and an
//! unpaired route refuses every visit, so a failure leaves nothing half paired.
//! Serve uses 443 when it is free, else the first free port from 39443; other
//! routes stay exactly as they were. `--port N` on a paired server moves it.
//! `--operators`, `--no-operators`, `--owner` and `--no-owner` on a paired
//! server change who has access in place: the address, port and route stay.
use super::{Client, Context, Result, Value, json, request};
use anyhow::{bail, ensure};
use std::{
    fmt,
    io::{IsTerminal, Write},
    os::unix::fs::MetadataExt,
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

#[derive(clap::Args)]
pub(super) struct Command {
    /// Confirm without asking: give this login full owner access
    #[arg(long, short)]
    yes: bool,
    /// Your Tailscale login, for a tagged server (listed to pick from when left out).
    /// On a paired server this sets or replaces the owner login.
    #[arg(long, value_name = "LOGIN", conflicts_with_all = ["off", "no_owner"])]
    owner: Option<String>,
    /// Remove the owner login (devices tagged tag:sf-operator then stay the only access)
    #[arg(long, conflicts_with = "off")]
    no_owner: bool,
    /// HTTPS port for Serve: 443 when free, else the first free one from 39443.
    /// On a paired server this moves its route to N.
    #[arg(long, value_name = "N", conflicts_with = "off",
          value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,
    /// Give devices tagged tag:sf-operator full owner access (needs tag:sf-server here)
    #[arg(long, conflicts_with_all = ["off", "no_operators"])]
    operators: bool,
    /// Do not give devices tagged tag:sf-operator access
    #[arg(long, conflicts_with = "off")]
    no_operators: bool,
    /// Turn remote access off (the pairing and this server's own routes are removed)
    #[arg(long)]
    off: bool,
    /// Show what would change and change nothing; choices come from the flags
    #[arg(long, conflicts_with = "off")]
    dry_run: bool,
    /// Lines to print just before the address (setup's closing lines)
    #[arg(long, value_name = "LINE", conflicts_with = "off", hide = true)]
    note: Vec<String>,
}

const OPERATOR_TAG: &str = "tag:sf-operator";

/// Why the command stopped, as its exit code, for setup and agents.
#[derive(Debug)]
pub(super) enum Stop {
    /// A choice was not given or was declined (3): the line names the flag.
    Choice(String),
    /// Root is needed and sudo is missing or refused (4): the line names the command.
    Root(String),
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (Self::Choice(line) | Self::Root(line)) = self;
        f.write_str(line)
    }
}

impl std::error::Error for Stop {}

/// 3 for a missing choice, 4 for root, 1 for anything else.
pub(super) fn code(error: &anyhow::Error) -> i32 {
    match error.downcast_ref::<Stop>() {
        Some(Stop::Choice(_)) => 3,
        Some(Stop::Root(_)) => 4,
        None => 1,
    }
}

fn choice(line: String) -> anyhow::Error {
    Stop::Choice(line).into()
}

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
    if !ask(&format!(
        "Give {login} full owner access through {address}?"
    ))? {
        return Err(choice("Stopped. Nothing changed.".into()));
    }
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

fn tailscale_binary() -> PathBuf {
    std::env::var_os("SF_TAILSCALE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| "/usr/bin/tailscale".into())
}

/// One argument as a shell reads it, quoted only when it has to be.
fn shell(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

fn shown(args: &[String]) -> String {
    let args: Vec<String> = args.iter().map(|a| shell(a)).collect();
    format!("tailscale {}", args.join(" "))
}

fn root() -> bool {
    std::fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0)
}

/// Tailscale refuses Serve changes from a user who is not its operator.
fn denied(said: &str) -> bool {
    let said = said.to_ascii_lowercase();
    [
        "access denied",
        "must be root",
        "permission denied",
        "unauthorized",
    ]
    .iter()
    .any(|word| said.contains(word))
}

/// Runs `tailscale ARGS`, returning its exit status and everything it said.
async fn run(sudo: bool, args: &[String]) -> Result<(bool, String)> {
    let binary = tailscale_binary();
    ensure!(
        binary.is_file(),
        "Tailscale is not at {}. Set SF_TAILSCALE to its full path.",
        binary.display()
    );
    let terminal = std::io::stdin().is_terminal();
    let mut command = if sudo {
        let mut command = tokio::process::Command::new("sudo");
        if !terminal {
            command.arg("-n");
        }
        command.arg("--").arg(&binary);
        command
    } else {
        tokio::process::Command::new(&binary)
    };
    // sudo asks for a password on the terminal itself, not on these pipes.
    let child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(e) if sudo && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((false, "sudo: sudo is not installed".into()));
        }
        Err(e) => return Err(e.into()),
    };
    let wait = Duration::from_secs(if sudo && terminal { 180 } else { 20 });
    let out = tokio::time::timeout(wait, child.wait_with_output())
        .await
        .map_err(|_| {
            anyhow::anyhow!("Tailscale did not answer. Run `tailscale serve status`.")
        })??;
    let said = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    Ok((out.status.success(), said))
}

/// Runs one `tailscale serve` change. As Tailscale's operator user no root is
/// needed; otherwise it says so and runs the same command once through sudo.
/// `left` says what a refusal leaves, `again` whether to run this again after.
async fn change(args: &[String], left: &str, again: bool) -> Result<()> {
    let line = shown(args);
    let (done, said) = if root() {
        run(false, args).await?
    } else {
        match run(false, args).await? {
            (false, said) if denied(&said) => {
                let user = std::env::var("USER").unwrap_or_else(|_| "$USER".into());
                println!("Tailscale needs root for this: running sudo {line}");
                println!("Tip: sudo tailscale set --operator={user} lets you skip sudo next time.");
                std::io::stdout().flush()?;
                run(true, args).await?
            }
            done => done,
        }
    };
    if done {
        return Ok(());
    }
    let then = if again { ", then run this again" } else { "" };
    if let Some(why) = said.lines().find_map(|l| l.trim().strip_prefix("sudo: ")) {
        return Err(Stop::Root(format!(
            "sudo refused ({why}), so {left}: run `sudo {line}` yourself{then}."
        ))
        .into());
    }
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    if said.is_empty() {
        bail!("Tailscale refused `{line}`, so {left}.");
    }
    bail!("Tailscale refused, so {left}: {said}")
}

fn route(target: &str, port: u16) -> Vec<String> {
    let mut args = vec!["serve".to_owned(), "--bg".to_owned()];
    if port != 443 {
        args.push(format!("--https={port}"));
    }
    args.push(target.to_owned());
    args
}

/// `off` on one port leaves every other route alone.
fn unroute(port: u16) -> Vec<String> {
    vec!["serve".into(), format!("--https={port}"), "off".into()]
}

/// Turns remote access off, then removes this server's own routes.
async fn off(client: &Client, base: &str, serve: &Value) -> Result<()> {
    let mut own: Vec<u16> = serve["legacy"]
        .as_array()
        .map(|ports| ports.iter().filter_map(port).collect())
        .unwrap_or_default();
    if matches!(serve["binding"].as_str(), Some("connected" | "legacy"))
        && let Some(p) = port(&serve["port"])
    {
        own.push(p);
    }
    own.sort_unstable();
    own.dedup();
    match serve["access"]["host"].as_str() {
        Some(paired) => {
            request(
                client
                    .post(format!("{base}/connections/serve"))
                    .json(&json!({"enable":false,"host":paired})),
            )
            .await?;
            println!("Remote access is off.");
        }
        None => println!("Remote access is already off."),
    }
    for port in own {
        change(
            &unroute(port),
            &format!("its route on port {port} stays and refuses every visit"),
            false,
        )
        .await?;
        println!("Removed Subfloor's Serve route on port {port}.");
    }
    Ok(())
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let serve = serve_state(client, base).await?;
        if serve["managed"] == true {
            bail!("The host settings SF_TAILNET_HOST and SF_OWNER manage this pairing.");
        }
        if self.off {
            return off(client, base, &serve).await;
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
        let terminal = std::io::stdin().is_terminal() && !self.dry_run;
        let tagged_hint = || {
            choice(
                "This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."
                    .into(),
            )
        };
        if self.no_owner && pairing && !(tagged && server && operators != Some(false)) {
            bail!("Without a login, --no-owner needs --operators on a tag:sf-server device.");
        }
        let mut pick_one = false;
        let login = match (device["login"].as_str(), &named) {
            _ if self.no_owner && pairing => None,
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
                pick_one = !logins.is_empty() && !self.no_owner;
                None
            }
            (None, None) if tagged => return Err(tagged_hint()),
            (None, _) => {
                bail!("Tailscale did not report this device's login. Check `tailscale status`.")
            }
        };
        let current = port(&serve["port"]);
        // The pairing to post: a new one, or the same one on another port.
        let mut post: Option<(Option<String>, bool)> = None;
        let mut moved_from = None;
        // Whether this run pairs or moves, so it says which port Subfloor uses.
        let mut fresh = false;
        // What an access change reports, one line each.
        let mut lines: Vec<String> = vec![];
        let chosen = match paired {
            Some(paired) if paired != host => {
                let owner = who(stored_login, stored_operators);
                let paired = address(paired, current.unwrap_or(443));
                bail!(
                    "Already paired: {owner} through {paired}. Run with --off first to change it."
                )
            }
            Some(_) => {
                let chosen = match self.port {
                    Some(p) if Some(p) != current => {
                        if used.contains(&p) {
                            bail!("Port {p} already serves something else. Choose another --port.");
                        }
                        moved_from = current;
                        fresh = true;
                        p
                    }
                    _ => current.unwrap_or(443),
                };
                let wanted_login = if self.no_owner {
                    None
                } else {
                    named.clone().or_else(|| stored_login.map(String::from))
                };
                let wanted_operators = operators.unwrap_or(stored_operators);
                let (mut give, mut take) = (vec![], vec![]);
                let (mut done, mut will) = (vec![], vec![]);
                if wanted_operators != stored_operators {
                    let (name, now) = if wanted_operators {
                        give.push(format!("devices tagged {OPERATOR_TAG}"));
                        ("Added", "add")
                    } else {
                        take.push(format!("devices tagged {OPERATOR_TAG}"));
                        ("Removed", "remove")
                    };
                    done.push(format!("{name} devices tagged {OPERATOR_TAG}."));
                    will.push(format!("Will {now} devices tagged {OPERATOR_TAG}."));
                }
                if wanted_login.as_deref() != stored_login {
                    if let Some(login) = &wanted_login {
                        give.push(login.clone());
                        done.push(format!("Owner login is now {login}."));
                        will.push(format!("Will make {login} the owner login."));
                    }
                    if let Some(old) = stored_login
                        && wanted_login.is_none()
                    {
                        done.push(format!("Removed the owner login {old}."));
                        will.push(format!("Will remove the owner login {old}."));
                    }
                    if let Some(old) = stored_login {
                        take.push(old.to_owned());
                    }
                }
                if wanted_login.is_none() && !wanted_operators {
                    bail!("That would leave no access. Use --off to turn remote access off.");
                }
                if !done.is_empty() {
                    let address = address(&host, chosen);
                    let mut action = String::new();
                    if !give.is_empty() {
                        action = format!(
                            "give {} full owner access through {address}",
                            give.join(" and ")
                        );
                    }
                    if !take.is_empty() {
                        let removal = format!("remove access for {}", take.join(" and "));
                        action = if action.is_empty() {
                            format!("{removal} through {address}")
                        } else {
                            format!("{action} and {removal}")
                        };
                    }
                    if !self.dry_run && !self.yes {
                        if !terminal {
                            return Err(choice(format!("Run again with --yes to {action}.")));
                        }
                        let question = format!("{}{}", action[..1].to_uppercase(), &action[1..]);
                        if !ask(&format!("{question}?"))? {
                            return Err(choice("Stopped. Nothing changed.".into()));
                        }
                    }
                    post = Some((wanted_login, wanted_operators));
                    lines = if self.dry_run { will } else { done };
                } else if moved_from.is_some() {
                    post = Some((stored_login.map(String::from), stored_operators));
                }
                chosen
            }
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
                        current.context("No free HTTPS port for Serve. Run again with --port N.")?
                    }
                };
                let address = address(&host, chosen);
                // Without a terminal every choice comes from the flags; --yes
                // confirms a login but never answers the operator question.
                let decided = match operators {
                    Some(choice) => Some(choice),
                    None if !server => Some(false),
                    None => None,
                };
                if decided.is_none() && !terminal {
                    return Err(choice(format!(
                        "Run again with --operators to give devices tagged {OPERATOR_TAG} full owner access through {address}, or with --no-operators."
                    )));
                }
                if pick_one && decided == Some(false) && !terminal {
                    return Err(choice(format!(
                        "This device is tagged: run again with --owner and your login, one of: {}.",
                        logins.join(", ")
                    )));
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
                    None if !operators => return Err(tagged_hint()),
                    // A login picked from a list is always confirmed, even with --yes.
                    Some(login) if !self.yes || picked => {
                        if !terminal {
                            return Err(choice(format!(
                                "Run again with --yes to give {login} full owner access through {address}."
                            )));
                        }
                        confirm(&address, login)?;
                    }
                    _ => {}
                }
                post = Some((login, operators));
                fresh = true;
                chosen
            }
        };
        let address = address(&host, chosen);
        let will = if self.dry_run { "will use" } else { "uses" };
        if fresh {
            println!("Subfloor {will} HTTPS port {chosen} on this server.");
        }
        let target = serve["route"]
            .as_str()
            .context("The server did not name its Serve route. Update and restart it.")?;
        // The route goes first: an unpaired route refuses every visit.
        let bound = if Some(chosen) == current {
            serve["binding"].as_str().unwrap_or("")
        } else {
            "missing"
        };
        let mut routed = false;
        match bound {
            "connected" => {}
            // "legacy" is this server's route from an earlier version: replaced in place.
            "missing" | "legacy" if self.dry_run => {
                println!("Will run {}", shown(&route(target, chosen)))
            }
            "missing" | "legacy" => {
                let left = if post.is_some() {
                    "nothing changed"
                } else {
                    "the route was not restored"
                };
                change(&route(target, chosen), left, true).await?;
                routed = true;
            }
            "in_use" | "public" => bail!(
                "Tailscale already routes HTTPS here. Check `tailscale serve status`, \
                 then repair or remove that route."
            ),
            _ => bail!("Could not read Tailscale Serve. Run `tailscale serve status`."),
        }
        if let Some((login, operators)) = &post {
            let who = who(login.as_deref(), *operators);
            if self.dry_run {
                match moved_from {
                    Some(old) => println!("Will move Subfloor from port {old} to {chosen}."),
                    None if fresh => println!("Will pair {address} with {who}."),
                    None => {}
                }
                lines.iter().for_each(|line| println!("{line}"));
            } else {
                let saved = request(client.post(format!("{base}/connections/serve")).json(
                    &json!({
                        "enable":true,"host":host,"login":login.as_deref().unwrap_or(""),
                        "port":chosen,"operators":operators
                    }),
                ))
                .await;
                if let Err(error) = saved {
                    if routed {
                        let _ = change(&unroute(chosen), "the new route stays", false).await;
                    }
                    return Err(error);
                }
                match moved_from {
                    Some(old) => println!("Moved Subfloor from port {old} to {chosen}."),
                    None if fresh => println!("Paired {address} with {who}."),
                    None => {}
                }
                lines.iter().for_each(|line| println!("{line}"));
            }
        }
        if self.dry_run {
            println!("Dry run: nothing changed.");
            return Ok(());
        }
        if let Some(old) = moved_from
            && serve["binding"] == "connected"
        {
            change(
                &unroute(old),
                &format!("its old route on port {old} stays and refuses every visit"),
                false,
            )
            .await?;
        }
        if routed {
            let now = serve_state(client, base).await?;
            ensure!(
                now["binding"] == "connected",
                "Tailscale accepted the route but it is not active. Run `tailscale serve status`."
            );
            println!("The first visit can take a minute while Tailscale gets a certificate.");
        }
        self.note.iter().for_each(|line| println!("{line}"));
        println!("Open https://{address}");
        Ok(())
    }
}
