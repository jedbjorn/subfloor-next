//! Key file, seal and open, fingerprint. One 32-byte master key per database;
//! sealing, fingerprint and key-id keys are derived from it with distinct labels.
//! The file holds the key as it is, or locked with a password (`protected`).
use super::{
    Lock,
    memory::Own,
    protected::{Protected, Unreadable},
};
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

/// The master key and what is derived from it, always in pages of its own.
pub(super) struct Key {
    master: [u8; KEY_LEN],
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
    pub(super) fn from_bytes(bytes: &[u8]) -> Option<Own<Self>> {
        let master: &[u8; KEY_LEN] = bytes.try_into().ok()?;
        let root = hmac::Key::new(hmac::HMAC_SHA256, &master[..]);
        let derive = |purpose: &[u8]| {
            let tag = hmac::sign(&root, &[KDF_LABEL, b" ", purpose].concat());
            Zeroizing::new(tag.as_ref().to_vec())
        };
        let seal = derive(b"seal");
        let fingerprint = derive(b"fingerprint");
        let mut id = [0; 16];
        id.copy_from_slice(&derive(b"key-id")[..16]);
        Own::new(Self {
            master: *master,
            seal: LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &seal).ok()?),
            fingerprint: hmac::Key::new(hmac::HMAC_SHA256, &fingerprint),
            id,
        })
    }

    pub(super) fn random() -> Option<Own<Self>> {
        let mut master = Zeroizing::new([0; KEY_LEN]);
        SystemRandom::new().fill(&mut master[..]).ok()?;
        Self::from_bytes(&master[..])
    }

    /// For the locked key file and the keeper, nothing else.
    pub(super) fn master(&self) -> &[u8] {
        &self.master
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

    /// `seal`, opened again and compared before anyone relies on it.
    pub(super) fn reseal(&self, at: &Binding, value: &str) -> Option<Vec<u8>> {
        let sealed = self.seal(at, value.as_bytes())?;
        (self.open(at, &sealed)?.as_str() == value).then_some(sealed)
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

/// What a private file at the key path holds.
pub(super) enum Found {
    /// The key as it is: whoever reads the file has it.
    Readable(Own<Key>),
    Protected(Box<Protected>),
}

impl Found {
    pub(super) fn id(&self) -> &[u8] {
        match self {
            Self::Readable(key) => key.id(),
            Self::Protected(file) => file.id(),
        }
    }
}

/// Read the key file through the private-file checks: absolute canonical path,
/// owner-only parents, no links, our uid, mode 0600, one link, and exactly one
/// of the two forms. A failure says why, so a loose but correct file is not
/// mistaken for a lost one.
pub(super) fn load(path: &Path) -> Result<Found, Lock> {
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
    match Protected::read(&bytes) {
        Some(Ok(file)) => Ok(Found::Protected(Box::new(file))),
        Some(Err(Unreadable::Newer)) => Err(Lock::Newer),
        Some(Err(Unreadable::Damaged)) => Err(Lock::DifferentKey),
        None => Key::from_bytes(&bytes)
            .map(Found::Readable)
            .ok_or(Lock::DifferentKey),
    }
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

/// Create a readable key file. Never replaces an existing file. The new file
/// must pass the same checks as later reads, otherwise it is removed again.
pub(super) fn create(path: &Path) -> Option<Own<Key>> {
    let key = Key::random()?;
    write_new(path, key.master()).ok()?;
    let made = match sync_dir(path).map(|_| load(path)) {
        Ok(Ok(Found::Readable(key))) => Some(key),
        _ => None,
    };
    if made.is_none() {
        let _ = fs::remove_file(path);
    }
    made
}

/// Where the next key file waits until the database agrees.
pub(super) fn next(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    path.with_file_name(name)
}

/// Write the next key file, on disk with its name before this returns.
pub(super) fn write_next(
    path: &Path,
    file: &Protected,
    current: Option<&[u8]>,
) -> std::io::Result<()> {
    let next = next(path);
    if let Some(id) = current {
        match load(&next) {
            Ok(found) if found.id() == id => return Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(Lock::NotPrivate | Lock::Newer) => {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            _ => {}
        }
    }
    match fs::remove_file(&next) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    write_new(&next, file.bytes())?;
    sync_dir(path).inspect_err(|_| {
        let _ = fs::remove_file(&next);
    })
}

pub(super) enum Settled {
    AsItWas,
    /// The next file is the key file now. `kept` is the one it replaced.
    Moved {
        kept: Option<PathBuf>,
    },
}

/// The database's key id decides which file is the key: the one at `path`, or
/// the next one, which then moves there. If a next file exists but neither
/// file carries the id, only a reset can go ahead. `keep` is the timestamp
/// used to keep the replaced file beside the new one.
pub(super) fn settle(
    path: &Path,
    id: &[u8],
    keep: Option<&str>,
    reset: bool,
) -> std::io::Result<Settled> {
    let next = next(path);
    let carries = |path: &Path| load(path).is_ok_and(|found| found.id() == id);
    if carries(path) {
        // Never agreed to, so nothing is sealed with it.
        if next.symlink_metadata().is_ok() {
            fs::remove_file(&next)?;
        }
        return Ok(Settled::AsItWas);
    }
    if !carries(&next) {
        if !reset {
            match next.symlink_metadata() {
                Ok(_) => return Err(std::io::ErrorKind::InvalidData.into()),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                Err(_) => {}
            }
        }
        return Ok(Settled::AsItWas);
    }
    let kept = match keep {
        Some(stamp) => aside(path, stamp)?,
        None => None,
    };
    fs::rename(&next, path)?;
    sync_dir(path)?;
    Ok(Settled::Moved { kept })
}

/// A regular file of this size holds a key without password protection.
pub(super) fn readable_file(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() == KEY_LEN as u64)
}

/// Move whatever is at `path` to `<name>.<stamp>.old` beside it, never over
/// another file. A link is moved, not followed.
fn aside(path: &Path, stamp: &str) -> std::io::Result<Option<PathBuf>> {
    if path.symlink_metadata().is_err() {
        return Ok(None);
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    for n in 0..100 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let aside = path.with_file_name(format!("{name}.{stamp}{suffix}.old"));
        if aside.symlink_metadata().is_err() {
            fs::rename(path, &aside)?;
            privatize(&aside);
            return Ok(Some(aside));
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Delete every kept copy of a readable key, except one that is this
/// database's key after all.
pub(super) fn drop_readable(path: &Path, id: &[u8]) -> std::io::Result<()> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let start = format!("{}.", name.to_string_lossy());
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let meta = entry.path().symlink_metadata()?;
        if !name.starts_with(&start)
            || !name.ends_with(".old")
            || !meta.is_file()
            || meta.len() != KEY_LEN as u64
        {
            continue;
        }
        let bytes = Zeroizing::new(fs::read(entry.path())?);
        if Key::from_bytes(&bytes).is_some_and(|key| key.id() != id) {
            fs::remove_file(entry.path())?;
        }
    }
    sync_dir(path)
}

/// Make a kept key file owner-only (0600). Links and directories are left as is.
fn privatize(path: &Path) {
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
    use crate::vault::{
        code::{CODE, Code},
        protected::Password,
    };

    fn readable(path: &Path) -> Result<Vec<u8>, Lock> {
        match load(path)? {
            Found::Readable(key) => Ok(key.id().to_vec()),
            Found::Protected(_) => panic!("a locked file"),
        }
    }

    fn key(byte: u8) -> Own<Key> {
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
        assert_eq!(readable(&path).unwrap(), made.id());
        // Never replaces an existing file.
        assert!(create(&path).is_none());
        assert_eq!(readable(&path).unwrap(), made.id());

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

    /// A locked file that holds `key`.
    fn locked(key: &Key) -> Protected {
        let code = Code::read(CODE).unwrap();
        let password = Password::chosen("example password of a test").unwrap();
        Protected::new(key, &password, &code).unwrap()
    }

    #[test]
    fn the_database_id_picks_the_file_and_nothing_else_is_touched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("vault.key");
        let first = create(&path).unwrap();
        let second = Key::random().unwrap();
        let names = || {
            let mut names: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        // Not agreed to: the next file goes.
        let next_file = locked(&second);
        write_next(&path, &next_file, Some(first.id())).unwrap();
        assert_eq!(names(), ["vault.key", "vault.key.new"]);
        settle(&path, first.id(), None, false).unwrap();
        assert_eq!(names(), ["vault.key"]);
        assert_eq!(readable(&path).unwrap(), first.id());
        // Another database: neither file is touched.
        write_next(&path, &next_file, Some(first.id())).unwrap();
        assert!(settle(&path, &[9; 16], None, false).is_err());
        settle(&path, &[9; 16], None, true).unwrap();
        assert_eq!(names(), ["vault.key", "vault.key.new"]);
        // A second attempt replaces what the first left.
        write_next(&path, &next_file, Some(first.id())).unwrap();
        let third = Key::random().unwrap();
        let third_file = locked(&third);
        // Once the database agrees, the pending file cannot be overwritten.
        assert!(write_next(&path, &third_file, Some(second.id())).is_err());
        assert_eq!(fs::read(next(&path)).unwrap(), next_file.bytes());
        // Agreed to: it takes the place, and again is harmless.
        for _ in 0..2 {
            settle(&path, second.id(), None, false).unwrap();
            assert_eq!(names(), ["vault.key"]);
            assert_eq!(load(&path).ok().unwrap().id(), second.id());
        }
        // Kept aside, never over another file.
        fs::write(dir.path().join("vault.key.T.old"), "example").unwrap();
        write_next(&path, &third_file, Some(second.id())).unwrap();
        let Settled::Moved { kept: Some(kept) } =
            settle(&path, third.id(), Some("T"), false).unwrap()
        else {
            panic!("nothing was kept");
        };
        assert!(kept.ends_with("vault.key.T-1.old"));
        assert_eq!(load(&kept).ok().unwrap().id(), second.id());
        assert_eq!(load(&path).ok().unwrap().id(), third.id());
        // Cut off after the old file moved: the next one is still found.
        let fourth = Key::random().unwrap();
        write_next(&path, &locked(&fourth), Some(third.id())).unwrap();
        aside(&path, "U").unwrap().unwrap();
        settle(&path, fourth.id(), Some("V"), false).unwrap();
        assert_eq!(load(&path).ok().unwrap().id(), fourth.id());
    }

    #[test]
    fn only_readable_copies_of_another_key_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let path = folder.join("vault.key");
        let current = create(&path).unwrap();
        let other = Key::random().unwrap();
        let write = |name: &str, bytes: &[u8]| write_new(&folder.join(name), bytes).unwrap();
        write("vault.key.A.old", other.master());
        // A loose one is as readable.
        write("vault.key.B.old", other.master());
        fs::set_permissions(
            folder.join("vault.key.B.old"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        write("vault.key.C.old", current.master());
        write("vault.key.D.old", locked(&other).bytes());
        write("other.key.E.old", other.master());
        std::os::unix::fs::symlink(
            folder.join("other.key.E.old"),
            folder.join("vault.key.F.old"),
        )
        .unwrap();
        drop_readable(&path, current.id()).unwrap();
        for (name, stays) in [
            ("vault.key", true),
            ("vault.key.A.old", false),
            ("vault.key.B.old", false),
            ("vault.key.C.old", true),
            ("vault.key.D.old", true),
            ("other.key.E.old", true),
            ("vault.key.F.old", true),
        ] {
            assert_eq!(
                folder.join(name).symlink_metadata().is_ok(),
                stays,
                "{name}"
            );
        }
    }
}
