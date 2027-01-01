//! Who is on the other end of a connection to the Serve proxy port. Any
//! local process can connect there and write Serve's headers itself, so the
//! kernel's socket table decides: the peer must belong to the account that
//! runs tailscaled, and never to this server's own, which agents share. A
//! secret in the Serve route would not do: `tailscale serve status` shows it.
//! An agent could still have tailscaled connect for it with a TCP route of
//! its own, so the harness mask hides tailscaled's control socket.
use axum::{extract::connect_info::Connected, serve::IncomingStream};
use std::{
    net::{IpAddr, SocketAddr},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::Path,
    sync::{Once, OnceLock},
};
use tokio::net::TcpListener;

/// The folder of tailscaled's control socket, where the CLI looks for it.
pub(crate) const TAILSCALED: &str = "/run/tailscale";

static ANY: OnceLock<()> = OnceLock::new();

/// Test suites play Serve from the server's own account. Only a scratch
/// server beside the real one takes this, from its own start environment,
/// which no agent of that server can change.
pub(crate) fn configure(state: &Path) {
    if std::env::var_os("SF_TEST_SERVE_PEER").is_some_and(|v| v == "1")
        && crate::instance::is_scratch(state)
    {
        eprintln!("TEST SERVER: any local program may act as Tailscale Serve.");
        let _ = ANY.set(());
    }
}

/// Whether tailscaled made this connection, settled when it is accepted.
#[derive(Clone, Copy)]
pub(crate) struct Serve(pub bool);

impl Connected<IncomingStream<'_, TcpListener>> for Serve {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        if ANY.get().is_some() {
            return Self(true);
        }
        let ours = stream.io().local_addr().ok();
        let owner = ours.and_then(|ours| owner(*stream.remote_addr(), ours));
        // SAFETY: getuid has no preconditions.
        let passed = trusted(owner, tailscaled(), unsafe { libc::getuid() });
        static TOLD: Once = Once::new();
        if !passed {
            TOLD.call_once(|| {
                eprintln!("Serve proxy port: refused a connection that is not from Tailscale.")
            });
        }
        Self(passed)
    }
}

fn trusted(peer: Option<u32>, tailscaled: Option<u32>, own: u32) -> bool {
    peer.is_some() && peer == tailscaled && peer != Some(own)
}

/// The account that owns the connecting socket. A closed socket reads as
/// root's, so one row is not enough: the socket must still be open, the same
/// one, in a second look, which proves the first look's owner was real.
fn owner(peer: SocketAddr, ours: SocketAddr) -> Option<u32> {
    let look = || row(&std::fs::read_to_string("/proc/net/tcp").ok()?, peer, ours);
    let first = look()?;
    (look()? == first).then_some(first.0)
}

/// Owner and inode of the established socket from `local` to `remote`.
fn row(table: &str, local: SocketAddr, remote: SocketAddr) -> Option<(u32, u64)> {
    let hex = |at: SocketAddr| match at.ip() {
        IpAddr::V4(ip) => Some(format!(
            "{:08X}:{:04X}",
            u32::from_ne_bytes(ip.octets()),
            at.port()
        )),
        IpAddr::V6(_) => None,
    };
    let (local, remote) = (hex(local)?, hex(remote)?);
    table.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 || f[1] != local || f[2] != remote || f[3] != "01" {
            return None;
        }
        let inode = f[9].parse().ok().filter(|n| *n != 0)?;
        Some((f[7].parse().ok()?, inode))
    })
}

/// The account tailscaled runs as, from its control socket.
fn tailscaled() -> Option<u32> {
    let socket = UnixStream::connect(Path::new(TAILSCALED).join("tailscaled.sock")).ok()?;
    account(&socket)
}

/// The account of the program on the other end of a Unix socket.
pub(crate) fn account(socket: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the buffer is a live ucred of the length passed beside it.
    let found = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut size,
        )
    };
    (found == 0 && cred.pid != 0).then_some(cred.uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Shutdown, TcpListener, TcpStream};

    #[test]
    fn only_tailscaled_s_account_passes_and_never_our_own() {
        assert!(trusted(Some(0), Some(0), 1000));
        assert!(trusted(Some(998), Some(998), 1000));
        for (peer, daemon) in [
            (Some(1000), Some(0)),
            (Some(1000), Some(1000)),
            (Some(0), Some(998)),
            (Some(0), None),
            (None, Some(0)),
            (None, None),
        ] {
            assert!(!trusted(peer, daemon, 1000), "{peer:?} {daemon:?}");
        }
    }

    #[test]
    fn the_connecting_socket_s_owner_is_read_while_it_is_open() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ours = listener.local_addr().unwrap();
        let client = TcpStream::connect(ours).unwrap();
        let (_held, peer) = listener.accept().unwrap();
        // SAFETY: getuid has no preconditions.
        assert_eq!(owner(peer, ours), Some(unsafe { libc::getuid() }));
        // Sent and closed at once: the kernel would report root here.
        client.shutdown(Shutdown::Write).unwrap();
        drop(client);
        assert_eq!(owner(peer, ours), None);
    }

    #[test]
    fn table_rows_need_both_ends_an_open_state_and_a_live_socket() {
        let table = |state: &str, inode: u32| {
            format!(
                "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
                 0: 0100007F:C350 0100007F:9904 {state} 00000000:00000000 00:00000000 00000000     0        0 {inode} 1\n"
            )
        };
        let (a, b) = (
            "127.0.0.1:50000".parse().unwrap(),
            "127.0.0.1:39172".parse().unwrap(),
        );
        assert_eq!(row(&table("01", 77), a, b), Some((0, 77)));
        assert_eq!(row(&table("01", 77), b, a), None);
        assert_eq!(row(&table("01", 0), a, b), None);
        for state in ["04", "05", "06", "08", "0A"] {
            assert_eq!(row(&table(state, 77), a, b), None, "{state}");
        }
        assert_eq!(
            row(&table("01", 77), "[::1]:50000".parse().unwrap(), b),
            None
        );
    }
}
