//! The programs that connect the host to its machines, `tailscale` and `ssh`,
//! and why a connection never came about: the program on the server failed,
//! the machine said no, or nobody answered. What they print names addresses
//! and accounts, so it goes to the server log only.
use super::process;
use std::{
    path::Path,
    process::ExitStatus,
    sync::{Mutex, PoisonError},
};
use tokio::process::Command;

/// The folder in the server's state directory that Tailscale's client sees as
/// home. `tailscale ssh` does not start without one: it writes the host keys
/// the tailnet vouches for to `.config/tailscale` there, on every connection.
/// Its own folder, so the person's terminal and other servers of this account
/// never rewrite that file under it.
const HOME: &str = "tailscale-home";

/// Tailscale's client, still without arguments.
pub(crate) fn tailscale() -> Command {
    let program = super::dev::program("SF_TAILSCALE", "/usr/bin/tailscale");
    let mut cmd = process::command(&program, Path::new("/"));
    if let Some(state) = process::state() {
        cmd.env("HOME", state.join(HOME));
    }
    cmd
}

/// Why a machine never started what the host sent it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The program on this server failed before it reached the machine.
    Client,
    /// The machine was reached and did not let the host in.
    Refused,
    NoAnswer,
}

/// OpenSSH's words for its own setup going wrong.
const SETUP: &[&str] = &[
    "Bad configuration option",
    "Bad owner or permissions",
    "Can't open user config file",
];
/// Its words for a machine that was reached but not entered. Tailscale's SSH
/// server starts its own with its name.
const DENIED: &[&str] = &[
    "Permission denied",
    "Host key verification failed",
    "onnection refused",
];

impl Fault {
    /// Read from how the client ended. `quiet`: nothing came from the
    /// machine. `said`: the client's error output.
    pub(crate) fn read(status: ExitStatus, quiet: bool, said: &str) -> Self {
        let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
        match status.code() {
            Some(255) if any(SETUP) => Self::Client,
            Some(255) if any(DENIED) || said.lines().any(|l| l.starts_with("tailscale: ")) => {
                Self::Refused
            }
            // `ssh` ends with 255 for every fault of its own, and Tailscale
            // with 1 when it does not get as far as `ssh`.
            Some(255) => Self::NoAnswer,
            None => Self::Client,
            Some(1) if quiet => Self::Client,
            // The account's login shell ended without taking the command.
            Some(_) => Self::Refused,
        }
    }

    /// Note the program's own reason in the server log, once until it changes.
    pub(crate) fn log(self, said: &str) {
        static LAST: Mutex<String> = Mutex::new(String::new());
        let what = match self {
            Self::Client => "could not start",
            Self::Refused => "was refused",
            Self::NoAnswer => "got no answer",
        };
        let said: Vec<_> = said
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let said: String = said.join(" ").chars().take(400).collect();
        let line = format!("A connection to a machine {what}: {said}");
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != line {
            eprintln!("{line}");
            *last = line;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    /// What Tailscale 1.106 and OpenSSH 10.6 print, without the names.
    #[test]
    fn a_failed_client_a_refusal_and_silence_are_told_apart() {
        let read = |code: i32, said| Fault::read(ExitStatus::from_raw(code << 8), true, said);
        for said in [
            "neither $XDG_CONFIG_HOME nor $HOME are defined",
            "no system 'ssh' command found: exec: \"ssh\": executable file not found in $PATH",
            "mkdir /nowhere: permission denied",
        ] {
            assert_eq!(read(1, said), Fault::Client, "{said}");
        }
        for said in [
            "tailscale: tailnet policy does not permit you to SSH as user \"nosuch\"\nConnection closed by UNKNOWN port 65535",
            "No ED25519 host key is known for box.example.ts.net and you have requested strict checking.\nHost key verification failed.",
            "sf-test@box.example.ts.net: Permission denied (publickey).",
            "ssh: connect to host box.example.ts.net port 22: Connection refused",
        ] {
            assert_eq!(read(255, said), Fault::Refused, "{said}");
        }
        for said in [
            "Dial(\"box.example.ts.net.\", 22): unexpected HTTP response: 502 Bad Gateway, dial failure: dial tcp 100.64.0.7:22: i/o timeout\n\nConnection closed by UNKNOWN port 65535",
            "Timeout, server box.example.ts.net not responding.",
            "",
        ] {
            assert_eq!(read(255, said), Fault::NoAnswer, "{said}");
        }
        assert_eq!(
            read(255, "command-line: line 0: Bad configuration option: nope"),
            Fault::Client
        );
        // The machine's own shell spoke, or ended with a code of its own.
        let spoke = Fault::read(ExitStatus::from_raw(1 << 8), false, "");
        assert_eq!((spoke, read(127, "")), (Fault::Refused, Fault::Refused));
    }
}
