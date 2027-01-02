//! The keeper: a small process beside the server that holds the vault's key
//! while the computer runs, so that an update, a restart or a crash of the
//! server does not ask for the password again. `subfloord keep SOCKET`,
//! started only when a password is set.
//!
//! No other program of this account can look into it: it is not dumpable, so
//! the kernel refuses its memory, files and environment to them, and it
//! writes no core dump. The key lies in one locked page. It opens no file,
//! no database and no network.
//!
//! It serves one connection at a time. The server holds that one for its
//! whole life, and everyone else is turned away. The kernel ends it with the
//! server, and the next server gets the key. Its socket is its life: once the
//! file is gone it wipes the key and ends, so removing the state folder is
//! enough to end it.
//!
//! Keeper and server can come from different releases, so the first bytes
//! name the version of what follows. On connecting, the keeper sends
//! `SFKP`, version (2), 1 if it has a key, key id (16), key (32). The server
//! can send a key id and key at any time; the keeper answers with one byte.
use super::{
    crypto::{KEY_LEN, Key},
    memory::{self, Own},
};
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

pub(crate) const ARG: &str = "keep";
/// Hidden from every agent (`runner::confine`), so it is there before any.
pub(crate) const FOLDER: &str = "keeper";
const SOCKET: &str = "key.sock";
const HELLO: &[u8; 6] = b"SFKP\x01\x00";
const ID: usize = 16;
const PAIR: usize = ID + KEY_LEN;
/// How often the keeper looks whether its socket is still there.
const LOOK: Duration = Duration::from_secs(30);

/// A key on its way between the two, with its id.
pub(super) struct Handed(Own<[u8; PAIR]>);

impl Handed {
    pub(super) fn of(key: &Key) -> Option<Self> {
        let mut pair = Own::new([0; PAIR])?;
        pair[..ID].copy_from_slice(key.id());
        pair[ID..].copy_from_slice(key.master());
        Some(Self(pair))
    }

    /// The key, if it is the one `id` names.
    pub(super) fn key(&self, id: &[u8]) -> Option<Own<Key>> {
        (&self.0[..ID] == id)
            .then(|| Key::from_bytes(&self.0[ID..]))
            .flatten()
            .filter(|key| key.id() == id)
    }
}

// ---------------------------------------------------------------------------
// The server's side.

/// Make the folder, private, and say where its socket goes.
pub(crate) fn prepare(state: &Path) -> std::io::Result<PathBuf> {
    let folder = state.join(FOLDER);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    Ok(folder.join(SOCKET))
}

pub(super) struct Keeper {
    socket: PathBuf,
    /// The one connection, held for the life of this server.
    held: Arc<Mutex<Option<UnixStream>>>,
}

impl Keeper {
    pub(super) fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            held: Arc::default(),
        }
    }

    /// The key from the server before this one, if a keeper still has it.
    pub(super) async fn take(&self) -> Option<Handed> {
        let (socket, held) = (self.socket.clone(), self.held.clone());
        tokio::task::spawn_blocking(move || {
            let (stream, key) = connect(&socket)?;
            *held.lock().unwrap_or_else(PoisonError::into_inner) = Some(stream);
            key
        })
        .await
        .ok()
        .flatten()
    }

    /// Hand over the key now in use, to a new keeper if there is none. When
    /// that fails the next start asks for the password.
    pub(super) async fn give(&self, key: Handed) {
        let (socket, held) = (self.socket.clone(), self.held.clone());
        let given = tokio::task::spawn_blocking(move || {
            let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(stream) = held.as_mut()
                && put(stream, &key).is_ok()
            {
                return true;
            }
            *held = None;
            *held = start(&socket, &key);
            held.is_some()
        })
        .await;
        if !given.unwrap_or(false) {
            eprintln!("The vault's keeper could not start: the next start asks for the password.");
        }
    }

    /// Whether the keeper this server holds has ended.
    pub(super) fn lost(&self) -> bool {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.as_ref().is_some_and(hung_up)
    }
}

fn hung_up(stream: &UnixStream) -> bool {
    let mut byte = 0u8;
    // SAFETY: peeks at most one byte into a live buffer, without waiting.
    let got = unsafe {
        libc::recv(
            stream.as_raw_fd(),
            (&raw mut byte).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    got == 0
        || (got < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::WouldBlock)
}

/// The account on the other end.
fn own(stream: &UnixStream) -> bool {
    // SAFETY: getuid has no preconditions.
    crate::auth::peer::account(stream) == Some(unsafe { libc::getuid() })
}

/// Connect and read what the keeper has. Turned away at first is normal: the
/// keeper may still be serving the server that just ended.
fn connect(socket: &Path) -> Option<(UnixStream, Option<Handed>)> {
    for attempt in 0..20 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        // No socket, or nobody behind it: there is no keeper.
        let mut stream = UnixStream::connect(socket).ok()?;
        if !own(&stream)
            || stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .is_err()
        {
            return None;
        }
        let mut head = [0; HELLO.len() + 1];
        if stream.read_exact(&mut head).is_err() {
            continue;
        }
        if head[..HELLO.len()] != HELLO[..] {
            return None;
        }
        let mut key = Handed(Own::new([0; PAIR])?);
        stream.read_exact(&mut key.0[..]).ok()?;
        return Some((stream, (head[HELLO.len()] == 1).then_some(key)));
    }
    None
}

fn put(stream: &mut UnixStream, key: &Handed) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(&key.0[..])?;
    stream.read_exact(&mut [0])
}

/// A new keeper in place of whatever was there, with `key`.
fn start(socket: &Path, key: &Handed) -> Option<UnixStream> {
    // One from another version, or the file a dead one left. A live one ends
    // with its socket.
    let _ = std::fs::remove_file(socket);
    let program = crate::runner::opencode::forwarder()?;
    for way in [with_systemd, alone] {
        if way(&program, socket).is_ok() {
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if let Some((mut stream, _)) = connect(socket) {
                    return put(&mut stream, key).is_ok().then_some(stream);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    None
}

/// As a unit of its own, so that stopping the server's unit leaves it.
fn with_systemd(program: &Path, socket: &Path) -> std::io::Result<()> {
    let mut run = Command::new("systemd-run");
    run.args(["--user", "--collect", "--quiet", "--service-type=exec"])
        .arg(format!(
            "--unit=subfloor-keeper-{}",
            uuid::Uuid::new_v4().simple()
        ))
        .args(["--description=Subfloor Next: holds the vault's key", "--"])
        .arg(program)
        .arg(ARG)
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        // SAFETY: getuid has no preconditions.
        run.env(
            "XDG_RUNTIME_DIR",
            format!("/run/user/{}", unsafe { libc::getuid() }),
        );
    }
    let done = run.status()?;
    done.success()
        .then_some(())
        .ok_or(std::io::ErrorKind::Other.into())
}

/// Without a user manager: in a session of its own, and not this server's
/// child, whose end nobody would wait for.
fn alone(program: &Path, socket: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut run = Command::new(program);
    run.arg(ARG)
        .arg(socket)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only system calls after the fork.
    unsafe {
        run.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            match libc::fork() {
                0 => Ok(()),
                n if n < 0 => Err(std::io::Error::last_os_error()),
                _ => libc::_exit(0),
            }
        });
    }
    run.spawn()?.wait()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The keeper itself.

pub(crate) fn main(args: &[String]) -> i32 {
    // First of all, while there is nothing to see yet.
    // SAFETY: takes plain numbers.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return 1;
    }
    memory::no_core();
    let [socket] = args else { return 2 };
    keep(Path::new(socket), LOOK).map_or(1, |()| 0)
}

fn keep(socket: &Path, look: Duration) -> std::io::Result<()> {
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    let place = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let mine = place(socket.symlink_metadata()?);
    listener.set_nonblocking(true)?;
    let mut key = Own::new([0u8; PAIR]).ok_or(std::io::ErrorKind::OutOfMemory)?;
    let mut has = false;
    let mut server: Option<UnixStream> = None;
    loop {
        // A negative descriptor is skipped.
        let mut waits = [
            listener.as_raw_fd(),
            server.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        ]
        .map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: two live entries.
        unsafe { libc::poll(waits.as_mut_ptr(), 2, look.as_millis() as libc::c_int) };
        if !socket
            .symlink_metadata()
            .is_ok_and(|meta| place(meta) == mine)
        {
            return Ok(());
        }
        // The server's connection first: it may have just ended.
        if let Some(stream) = &mut server
            && waits[1].revents != 0
        {
            // A cut-off key is none: what was there stays.
            let mut next = Own::new([0u8; PAIR]).ok_or(std::io::ErrorKind::OutOfMemory)?;
            if stream.read_exact(&mut next[..]).is_ok() {
                (key, has) = (next, true);
                if stream.write_all(&[1]).is_err() {
                    server = None;
                }
            } else {
                server = None;
            }
        }
        if waits[0].revents != 0
            && let Ok((mut stream, _)) = listener.accept()
            && own(&stream)
            && server.as_ref().is_none_or(hung_up)
        {
            let limit = Some(Duration::from_secs(5));
            let sent = stream
                .set_nonblocking(false)
                .and_then(|()| stream.set_read_timeout(limit))
                .and_then(|()| stream.set_write_timeout(limit))
                .and_then(|()| stream.write_all(HELLO))
                .and_then(|()| stream.write_all(&[u8::from(has)]))
                .and_then(|()| stream.write_all(&key[..]));
            server = sent.is_ok().then_some(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_server_at_a_time_and_the_next_gets_the_key() {
        let scratch = tempfile::tempdir().unwrap();
        let socket = scratch.path().join(SOCKET);
        let keeper = {
            let socket = socket.clone();
            std::thread::spawn(move || keep(&socket, Duration::from_millis(50)))
        };
        let until = Instant::now() + Duration::from_secs(10);
        while !socket.exists() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        let (mut server, none) = connect(&socket).unwrap();
        assert!(none.is_none());
        let key = Key::random().unwrap();
        put(&mut server, &Handed::of(&key).unwrap()).unwrap();
        // Turned away for as long as the server is there, without a byte.
        let mut other = UnixStream::connect(&socket).unwrap();
        assert_eq!(other.read(&mut [0; 64]).unwrap(), 0);
        assert!(connect(&socket).is_none());
        // Half a key changes nothing, and ends nothing.
        server.write_all(&[7; 20]).unwrap();
        drop(server);
        let (next, kept) = connect(&socket).unwrap();
        let kept = kept.unwrap();
        assert_eq!(kept.key(key.id()).unwrap().master(), key.master());
        assert!(kept.key(Key::random().unwrap().id()).is_none());
        assert!(!hung_up(&next));
        // Its socket is its life, whoever still holds on to it.
        std::fs::remove_file(&socket).unwrap();
        keeper.join().unwrap().unwrap();
        // A program that another test starts at this moment holds a copy of
        // the connection until it runs. The real keeper starts none.
        let until = Instant::now() + Duration::from_secs(10);
        while !hung_up(&next) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
