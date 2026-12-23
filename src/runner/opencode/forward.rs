//! The entrypoint of OpenCode and research runs. This process listens on one
//! or more loopback ports, inside the sandbox's own network namespace where
//! it has one, and copies each accepted connection's bytes, unchanged and in
//! both directions, to the unix socket
//! paired with that port (the key proxy's by default, the research egress
//! proxy's for research runs). Then it starts the harness as its child and
//! exits with its status.
//!
//! It holds no credential, parses nothing and knows nothing about the vault:
//! the proxy checks every request. It uses only blocking std I/O so it never
//! starts the daemon's runtime.
use std::{
    io,
    net::{Shutdown, TcpListener, TcpStream},
    os::unix::{net::UnixStream, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicI32, AtomicUsize, Ordering},
    thread,
};

/// The hidden `subfloord` argument that selects this entrypoint.
pub(crate) const ARG: &str = "opencode-forward";
/// Where the sandbox binds the key proxy's socket.
pub(crate) const SOCKET: &str = "/run/subfloor/proxy.sock";
/// More than a harness ever opens at once; each costs two threads.
const MAX_OPEN: usize = 64;
/// Port/socket pairs one forwarder relays.
const MAX_PAIRS: usize = 4;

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

fn carry(tcp: TcpStream, socket: &Path) {
    let Ok(unix) = UnixStream::connect(socket) else {
        // Closing the connection is the harness's transport error.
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

fn serve(listener: TcpListener, socket: &'static Path) {
    for tcp in listener.incoming().flatten() {
        if OPEN.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let spawned = thread::Builder::new().stack_size(64 * 1024).spawn(move || {
            carry(tcp, socket);
            OPEN.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            OPEN.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Where the harness finds a port the system chose (`0`).
pub(crate) const URL_ENV: &str = "SF_PROXY_URL";

/// One `<port>` (relayed to `SOCKET`) or `<port>=<absolute socket path>`.
fn pair(arg: &str) -> Option<(u16, &str)> {
    let (port, socket) = arg.split_once('=').unwrap_or((arg, SOCKET));
    let port = port.parse::<u16>().ok()?;
    (socket.starts_with('/') && !socket.contains('\0')).then_some((port, socket))
}

/// Port → socket pairs, then the command.
type Parsed<'a> = (Vec<(u16, &'a str)>, &'a [String]);

/// The pairs before `--`, or None when the arguments are malformed.
fn pairs(args: &[String]) -> Option<Parsed<'_>> {
    let split = args.iter().position(|a| a == "--")?;
    let (head, tail) = (&args[..split], &args[split + 1..]);
    let list: Vec<(u16, &str)> = head.iter().map(|a| pair(a)).collect::<Option<_>>()?;
    let mut ports: Vec<u16> = list.iter().map(|(p, _)| *p).collect();
    ports.sort_unstable();
    ports.dedup();
    let ok = !list.is_empty() && list.len() <= MAX_PAIRS && ports.len() == list.len();
    (ok && !tail.is_empty()).then_some((list, tail))
}

/// `subfloord opencode-forward <port>[=<socket>]... -- <program> [args...]`.
/// A bare port relays to `SOCKET`. Port 0 is any free one, named to the
/// harness in `SF_PROXY_URL`. Returns the process exit code. Errors go
/// to stderr as fixed text.
pub(crate) fn main(args: &[String]) -> i32 {
    let Some((list, command)) = pairs(args) else {
        eprintln!(
            "Subfloor forwarder: usage: opencode-forward <port>[=<socket>]... -- <program> [args]"
        );
        return 2;
    };
    let (program, rest) = (&command[0], &command[1..]);
    let mut harness = Command::new(program);
    harness.args(rest);
    for (port, socket) in list {
        let listener = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => l,
            Err(_) => {
                eprintln!("Subfloor forwarder: cannot listen on the sandbox loopback.");
                return 1;
            }
        };
        if port == 0
            && let Ok(address) = listener.local_addr()
        {
            harness.env(URL_ENV, format!("http://{address}"));
        }
        // The forwarder lives exactly as long as its child: keep the path.
        let socket: &'static Path = Box::leak(PathBuf::from(socket).into_boxed_path());
        thread::spawn(move || serve(listener, socket));
    }
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: relay_signal only calls kill on a stored pid.
        unsafe { libc::signal(signal, relay_signal as *const () as libc::sighandler_t) };
    }
    let mut child = match harness.spawn() {
        Ok(c) => c,
        Err(_) => {
            eprintln!("Subfloor forwarder: cannot start the harness.");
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
        assert_eq!(main(&["1".into(), "--".into()]), 2);
        for bad in ["1=relative.sock", "1=", "70000=/a"] {
            assert_eq!(main(&[bad.into(), "--".into(), "true".into()]), 2, "{bad}");
        }
        assert_eq!(
            main(&["1".into(), "1=/a".into(), "--".into(), "true".into()]),
            2
        );
        let five: Vec<String> = (1..=5)
            .map(|p| format!("{p}=/a"))
            .chain(["--".into(), "true".into()])
            .collect();
        assert_eq!(main(&five), 2);
    }

    #[test]
    fn pairs_default_to_the_key_proxy_socket() {
        let args: Vec<String> = ["4319", "4320=/run/subfloor/egress.sock", "--", "/h/x", "-v"]
            .map(String::from)
            .to_vec();
        let (list, command) = pairs(&args).unwrap();
        assert_eq!(list, [(4319, SOCKET), (4320, "/run/subfloor/egress.sock")]);
        assert_eq!(command, ["/h/x", "-v"]);
    }

    #[test]
    fn each_port_relays_to_its_own_socket() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("egress.sock");
        let unix = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = tcp.local_addr().unwrap().port();
        let socket: &'static Path = Box::leak(path.clone().into_boxed_path());
        thread::spawn(move || serve(tcp, socket));
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .write_all(b"CONNECT example.com:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let (mut peer, _) = unix.accept().unwrap();
        let mut got = String::new();
        peer.read_to_string(&mut got).unwrap();
        assert_eq!(got, "CONNECT example.com:443 HTTP/1.1\r\n\r\n");
        peer.write_all(b"HTTP/1.1 407 x\r\n\r\n").unwrap();
        drop(peer);
        let mut back = String::new();
        client.read_to_string(&mut back).unwrap();
        assert_eq!(back, "HTTP/1.1 407 x\r\n\r\n");
    }
}
