//! An owner grants one dedicated dev endpoint by marking a literal Host
//! block. Never ask ssh to interpret the surrounding file on its behalf.
use super::Target;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    net::IpAddr,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const MARK: &str = "# subfloor-dev";
const LIMIT: u64 = 64 * 1024;
const INVALID: &str =
    "Check the subfloor-dev marker and its dedicated Host block in dev_ssh_config.";
const TAILNET: &str =
    "Use tailscale and the device’s full tailnet name in each subfloor-dev marker.";
const PRIVATE: &str =
    "Keep dev_ssh_config as a private 0600 file in the server’s private state directory.";

/// What the owner wrote in dev_ssh_config, then what they approved in the
/// app. An approved entry that is damaged, or repeats a machine, a name or an
/// alias, is not trusted.
pub(crate) fn trusted_targets(state: &Path) -> Result<Vec<Target>> {
    let mut targets = match private(state, &state.join("dev_ssh_config"), true)? {
        Some((body, pin)) => parse(&body, pin)?,
        None => Vec::new(),
    };
    for path in super::approved::files(state) {
        if let Some(target) = approved(state, &path)
            && targets.iter().all(|t| !t.repeats(&target))
        {
            targets.push(target);
        }
    }
    Ok(targets)
}

fn approved(state: &Path, path: &Path) -> Option<Target> {
    let known = super::approved::known_hosts(path);
    let (body, pin) = private(state, path, true).ok()??;
    let (_, key) = private(state, &known, false).ok()??;
    let pin = Sha256::new().chain_update(pin).chain_update(key).finalize();
    let mut found = parse(&body, pin.into()).ok()?;
    let mut target = found.pop().filter(|_| found.is_empty())?;
    target.known_hosts = Some(known);
    Some(target)
}

/// One private file of the server and a mark that changes with it. None when
/// it is not there, or grants nothing where it should be `marked`.
fn private(state: &Path, path: &Path, marked: bool) -> Result<Option<(String, [u8; 32])>> {
    let folder = path.parent().context(PRIVATE)?;
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => bail!(PRIVATE),
    };
    let meta = file.metadata().context(PRIVATE)?;
    ensure!(meta.is_file() && meta.len() <= LIMIT, PRIVATE);
    let mut body = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut body)
        .context(PRIVATE)?;
    ensure!(body.len() <= LIMIT as usize, PRIVATE);
    if marked && !body.lines().any(|line| line.trim_start().starts_with(MARK)) {
        return Ok(None);
    }

    // SAFETY: geteuid has no arguments.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        state.is_absolute()
            && path.canonicalize().context(PRIVATE)?.as_os_str() == path.as_os_str()
            && meta.uid() == uid
            && meta.mode() & 0o7777 == 0o600
            && meta.nlink() == 1,
        PRIVATE
    );
    let root = Path::new("/").metadata().context(PRIVATE)?.uid();
    for dir in folder.ancestors() {
        let d = dir.symlink_metadata().context(PRIVATE)?;
        let system =
            d.uid() == 0 || (d.uid() == root && matches!(dir.to_str(), Some("/" | "/tmp")));
        ensure!(
            d.is_dir()
                && (system || d.uid() == uid)
                && (d.mode() & 0o022 == 0 || (system && d.mode() & 0o1000 != 0)),
            PRIVATE
        );
        if dir == state || dir == folder {
            ensure!(d.uid() == uid && d.mode() & 0o777 == 0o700, PRIVATE);
        }
        // A checkout cannot grant itself access by writing an SSH marker.
        // A sandbox can mount an empty .git directory at the sticky temp root.
        let marker = dir.join(".git");
        match marker.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Ok(m)
                if dir == Path::new("/tmp")
                    && d.mode() & 0o1000 != 0
                    && m.is_dir()
                    && marker.read_dir().context(PRIVATE)?.next().is_none() => {}
            _ => {
                bail!("Keep the server’s trusted dev configuration outside all project checkouts.")
            }
        }
    }

    // Treat reinstalling even identical bytes as a new authorization.
    let mut hash = Sha256::new();
    for n in [
        meta.dev(),
        meta.ino(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
    ] {
        hash.update(n.to_le_bytes());
    }
    let pin = hash.chain_update(body.as_bytes()).finalize().into();
    Ok(Some((body, pin)))
}

fn identifier(s: &str) -> bool {
    s.len() <= 200
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        && !s.to_ascii_lowercase().contains("prod")
        && !s.eq_ignore_ascii_case("localhost")
}

/// A display name an entry can carry.
pub(super) fn label(s: &str) -> bool {
    identifier(s) && s.len() <= 64 && !s.eq_ignore_ascii_case("local")
}

fn host(s: &str) -> bool {
    match s.parse::<IpAddr>() {
        Ok(ip) => !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast(),
        Err(_) => {
            identifier(s)
                && s.bytes().any(|c| c.is_ascii_alphabetic())
                && !s.ends_with('.')
                && !s.contains("..")
        }
    }
}

fn identity_path(s: &str) -> bool {
    s.len() <= 512
        && s.strip_prefix("~/")
            .or_else(|| s.strip_prefix('/'))
            .is_some_and(|p| {
                p.split('/').all(|segment| {
                    !matches!(segment, "" | "." | "..")
                        && segment
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                })
            })
}

pub(super) fn parse(body: &str, pin: [u8; 32]) -> Result<Vec<Target>> {
    let mut targets = Vec::new();
    let mut names = HashSet::new();
    let mut lines = body.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        if !line.starts_with(MARK) {
            if line
                .split_ascii_whitespace()
                .next()
                .is_some_and(|k| k.eq_ignore_ascii_case("host"))
            {
                for name in line.split_ascii_whitespace().skip(1) {
                    ensure!(names.insert(name.to_ascii_lowercase()), INVALID);
                }
            }
            continue;
        }
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        let [
            "#",
            "subfloor-dev",
            runner,
            kind,
            platform,
            address,
            options @ ..,
        ] = words.as_slice()
        else {
            bail!(INVALID);
        };
        let install = options.first() == Some(&"install");
        let name = match &options[usize::from(install)..] {
            [] => None,
            [label] => Some(
                label
                    .strip_prefix("name=")
                    .filter(|s| self::label(s))
                    .context(INVALID)?
                    .to_string(),
            ),
            _ => bail!(INVALID),
        };
        ensure!(!install || *platform == "linux", INVALID);
        // Every dev machine is a tailnet device reached by its tailnet name.
        ensure!(
            *kind == "tailscale"
                && host(address)
                && address.contains(['.', ':'])
                && crate::runner::dev::tailnet_address(address),
            TAILNET
        );
        ensure!(
            identifier(runner) && matches!(*platform, "linux" | "macos" | "windows"),
            INVALID
        );
        let header: Vec<_> = lines
            .next()
            .context(INVALID)?
            .split_ascii_whitespace()
            .collect();
        ensure!(
            header == ["Host", runner] && names.insert(runner.to_ascii_lowercase()),
            INVALID
        );
        let (mut hostname, mut user, mut identity, mut port, mut only) =
            (None, None, None, None, false);
        while let Some(&next) = lines.peek() {
            if next.starts_with(MARK)
                || next
                    .split_ascii_whitespace()
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case("host"))
            {
                break;
            }
            lines.next();
            if next.is_empty() || next.starts_with('#') {
                continue;
            }
            let mut fields = next.split_ascii_whitespace();
            let key = fields.next().context(INVALID)?;
            let value = fields.next().context(INVALID)?;
            ensure!(fields.next().is_none(), INVALID);
            match key.to_ascii_lowercase().as_str() {
                "hostname" if hostname.is_none() && host(value) => hostname = Some(value),
                "user"
                    if user.is_none()
                        && identifier(value)
                        && !matches!(
                            value.to_ascii_lowercase().as_str(),
                            "root" | "administrator" | "0"
                        ) =>
                {
                    user = Some(value)
                }
                "identityfile" if identity.is_none() && identity_path(value) => {
                    identity = Some(value)
                }
                "identitiesonly" if !only && value.eq_ignore_ascii_case("yes") => only = true,
                "port" if port.is_none() => {
                    port = Some(
                        value
                            .parse::<u16>()
                            .ok()
                            .filter(|n| *n != 0)
                            .context(INVALID)?,
                    );
                }
                _ => bail!(INVALID),
            }
        }
        let hostname = hostname.context(INVALID)?;
        ensure!(hostname == *address, TAILNET);
        ensure!(
            targets.len() < 64
                && targets.iter().all(|t: &Target| {
                    !(t.hostname.eq_ignore_ascii_case(hostname)
                        || t.kind == *kind && t.address.eq_ignore_ascii_case(address))
                }),
            INVALID
        );
        let id = Sha256::digest(line.as_bytes());
        targets.push(Target {
            pin,
            name,
            runner: runner.to_string(),
            kind: kind.to_string(),
            platform: platform.to_string(),
            address: address.to_string(),
            hostname: hostname.into(),
            user: user.context(INVALID)?.into(),
            identity: identity.context(INVALID)?.into(),
            port: port.unwrap_or(22),
            known_hosts: None,
            install,
            choice: format!("dev-{}", &format!("{id:x}")[..16]),
        });
    }
    let mut labels = HashSet::new();
    for label in targets.iter().filter_map(|t| t.name.as_ref()) {
        ensure!(
            labels.insert(label.to_ascii_lowercase())
                && !names.contains(&label.to_ascii_lowercase())
                && targets
                    .iter()
                    .all(|t| !t.address.eq_ignore_ascii_case(label)
                        && !t.hostname.eq_ignore_ascii_case(label)),
            INVALID
        );
    }
    Ok(targets)
}
