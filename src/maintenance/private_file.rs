//! Shared file checks for the host's private maintenance profiles.
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, Metadata},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

// Bind the exact installation, including a reinstalled file with identical
// contents. Preserve the byte order used for existing notification pins.
fn bind(hash: &mut Sha256, meta: Metadata) {
    for n in [
        meta.dev(),
        meta.ino(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
    ] {
        hash.update(n.to_le_bytes());
    }
}

// Reject links and directories writable by anyone other than the service
// account or root. A sticky system temp root is safe.
fn open(path: &Path) -> Option<(File, Metadata)> {
    // SAFETY: geteuid has no arguments or preconditions.
    let uid = unsafe { libc::geteuid() };
    if !path.is_absolute()
        || path.canonicalize().ok()?.as_os_str() != path.as_os_str()
        || !path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let root = std::fs::metadata("/").ok()?.uid();
    for parent in path.parent()?.ancestors() {
        let meta = parent.symlink_metadata().ok()?;
        let system = meta.uid() == 0
            || (meta.uid() == root && matches!(parent.to_str(), Some("/" | "/tmp")));
        if !meta.is_dir()
            || (!system && meta.uid() != uid)
            || (meta.mode() & 0o022 != 0 && !(system && meta.mode() & 0o1000 != 0))
        {
            return None;
        }
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o7777 != 0o600 || meta.nlink() != 1 {
        return None;
    }
    Some((file, meta))
}

/// Raw contents of a private file of at most `max` bytes, under the same checks.
pub(crate) fn read_bytes(path: &Path, max: usize) -> Option<Vec<u8>> {
    let (file, _) = open(path)?;
    let mut bytes = Vec::with_capacity(max + 1);
    file.take(max as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= max).then_some(bytes)
}

pub(super) fn read<T: DeserializeOwned>(
    path: &Path,
    pairing: Option<&Path>,
) -> Option<(T, Vec<u8>)> {
    let (file, meta) = open(path)?;
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 4096 || bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let profile = serde_json::from_slice(&bytes).ok()?;
    let mut hash = Sha256::new();
    bind(&mut hash, meta);
    if let Some(file) = pairing {
        bind(&mut hash, file.symlink_metadata().ok()?);
    }
    Some((profile, hash.chain_update(bytes).finalize().to_vec()))
}
