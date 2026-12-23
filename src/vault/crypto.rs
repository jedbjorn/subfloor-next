//! Key file, seal and open, fingerprint. One 32-byte master key per database;
//! sealing, fingerprint and key-id keys are derived from it with distinct labels.
use super::Lock;
use crate::maintenance::private_file;
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

/// Key derivation label. Changing it changes every derived key and key id.
const KDF_LABEL: &[u8] = b"sf-vault-v1";
/// Associated-data label. v2 binds scope, alias and base URL as well.
const AAD_LABEL: &[u8] = b"sf-vault-aad-v2";
pub(super) const KEY_LEN: usize = 32;

/// Derived keys. Holds no copy of the master key.
pub(super) struct Key {
    seal: LessSafeKey,
    fingerprint: hmac::Key,
    id: [u8; 16],
}

/// Everything a sealed value is bound to. Moving a value to another row, kind,
/// version, project, alias or base URL makes it fail to open.
#[derive(Clone, Copy)]
pub(super) struct Binding<'a> {
    pub entry: Uuid,
    pub kind: &'a str,
    pub version: i32,
    pub project: Option<Uuid>,
    pub alias: Option<&'a str>,
    pub base_url: Option<&'a str>,
    /// The member an entry belongs to; None for the server owner.
    pub member: Option<&'a str>,
}

impl Key {
    pub(super) fn from_bytes(master: &[u8]) -> Option<Self> {
        if master.len() != KEY_LEN {
            return None;
        }
        let root = hmac::Key::new(hmac::HMAC_SHA256, master);
        let derive = |purpose: &[u8]| {
            let tag = hmac::sign(&root, &[KDF_LABEL, b" ", purpose].concat());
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

    /// nonce(12) || ciphertext || tag, bound to `at`.
    pub(super) fn seal(&self, at: &Binding, value: &[u8]) -> Option<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut out = Vec::with_capacity(NONCE_LEN + value.len() + 16);
        out.extend_from_slice(&nonce);
        let mut body = value.to_vec();
        self.seal
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(at)),
                &mut body,
            )
            .ok()?;
        out.extend_from_slice(&body);
        body.zeroize();
        Some(out)
    }

    pub(super) fn open(&self, at: &Binding, sealed: &[u8]) -> Option<Zeroizing<String>> {
        if sealed.len() < NONCE_LEN + 16 {
            return None;
        }
        let (nonce, body) = sealed.split_at(NONCE_LEN);
        let mut body = Zeroizing::new(body.to_vec());
        let plain = self
            .seal
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(aad(at)),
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

/// Unambiguous encoding: each field is absent (0) or present (1) with a
/// 32-bit little-endian length prefix, so no two bindings share bytes.
fn aad(at: &Binding) -> Vec<u8> {
    let project = at.project.map(|p| *p.as_bytes());
    let version = (at.version as u32).to_le_bytes();
    let mut out = AAD_LABEL.to_vec();
    for field in [
        Some(&at.entry.as_bytes()[..]),
        Some(at.kind.as_bytes()),
        Some(&version[..]),
        project.as_ref().map(|p| &p[..]),
        at.alias.map(str::as_bytes),
        at.base_url.map(str::as_bytes),
    ] {
        match field {
            None => out.push(0),
            Some(bytes) => {
                out.push(1);
                out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                out.extend_from_slice(bytes);
            }
        }
    }
    // Only when present: the owner's values keep the encoding they had
    // before members could store keys. A further length-prefixed field never
    // equals a shorter binding.
    if let Some(member) = at.member {
        out.push(1);
        out.extend_from_slice(&(member.len() as u32).to_le_bytes());
        out.extend_from_slice(member.as_bytes());
    }
    out
}

/// Read the key file through the private-file checks: absolute canonical path,
/// owner-only parents, no links, our uid, mode 0600, one link, exactly 32 bytes.
/// A failure says why, so a loose but correct file is not mistaken for a lost one.
pub(super) fn load(path: &Path) -> Result<Key, Lock> {
    if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(Lock::Missing);
    }
    // Read more than a key so a wrong size is told apart from a privacy failure.
    let bytes = private_file::read_bytes(path, 64 * 1024)
        .map(Zeroizing::new)
        .ok_or(Lock::NotPrivate)?;
    Key::from_bytes(&bytes).ok_or(Lock::DifferentKey)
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

/// Test hook: directory syncs for this key path fail.
#[cfg(test)]
pub(super) static FAIL_SYNC: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub(super) fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_deref()
        == Some(path)
    {
        return Err(std::io::ErrorKind::Other.into());
    }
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
    let key = load(path).ok();
    if key.is_none() {
        let _ = fs::remove_file(path);
    }
    key
}

/// A fresh key written beside `path`, to be renamed over it once the database
/// agrees. Dropping it without `replace` removes the temporary file.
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
        load(&pending.temp).ok()?;
        Some(pending)
    }

    pub(super) fn id(&self) -> &[u8] {
        self.key.as_ref().map_or(&[], Key::id)
    }

    /// Keep whatever is at the target under `<name>.<stamp>.old` in the same
    /// directory, without ever overwriting an existing file. A hard link keeps
    /// the target in place until `replace`. Returns the kept file's path.
    pub(super) fn keep(&self, stamp: &str) -> std::io::Result<Option<PathBuf>> {
        let name = self
            .target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault.key");
        for n in 0..100 {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            let aside = self
                .target
                .with_file_name(format!("{name}.{stamp}{suffix}.old"));
            match fs::hard_link(&self.target, &aside) {
                Ok(()) => return Ok(Some(aside)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    }

    /// Move the new key over the target. A link at the target is replaced,
    /// never followed. After this returns Ok the file on disk is the new key;
    /// the caller must not keep using the old one, whatever happens next.
    pub(super) fn replace(mut self) -> std::io::Result<Key> {
        fs::rename(&self.temp, &self.target)?;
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

/// Make a kept key file owner-only (0600). Links and directories are left as is.
pub(super) fn privatize(path: &Path) {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    if let Ok(file) = file
        && file.metadata().is_ok_and(|m| m.is_file())
    {
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    fn key(byte: u8) -> Key {
        Key::from_bytes(&[byte; KEY_LEN]).unwrap()
    }

    fn at(entry: Uuid) -> Binding<'static> {
        Binding {
            entry,
            kind: "custom",
            version: 1,
            project: None,
            alias: None,
            base_url: None,
            member: None,
        }
    }

    #[test]
    fn seal_roundtrip_and_binding() {
        let k = key(1);
        let id = Uuid::new_v4();
        let b = at(id);
        let sealed = k.seal(&b, b"sk-test-roundtrip").unwrap();
        assert!(!sealed.windows(9).any(|w| w == b"sk-test-r"));
        assert_eq!(k.open(&b, &sealed).unwrap().as_str(), "sk-test-roundtrip");
        // Same value seals differently each time.
        assert_ne!(sealed, k.seal(&b, b"sk-test-roundtrip").unwrap());
        // Moved to another row, kind, version, scope, alias or base URL, or
        // opened with another key.
        let project = Some(Uuid::new_v4());
        for moved in [
            Binding {
                entry: Uuid::new_v4(),
                ..b
            },
            Binding {
                kind: "cloudflare",
                ..b
            },
            Binding { version: 2, ..b },
            Binding { project, ..b },
            Binding {
                alias: Some("x"),
                ..b
            },
            Binding {
                alias: Some(""),
                ..b
            },
            Binding {
                base_url: Some("https://evil.example.test/v1"),
                ..b
            },
            Binding {
                member: Some("tester@example.com"),
                ..b
            },
        ] {
            assert!(k.open(&moved, &sealed).is_none());
        }
        assert!(key(2).open(&b, &sealed).is_none());
        // A member's value opens as theirs only, not as the owner's.
        let mine = Binding {
            member: Some("tester@example.com"),
            ..b
        };
        let theirs = k.seal(&mine, b"sk-test-mine").unwrap();
        assert_eq!(k.open(&mine, &theirs).unwrap().as_str(), "sk-test-mine");
        for member in [None, Some("tester2@example.com")] {
            assert!(k.open(&Binding { member, ..b }, &theirs).is_none());
        }
        // Scoped and aliased values open only under their own binding.
        let scoped = Binding {
            kind: "openai-compatible",
            project,
            alias: Some("local-llm"),
            base_url: Some("https://llm.example.test/v1"),
            ..b
        };
        let sealed2 = k.seal(&scoped, b"sk-test-scoped").unwrap();
        assert_eq!(
            k.open(&scoped, &sealed2).unwrap().as_str(),
            "sk-test-scoped"
        );
        for moved in [
            Binding {
                project: None,
                ..scoped
            },
            Binding {
                project: Some(Uuid::new_v4()),
                ..scoped
            },
            Binding {
                alias: Some("local-llm2"),
                ..scoped
            },
            Binding {
                base_url: Some("https://llm.example.test/v2"),
                ..scoped
            },
            // Field boundaries cannot shift between alias and base URL.
            Binding {
                alias: Some("local-llmh"),
                base_url: Some("ttps://llm.example.test/v1"),
                ..scoped
            },
        ] {
            assert!(k.open(&moved, &sealed2).is_none());
        }
        // Any flipped byte, including the nonce and tag, fails.
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 0x40;
            assert!(k.open(&b, &bad).is_none(), "byte {i}");
        }
        assert!(k.open(&b, &sealed[..sealed.len() - 1]).is_none());
        assert!(k.open(&b, &sealed[..20]).is_none());
        assert!(k.open(&b, &[]).is_none());
    }

    #[test]
    fn aad_fields_are_unambiguous() {
        let id = Uuid::nil();
        let b = at(id);
        let pairs = [
            (
                Binding {
                    alias: Some("ab"),
                    base_url: Some("c"),
                    ..b
                },
                Binding {
                    alias: Some("a"),
                    base_url: Some("bc"),
                    ..b
                },
            ),
            (
                Binding { alias: None, ..b },
                Binding {
                    alias: Some(""),
                    ..b
                },
            ),
            (
                Binding {
                    alias: Some("x"),
                    base_url: None,
                    ..b
                },
                Binding {
                    alias: None,
                    base_url: Some("x"),
                    ..b
                },
            ),
        ];
        for (x, y) in pairs {
            assert_ne!(aad(&x), aad(&y));
        }
        assert!(aad(&b).starts_with(AAD_LABEL));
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
        assert!(matches!(load(&path), Err(Lock::Missing)));
        let made = create(&path).unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, 0o600);
        assert_eq!(meta.len(), 32);
        assert_eq!(load(&path).ok().unwrap().id(), made.id());
        // Never replaces an existing file.
        assert!(create(&path).is_none());
        assert_eq!(load(&path).ok().unwrap().id(), made.id());

        // Relative or non-canonical paths.
        assert!(matches!(load(Path::new("vault.key")), Err(Lock::Missing)));
        assert!(matches!(
            load(&dir.join(".").join("vault.key")),
            Err(Lock::NotPrivate)
        ));

        // Group or world readable, or not writable by the owner: not private,
        // which is a different remedy from a missing or foreign key.
        for mode in [0o644, 0o640, 0o604, 0o400, 0o700] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(matches!(load(&path), Err(Lock::NotPrivate)), "{mode:o}");
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load(&path).is_ok());

        // Symlink to a valid key, and a dangling symlink.
        let link = dir.join("link.key");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(matches!(load(&link), Err(Lock::NotPrivate)));
        let dangling = dir.join("dangling.key");
        std::os::unix::fs::symlink(dir.join("nowhere"), &dangling).unwrap();
        assert!(matches!(load(&dangling), Err(Lock::NotPrivate)));

        // Hard link: two names for the key.
        let hard = dir.join("hard.key");
        fs::hard_link(&path, &hard).unwrap();
        assert!(matches!(load(&path), Err(Lock::NotPrivate)));
        assert!(matches!(load(&hard), Err(Lock::NotPrivate)));
        fs::remove_file(&hard).unwrap();
        assert!(load(&path).is_ok());

        // Wrong sizes are not this vault's key, whatever their permissions.
        for size in [0, 16, 31, 33, 64] {
            let other = dir.join(format!("size-{size}.key"));
            write_new(&other, &vec![7; size]).unwrap();
            assert!(matches!(load(&other), Err(Lock::DifferentKey)), "{size}");
        }

        // Parent writable by others.
        let open = dir.join("shared");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(create(&open.join("vault.key")).is_none());
        assert!(!open.join("vault.key").exists());
        let inside = dir.join("private");
        fs::create_dir(&inside).unwrap();
        create(&inside.join("vault.key")).unwrap();
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(
            load(&inside.join("vault.key")),
            Err(Lock::NotPrivate)
        ));
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(load(&inside.join("vault.key")).is_ok());

        // A directory where the file should be.
        assert!(matches!(load(&open), Err(Lock::NotPrivate)));
    }

    // The uid check itself (a file owned by someone else at mode 0600) needs a
    // second account or root to set up, so it has no unit test here; the
    // check is `meta.uid() != uid` in maintenance/private_file.rs `open`.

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
        assert_eq!(load(&path).ok().unwrap().id(), first.id());
        let next = Pending::new(&path).unwrap();
        let id = next.id().to_vec();
        assert_eq!(next.replace().unwrap().id(), &id[..]);
        assert_eq!(load(&path).ok().unwrap().id(), &id[..]);
        assert_ne!(&id[..], first.id());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn keep_never_overwrites_and_privatizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("vault.key");
        // Nothing to keep when the target is missing.
        let pending = Pending::new(&path).unwrap();
        assert!(pending.keep("20261221T000000Z").unwrap().is_none());
        drop(pending);
        let first = create(&path).unwrap();
        let before = fs::read(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let pending = Pending::new(&path).unwrap();
        let kept = pending.keep("20261221T000000Z").unwrap().unwrap();
        assert!(kept.ends_with("vault.key.20261221T000000Z.old"));
        // A second keep in the same second never overwrites the first.
        let again = pending.keep("20261221T000000Z").unwrap().unwrap();
        assert!(again.ends_with("vault.key.20261221T000000Z-1.old"));
        fs::remove_file(&again).unwrap();
        let fresh = pending.replace().unwrap();
        privatize(&kept);
        assert_eq!(fs::read(&kept).unwrap(), before);
        let meta = fs::symlink_metadata(&kept).unwrap();
        assert_eq!(
            (meta.permissions().mode() & 0o7777, meta.nlink()),
            (0o600, 1)
        );
        assert_eq!(load(&kept).ok().unwrap().id(), first.id());
        assert_eq!(load(&path).ok().unwrap().id(), fresh.id());
        // A kept symlink stays a symlink; its target is not touched.
        let target = path.with_file_name("elsewhere");
        fs::write(&target, b"x").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        let link = path.with_file_name("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        privatize(&link);
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
}
