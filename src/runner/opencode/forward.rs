//! The OpenCode sandbox entrypoint. OpenCode runs without a network: this
//! process listens on `127.0.0.1:SANDBOX_PORT` inside the sandbox's own
//! network namespace and copies each accepted connection's bytes, unchanged
//! and in both directions, to the key proxy's unix socket bound into the
//! sandbox. Then it starts OpenCode as its child and exits with its status.
//!
//! It holds no credential, parses nothing and knows nothing about the vault:
//! the proxy checks every request. It uses only blocking std I/O so it never
//! starts the daemon's runtime.
use std::{
    io,
    net::{Shutdown, TcpListener, TcpStream},
    os::unix::{net::UnixStream, process::ExitStatusExt},
    process::Command,
    sync::atomic::{AtomicI32, AtomicUsize, Ordering},
    thread,
};

/// The hidden `subfloord` argument that selects this entrypoint.
pub(crate) const ARG: &str = "opencode-forward";
/// Where the sandbox binds the key proxy's socket.
pub(crate) const SOCKET: &str = "/run/subfloor/proxy.sock";
/// More than OpenCode ever opens at once; each costs two threads.
const MAX_OPEN: usize = 64;

static CHILD: AtomicI32 = AtomicI32::new(0);
static OPEN: AtomicUsize = AtomicUsize::new(0);

extern "C" fn relay_signal(signal: libc::c_int) {
    let pid = CHILD.load(Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: kill is async-signal-safe; pid is our own child.
        unsafe { libc::kill(pid, signal) };
    }
}

/// Copy one direction until EOF, then pass the half-close on so the peer
/// sees the end of a request body or of an SSE stream.
fn pump(mut from: impl io::Read, mut to: impl io::Write, done: impl FnOnce()) {
    let _ = io::copy(&mut from, &mut to);
    done();
}

fn carry(tcp: TcpStream) {
    let Ok(unix) = UnixStream::connect(SOCKET) else {
        // Closing the connection is OpenCode's transport error.
        return;
    };
    let (Ok(tcp_in), Ok(unix_in)) = (tcp.try_clone(), unix.try_clone()) else {
        return;
    };
    let upstream = thread::spawn(move || {
        pump(&tcp_in, &unix, || {
            let _ = unix.shutdown(Shutdown::Write);
        })
    });
    pump(&unix_in, &tcp, || {
        let _ = tcp.shutdown(Shutdown::Write);
    });
    let _ = upstream.join();
}

fn serve(listener: TcpListener) {
    for tcp in listener.incoming().flatten() {
        if OPEN.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let spawned = thread::Builder::new().stack_size(64 * 1024).spawn(move || {
            carry(tcp);
            OPEN.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            OPEN.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// `subfloord opencode-forward <port> -- <program> [args...]`. Returns the
/// process exit code. Errors go to stderr as fixed text.
pub(crate) fn main(args: &[String]) -> i32 {
    let (Some(port), Some("--"), Some(program)) = (
        args.first().and_then(|p| p.parse::<u16>().ok()),
        args.get(1).map(String::as_str),
        args.get(2),
    ) else {
        eprintln!("Subfloor forwarder: usage: opencode-forward <port> -- <program> [args]");
        return 2;
    };
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(_) => {
            eprintln!("Subfloor forwarder: cannot listen on the sandbox loopback.");
            return 1;
        }
    };
    thread::spawn(move || serve(listener));
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: relay_signal only calls kill on a stored pid.
        unsafe { libc::signal(signal, relay_signal as *const () as libc::sighandler_t) };
    }
    let mut child = match Command::new(program).args(&args[3..]).spawn() {
        Ok(c) => c,
        Err(_) => {
            eprintln!("Subfloor forwarder: cannot start OpenCode.");
            return 1;
        }
    };
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    match child.wait() {
        Ok(status) => status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn pump_passes_bytes_and_half_close() {
        let (mut a, b) = UnixStream::pair().unwrap();
        let (c, mut d) = UnixStream::pair().unwrap();
        let worker = thread::spawn(move || {
            pump(&b, &c, || {
                let _ = c.shutdown(Shutdown::Write);
            })
        });
        a.write_all(b"data: one\n\ndata: [DONE]\n\n").unwrap();
        a.shutdown(Shutdown::Write).unwrap();
        let mut got = String::new();
        d.read_to_string(&mut got).unwrap();
        worker.join().unwrap();
        assert_eq!(got, "data: one\n\ndata: [DONE]\n\n");
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert_eq!(main(&[]), 2);
        assert_eq!(main(&["x".into(), "--".into(), "true".into()]), 2);
        assert_eq!(main(&["1".into(), "true".into()]), 2);
    }
}
