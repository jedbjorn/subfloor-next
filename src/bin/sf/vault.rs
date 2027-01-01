//! Owner token vault. Values are read from stdin only (a pipe, or a terminal
//! with echo off), never from arguments, and only `reveal` prints one.
use super::{Client, Context, Result, Uuid, Value, code::Code, json, request};
use anyhow::{bail, ensure};
use std::io::{IsTerminal, Read, Write};
use zeroize::Zeroizing;

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// List entries and their status. Never prints values
    List {
        /// Project entries instead of global ones
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Add an entry. Pipe the value on stdin or type it with echo off
    Add {
        name: String,
        /// openai, anthropic, deepseek, ollama-cloud, openai-compatible,
        /// github, brave, tavily, cloudflare or custom
        #[arg(long)]
        kind: String,
        #[arg(long)]
        project: Option<Uuid>,
        #[arg(long, default_value = "")]
        note: String,
        /// OpenCode provider id for an openai-compatible entry
        #[arg(long, requires = "base_url")]
        alias: Option<String>,
        #[arg(long, requires = "alias")]
        base_url: Option<String>,
        /// Model IDs without the provider prefix, e.g. gpt-5,o4-mini
        #[arg(long, value_delimiter = ',')]
        models: Vec<String>,
        #[arg(long, value_name = "YYYY-MM-DD")]
        expires: Option<String>,
        /// Remind you to rotate it this many days after each rotation
        #[arg(long, value_name = "DAYS")]
        remind: Option<i32>,
    },
    /// Replace an entry's value: the one rotate spot. Reads stdin
    Rotate {
        /// Entry name or ID
        entry: String,
        #[arg(long)]
        project: Option<Uuid>,
        /// Change its reminder to this many days after each rotation; 0 for none
        #[arg(long, value_name = "DAYS")]
        remind: Option<i32>,
    },
    /// Check the stored key with its provider. Prints only the outcome
    Test {
        /// Entry name or ID
        entry: String,
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Print a Cloudflare or Other value. Local terminal only
    Reveal {
        entry: String,
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Delete an entry. Local terminal only
    Rm {
        entry: String,
        #[arg(long)]
        project: Option<Uuid>,
    },
    /// Move the server's plaintext OpenCode account.json into the vault and
    /// delete the file. Local terminal only
    Import,
    /// Open the vault with its password after this computer started
    Open,
    /// Password and recovery code are both lost: start a new key with a new
    /// password and drop every stored value. Names and notes stay
    Reset {
        /// Confirm that every value must be pasted again
        #[arg(long)]
        yes: bool,
    },
}

/// Terminal settings to restore if a signal ends the process mid-input.
static SAVED: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();
const SIGNALS: [libc::c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

extern "C" fn restore_and_reraise(sig: libc::c_int) {
    // tcsetattr, signal and raise are async-signal-safe; SAVED is set before
    // the handler is installed and never changes afterwards.
    if let Some(term) = SAVED.get() {
        // SAFETY: restores settings read from fd 0 in `Hidden::new`.
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, term) };
    }
    // SAFETY: back to the default action, then end the process as it would have.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// Restores terminal echo on drop, and on Ctrl-C or another terminating signal.
struct Hidden(libc::termios, [libc::sighandler_t; 4]);

impl Hidden {
    fn new() -> Result<Self> {
        // SAFETY: termios is plain data; tcgetattr fills it for fd 0.
        let mut term: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: fd 0 is a terminal (checked by the caller); term is valid.
        ensure!(
            unsafe { libc::tcgetattr(0, &mut term) } == 0,
            "Could not read terminal settings. Pipe the value instead."
        );
        let saved = term;
        let _ = SAVED.set(saved);
        let mut previous = [libc::SIG_DFL; 4];
        for (slot, sig) in previous.iter_mut().zip(SIGNALS) {
            let handler = restore_and_reraise as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // SAFETY: installs a handler that only calls async-signal-safe functions.
            *slot = unsafe { libc::signal(sig, handler) };
        }
        term.c_lflag &= !libc::ECHO;
        let hidden = Self(saved, previous);
        // SAFETY: term is a valid termios copied from the current settings.
        ensure!(
            unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &term) } == 0,
            "Could not hide input. Pipe the value instead."
        );
        Ok(hidden)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        // SAFETY: restores the settings read in `new`, then the old handlers.
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &self.0) };
        for (handler, sig) in self.1.into_iter().zip(SIGNALS) {
            // SAFETY: reinstalls the handler that was there before `new`.
            unsafe { libc::signal(sig, handler) };
        }
    }
}

fn read_value() -> Result<Zeroizing<String>> {
    read_hidden("Value")
}

fn read_hidden(what: &str) -> Result<Zeroizing<String>> {
    let stdin = std::io::stdin();
    let mut value = Zeroizing::new(String::new());
    if stdin.is_terminal() {
        // Hidden first: it drops what was typed before, and nothing typed at
        // the question may be lost or shown.
        let hidden = Hidden::new()?;
        eprint!("{what} (input hidden): ");
        std::io::stderr().flush()?;
        stdin.read_line(&mut value)?;
        drop(hidden);
        eprintln!();
    } else {
        let mut bytes = Zeroizing::new(Vec::new());
        stdin.lock().take(64 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 64 * 1024, "The value is too long.");
        value.push_str(std::str::from_utf8(&bytes).context("Use UTF-8 text.")?);
    }
    // One trailing line break belongs to the terminal or `echo`, not the value.
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    ensure!(!value.is_empty(), "Pipe the value on stdin or type it.");
    Ok(value)
}

/// A new password, typed twice, and a new recovery code the person has saved.
fn new_password() -> Result<(Zeroizing<String>, Zeroizing<String>)> {
    ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "Run this in a terminal: it shows a recovery code to save."
    );
    let password = read_hidden("New password, at least 16 characters")?;
    ensure!(
        password.chars().count() >= 16,
        "Use at least 16 characters."
    );
    ensure!(
        read_hidden("The same again")? == password,
        "The passwords differ."
    );
    let code = Code::random().context("Could not make a recovery code.")?;
    let code = code.text();
    eprintln!(
        "Recovery code: {}\nIt opens the vault if you forget the password. Keep it away from this computer.",
        code.as_str()
    );
    let group = code.rsplit('-').next().unwrap_or_default();
    eprint!("Type its last group to show that you saved it: ");
    std::io::stderr().flush()?;
    let mut typed = Zeroizing::new(String::new());
    std::io::stdin().read_line(&mut typed)?;
    ensure!(
        typed.trim().eq_ignore_ascii_case(group),
        "That is not the last group. Nothing changed."
    );
    Ok((password, code))
}

/// Where to get a key, for a person typing at a terminal. Never opened here.
fn hint(page: &Value) {
    if let Some(url) = page["url"].as_str() {
        eprintln!("Get a key: {url}");
    }
}

fn listing(project: Option<Uuid>, base: &str) -> String {
    match project {
        Some(id) => format!("{base}/vault?project={id}"),
        None => format!("{base}/vault"),
    }
}

async fn find(client: &Client, base: &str, project: Option<Uuid>, entry: &str) -> Result<Value> {
    let list = request(client.get(listing(project, base)))
        .await?
        .json::<Value>()
        .await?;
    let found: Vec<_> = list["entries"]
        .as_array()
        .context("Vault unavailable")?
        .iter()
        .filter(|e| {
            e["id"] == entry
                || e["name"]
                    .as_str()
                    .is_some_and(|n| n.to_lowercase() == entry.to_lowercase())
        })
        .cloned()
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] if project.is_none() => {
            bail!("No global entry named {entry}. Add --project for a project entry.")
        }
        [] => bail!("No entry named {entry} in this project."),
        _ => bail!("Several entries match. Use the ID."),
    }
}

impl Command {
    pub(super) async fn execute(self, client: &Client, base: &str) -> Result<()> {
        let body = match self {
            Command::List { project } => {
                let mut list = request(client.get(listing(project, base)))
                    .await?
                    .json::<Value>()
                    .await?;
                if let Some(fields) = list.as_object_mut() {
                    fields.remove("kinds");
                }
                // The fixed remedy for a locked vault, e.g. "Run chmod 600 on it".
                if let Some(message) = list["message"].as_str() {
                    eprintln!("Vault locked: {message}");
                }
                list
            }
            Command::Add {
                name,
                kind,
                project,
                note,
                alias,
                base_url,
                models,
                expires,
                remind,
            } => {
                if std::io::stdin().is_terminal() {
                    let list = request(client.get(listing(project, base)))
                        .await?
                        .json::<Value>()
                        .await?;
                    let mut kinds = list["kinds"].as_array().into_iter().flatten();
                    if let Some(known) = kinds.find(|k| k["kind"] == kind.as_str()) {
                        hint(&known["key_page"]);
                    }
                }
                let value = read_value()?;
                let body = json!({"name":name,"kind":kind,"project_id":project,"note":note,
                    "alias":alias,"base_url":base_url,"models":models,"expires_at":expires,
                    "rotate_days":remind,
                    "value":value.as_str()});
                request(client.post(format!("{base}/vault/entries")).json(&body))
                    .await?
                    .json()
                    .await?
            }
            Command::Rotate {
                entry,
                project,
                remind,
            } => {
                let found = find(client, base, project, &entry).await?;
                if std::io::stdin().is_terminal() {
                    hint(&found["key_page"]);
                }
                let value = read_value()?;
                let body = json!({"version":found["version"],"value":value.as_str(),
                    "rotate_days":remind});
                let mut receipt: Value = request(
                    client
                        .post(format!(
                            "{base}/vault/entries/{}/rotate",
                            found["id"].as_str().unwrap_or("")
                        ))
                        .json(&body),
                )
                .await?
                .json()
                .await?;
                if let Some(old) = receipt["previous_hint"].as_str() {
                    let page = found["key_page"]["url"].as_str();
                    let at = page.map(|url| format!(": {url}")).unwrap_or(".".into());
                    eprintln!("Old key ••{old}: delete it at the provider{at}");
                }
                if let Some(fields) = receipt.as_object_mut() {
                    fields.remove("previous_hint");
                }
                receipt
            }
            Command::Test { entry, project } => {
                let found = find(client, base, project, &entry).await?;
                let id = found["id"].as_str().unwrap_or("");
                request(
                    client
                        .post(format!("{base}/vault/entries/{id}/test"))
                        .json(&json!({})),
                )
                .await?
                .json()
                .await?
            }
            Command::Reveal { entry, project } => {
                let found = find(client, base, project, &entry).await?;
                let id = found["id"].as_str().unwrap_or("");
                let reply: Value = request(
                    client
                        .post(format!("{base}/vault/entries/{id}/reveal"))
                        .json(&json!({})),
                )
                .await?
                .json()
                .await?;
                let value = Zeroizing::new(
                    reply["value"]
                        .as_str()
                        .context("Vault unavailable")?
                        .to_owned(),
                );
                let mut out = std::io::stdout().lock();
                out.write_all(value.as_bytes())?;
                if out.is_terminal() {
                    out.write_all(b"\n")?;
                }
                return Ok(out.flush()?);
            }
            Command::Rm { entry, project } => {
                let found = find(client, base, project, &entry).await?;
                let id = found["id"].as_str().unwrap_or("");
                request(
                    client
                        .post(format!("{base}/vault/entries/{id}/delete"))
                        .json(&json!({"version":found["version"]})),
                )
                .await?
                .json()
                .await?
            }
            Command::Import => {
                let mut receipt: Value =
                    request(client.post(format!("{base}/vault/import")).json(&json!({})))
                        .await?
                        .json()
                        .await?;
                if let Some(message) = receipt["message"].as_str() {
                    eprintln!("{message}");
                }
                if let Some(fields) = receipt.as_object_mut() {
                    fields.remove("message");
                }
                receipt
            }
            Command::Open => {
                let password = read_hidden("Password")?;
                let body = json!({"password":password.as_str()});
                request(client.post(format!("{base}/vault/open")).json(&body))
                    .await?
                    .json()
                    .await?
            }
            Command::Reset { yes } => {
                ensure!(
                    yes,
                    "Every stored value will need to be pasted again. Repeat with --yes."
                );
                let (password, code) = new_password()?;
                let body = json!({"confirm":"reset","password":password.as_str(),
                    "code":code.as_str()});
                let done: Value = request(
                    client.post(format!("{base}/vault/reset")).json(&body),
                )
                .await?
                .json()
                .await?;
                if let Some(kept) = done["kept"].as_str() {
                    eprintln!("The previous key file was kept as {kept} beside the new one.");
                }
                done
            }
        };
        println!("{}", serde_json::to_string_pretty(&body)?);
        Ok(())
    }
}
