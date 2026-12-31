//! One Subfloor server per computer. The server binds a fixed abstract Unix
//! socket name before any port or the database and holds it while it runs.
//! The kernel releases the name when the process ends, however it ends, so
//! the claim needs no cleanup and never goes stale. Abstract names belong to
//! the network namespace: every user account on the computer shares it, and
//! a container with its own network counts as another computer.
use anyhow::{Result, bail};
use sha2::{Digest, Sha256};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};

pub(crate) const RUNNING: &str = "Subfloor is already running on this computer.";
const DEVICE: &str = "dev.subfloor.server";
/// Development only: test and trial servers beside a real one claim their
/// state directory instead of the computer. Ignored for the account's
/// default state directory.
const SCRATCH: &str = "SF_SCRATCH_SERVER";

/// Held for the server's lifetime; dropping it frees the claim.
pub(crate) struct Claim(#[allow(dead_code)] UnixListener);

pub(crate) fn claim(state: &Path) -> Result<Claim> {
    bind(&name(state, asked(), default_state().as_deref()))
}

pub(crate) fn asked() -> bool {
    std::env::var_os(SCRATCH).is_some_and(|v| v == "1")
}

/// A test or trial server beside the real one, never the default state.
pub(crate) fn is_scratch(state: &Path) -> bool {
    asked() && default_state().is_some_and(|d| d != state)
}

fn bind(name: &str) -> Result<Claim> {
    let address = SocketAddr::from_abstract_name(name)?;
    match UnixListener::bind_addr(&address) {
        Ok(listener) => Ok(Claim(listener)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => bail!(RUNNING),
        Err(e) => Err(e.into()),
    }
}

/// The computer's name, or a scratch name per state directory when asked for
/// and the state is known not to be the default one.
fn name(state: &Path, scratch: bool, default: Option<&Path>) -> String {
    if scratch && default.is_some_and(|d| d != state) {
        let digest = Sha256::digest(state.as_os_str().as_bytes());
        let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
        format!("{DEVICE}/scratch/{hex}")
    } else {
        DEVICE.to_owned()
    }
}

/// The account's own state directory as scripts/env names it by default.
/// The account comes from the system, so a test's HOME cannot hide it.
fn default_state() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").ok()?.uid().to_string();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let home = passwd
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|f| f.len() > 5 && f[2] == uid)
        .map(|f| PathBuf::from(f[5]))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    let path = home.join(".local/state/subfloor-next");
    Some(path.canonicalize().unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_names_only_a_separate_state() {
        let default = Path::new("/home/op/.local/state/subfloor-next");
        let other = Path::new("/tmp/scratch-state");
        assert_eq!(name(other, false, Some(default)), DEVICE);
        assert_eq!(name(default, true, Some(default)), DEVICE);
        assert_eq!(name(other, true, None), DEVICE);
        let scratch = name(other, true, Some(default));
        assert!(scratch.starts_with("dev.subfloor.server/scratch/") && scratch.len() < 100);
        assert_ne!(
            scratch,
            name(Path::new("/tmp/another"), true, Some(default))
        );
        assert_eq!(scratch, name(other, true, Some(default)));
    }

    #[test]
    fn a_second_claim_is_refused_until_the_first_is_dropped() {
        let unique = format!("{DEVICE}/test/{}", uuid::Uuid::new_v4());
        let first = bind(&unique).unwrap();
        assert_eq!(bind(&unique).err().unwrap().to_string(), RUNNING);
        drop(first);
        // Another test may be between fork and exec with a copy of the
        // socket; it closes on exec, so the name frees a moment later.
        let freed = (0..200).any(|_| {
            bind(&unique).is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(freed);
    }
}
