//! Key file, seal and open, fingerprint. One 32-byte master key per database;
//! sealing, fingerprint and key-id keys are derived from it with distinct labels.
use crate::maintenance::private_file;
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const LABEL: &[u8] = b"sf-vault-v1";
pub(super) const KEY_LEN: usize = 32;

/// Derived keys. Holds no copy of the master key.
pub(super) struct Key {
    seal: LessSafeKey,
    fingerprint: hmac::Key,
    id: [u8; 16],
}

impl Key {
    pub(super) fn from_bytes(master: &[u8]) -> Option<Self> {
        if master.len() != KEY_LEN {
            return None;
        }
        let root = hmac::Key::new(hmac::HMAC_SHA256, master);
        let derive = |purpose: &[u8]| {
            let tag = hmac::sign(&root, &[LABEL, b" ", purpose].concat());
            Zeroizing::new(tag.as_ref().to_vec())
        };
        let seal = derive(b"seal");
        let fingerprint = derive(b"fingerprint");
        let mut id = [0; 16];
        id.copy_from_slice(&derive(b"key-id")[..16]);
        Some(Self {
            seal: LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &seal).ok()?),
            fingerprint: hmac::Key::new(hmac::HMAC_SHA256, &fingerprint),
            id,
        })
    }

    pub(super) fn id(&self) -> &[u8] {
        &self.id
    }

    /// nonce(12) || ciphertext || tag, bound to the row, kind and value version.
    pub(super) fn seal(
        &self,
        entry: Uuid,
        kind: &str,
        version: i32,
        value: &[u8],
    ) -> Option<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut out = Vec::with_capacity(NONCE_LEN + value.len() + 16);
        out.extend_from_slice(&nonce);
        let mut body = value.to_vec();
        self.seal
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(entry, kind, version)),
                &mut body,
            )
            .ok()?;
        out.extend_from_slice(&body);
        body.zeroize();
        Some(out)
    }

    pub(super) fn open(
        &self,
        entry: Uuid,
        kind: &str,
        version: i32,
        sealed: &[u8],
    ) -> Option<Zeroizing<String>> {
        if sealed.len() < NONCE_LEN + 16 {
            return None;
        }
        let (nonce, body) = sealed.split_at(NONCE_LEN);
        let mut body = Zeroizing::new(body.to_vec());
        let plain = self
            .seal
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(aad(entry, kind, version)),
                &mut body,
            )
            .ok()?;
        let text = std::str::from_utf8(plain).ok()?;
        Some(Zeroizing::new(text.to_owned()))
    }

    /// Keyed and truncated: identifies a value to its owner, useless in a dump.
    pub(super) fn fingerprint(&self, value: &[u8]) -> String {
        hmac::sign(&self.fingerprint, value).as_ref()[..6]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

fn aad(entry: Uuid, kind: &str, version: i32) -> Vec<u8> {
    [
        LABEL,
        entry.as_bytes(),
        kind.as_bytes(),
        &(version as u32).to_le_bytes(),
    ]
    .concat()
}

/// Read the key file through the private-file checks: absolute canonical path,
/// owner-only parents, no links, our uid, mode 0600, one link, exactly 32 bytes.
pub(super) fn load(path: &Path) -> Option<Key> {
    let bytes = Zeroizing::new(private_file::read_bytes(path, KEY_LEN)?);
    Key::from_bytes(&bytes)
}

fn write_new(path: &Path, master: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let written = file.write_all(master).and_then(|_| file.sync_all());
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    File::open(path.parent().unwrap_or(Path::new("/")))?.sync_all()
}

fn random() -> Option<Zeroizing<[u8; KEY_LEN]>> {
    let mut master = Zeroizing::new([0; KEY_LEN]);
    SystemRandom::new().fill(&mut master[..]).ok()?;
    Some(master)
}

/// Create the key file. Never replaces an existing file. The new file must pass
/// the same checks as later reads, otherwise it is removed again.
pub(super) fn create(path: &Path) -> Option<Key> {
    let master = random()?;
    write_new(path, &master[..]).ok()?;
    if sync_dir(path).is_err() {
        let _ = fs::remove_file(path);
        return None;
    }
    let key = load(path);
    if key.is_none() {
        let _ = fs::remove_file(path);
    }
    key
}

/// A fresh key written beside `path`, to be renamed over it once the database
/// agrees. Dropping it without `commit` removes the temporary file.
pub(super) struct Pending {
    temp: PathBuf,
    target: PathBuf,
    key: Option<Key>,
}

impl Pending {
    pub(super) fn new(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let temp = path.with_file_name(format!(".{name}.{}", Uuid::new_v4().simple()));
        let master = random()?;
        write_new(&temp, &master[..]).ok()?;
        let pending = Self {
            key: Some(Key::from_bytes(&master[..])?),
            temp,
            target: path.to_owned(),
        };
        load(&pending.temp)?;
        Some(pending)
    }

    pub(super) fn id(&self) -> &[u8] {
        self.key.as_ref().map_or(&[], Key::id)
    }

    pub(super) fn commit(mut self) -> std::io::Result<Key> {
        // A link at the target is replaced, never followed.
        fs::rename(&self.temp, &self.target)?;
        sync_dir(&self.target)?;
        self.key
            .take()
            .ok_or(std::io::ErrorKind::InvalidData.into())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn key(byte: u8) -> Key {
        Key::from_bytes(&[byte; KEY_LEN]).unwrap()
    }

    #[test]
    fn seal_roundtrip_and_binding() {
        let k = key(1);
        let id = Uuid::new_v4();
        let sealed = k.seal(id, "custom", 1, b"sk-test-roundtrip").unwrap();
        assert!(!sealed.windows(9).any(|w| w == b"sk-test-r"));
        assert_eq!(
            k.open(id, "custom", 1, &sealed).unwrap().as_str(),
            "sk-test-roundtrip"
        );
        // Same value seals differently each time.
        assert_ne!(
            sealed,
            k.seal(id, "custom", 1, b"sk-test-roundtrip").unwrap()
        );
        // Moved to another row, kind or version, or opened with another key.
        assert!(k.open(Uuid::new_v4(), "custom", 1, &sealed).is_none());
        assert!(k.open(id, "cloudflare", 1, &sealed).is_none());
        assert!(k.open(id, "custom", 2, &sealed).is_none());
        assert!(key(2).open(id, "custom", 1, &sealed).is_none());
        // Any flipped byte, including the nonce and tag, fails.
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 0x40;
            assert!(k.open(id, "custom", 1, &bad).is_none(), "byte {i}");
        }
        assert!(
            k.open(id, "custom", 1, &sealed[..sealed.len() - 1])
                .is_none()
        );
        assert!(k.open(id, "custom", 1, &sealed[..20]).is_none());
        assert!(k.open(id, "custom", 1, &[]).is_none());
    }

    #[test]
    fn fingerprint_is_stable_and_keyed() {
        let (a, b) = (key(1), key(2));
        let fp = a.fingerprint(b"sk-test-fingerprint");
        assert_eq!(fp.len(), 12);
        assert!(fp.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(fp, key(1).fingerprint(b"sk-test-fingerprint"));
        assert_ne!(fp, b.fingerprint(b"sk-test-fingerprint"));
        assert_ne!(fp, a.fingerprint(b"sk-test-fingerprinT"));
        assert_eq!(a.id(), key(1).id());
        assert_ne!(a.id(), b.id());
        assert!(Key::from_bytes(&[1; 31]).is_none());
        assert!(Key::from_bytes(&[1; 33]).is_none());
    }

    #[test]
    fn key_file_checks() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        let path = dir.join("vault.key");
        let made = create(&path).unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, 0o600);
        assert_eq!(meta.len(), 32);
        assert_eq!(load(&path).unwrap().id(), made.id());
        // Never replaces an existing file.
        assert!(create(&path).is_none());
        assert_eq!(load(&path).unwrap().id(), made.id());

        // Relative or non-canonical paths.
        assert!(load(Path::new("vault.key")).is_none());
        assert!(load(&dir.join(".").join("vault.key")).is_none());

        // Group or world readable.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(&path).is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        assert!(load(&path).is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load(&path).is_some());

        // Symlink to a valid key.
        let link = dir.join("link.key");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(load(&link).is_none());

        // Hard link: two names for the key.
        let hard = dir.join("hard.key");
        fs::hard_link(&path, &hard).unwrap();
        assert!(load(&path).is_none() && load(&hard).is_none());
        fs::remove_file(&hard).unwrap();
        assert!(load(&path).is_some());

        // Wrong sizes.
        for size in [0, 16, 31, 33, 64] {
            let other = dir.join(format!("size-{size}.key"));
            write_new(&other, &vec![7; size]).unwrap();
            assert!(load(&other).is_none(), "{size}");
        }

        // Parent writable by others.
        let open = dir.join("shared");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(create(&open.join("vault.key")).is_none());
        assert!(!open.join("vault.key").exists());

        // A directory where the file should be.
        assert!(load(&open).is_none());
    }

    #[test]
    fn wrong_owner_is_rejected_when_testable() {
        // Root-owned files exist on every Linux host; reading one as a normal
        // user must fail the uid check even when the mode would match.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        for path in ["/etc/hostname", "/etc/machine-id"] {
            assert!(load(Path::new(path)).is_none());
        }
    }

    #[test]
    fn pending_replaces_only_on_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("vault.key");
        let first = create(&path).unwrap();
        let dropped = Pending::new(&path).unwrap();
        let temp = dropped.temp.clone();
        assert!(temp.exists());
        drop(dropped);
        assert!(!temp.exists());
        assert_eq!(load(&path).unwrap().id(), first.id());
        let next = Pending::new(&path).unwrap();
        let id = next.id().to_vec();
        assert_eq!(next.commit().unwrap().id(), &id[..]);
        assert_eq!(load(&path).unwrap().id(), &id[..]);
        assert_ne!(&id[..], first.id());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
