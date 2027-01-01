//! The key file locked with a password: the vault's 32-byte master key,
//! sealed once under the password and once under the recovery code. Nothing
//! in the file opens without one of them.
//!
//! `SFVK`, format (2), key id (16), Argon2 memory in KiB (4), passes (4) and
//! lanes (1), salt (16); then two slots of nonce (12) and sealed key (48).
//! Numbers are little-endian. Each slot is bound to everything before the
//! slots and to its own label.
//!
//! The password goes through Argon2id, then HKDF. The recovery code is 160
//! random bits, which no one can guess: it goes straight to HKDF, so it opens
//! the file also where there is too little memory for the password.
use super::{
    code::Code,
    crypto::{KEY_LEN, Key},
    memory::{Own, Pages},
};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf,
    rand::{SecureRandom, SystemRandom},
};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"SFVK";
const FORMAT: u16 = 1;
const HEAD: usize = 47;
const SALT: usize = 16;
const SLOT: usize = NONCE_LEN + KEY_LEN + 16;
const SIZE: usize = HEAD + 2 * SLOT;
const PASSWORD: &[u8] = b"sf-vault-password-v1";
const RECOVERY: &[u8] = b"sf-vault-recovery-v1";

const MIB: u32 = 1024;
const PASSES: u32 = 3;
const LANES: u32 = 4;
/// What a reader accepts. Anything else is refused before any work.
const MEMORY: std::ops::RangeInclusive<u32> = 64 * MIB..=4096 * MIB;
const ALLOWED_PASSES: std::ops::RangeInclusive<u32> = 3..=16;

/// The longest a password may take here when a file is written.
const PATIENCE: Duration = Duration::from_millis(700);

pub(super) const TOO_SHORT: &str = "Use at least 16 characters.";
pub(super) const TOO_LONG: &str = "Use at most 1,024 bytes.";

/// Why a file did not open.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Refused {
    /// Not the password or code of this file, or a changed byte in it.
    Wrong,
    /// Not enough free memory to find out.
    Memory,
}

/// Why bytes are not a file this version reads.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Unreadable {
    /// Made by a later version.
    Newer,
    Damaged,
}

/// A password as it is used: NFC, with every space character as a plain
/// space, because keyboards differ in both. Nothing is trimmed.
pub(super) struct Password(Zeroizing<String>);

impl Password {
    pub(super) fn typed(raw: &str) -> Result<Self, &'static str> {
        if raw.len() > 1024 {
            return Err(TOO_LONG);
        }
        // Room for the longest form, so that no smaller copy is left behind.
        let mut text = Zeroizing::new(String::with_capacity(raw.len() * 3 + 16));
        text.extend(raw.nfc().map(|c| if c.is_whitespace() { ' ' } else { c }));
        if text.len() > 1024 {
            return Err(TOO_LONG);
        }
        Ok(Self(text))
    }

    /// One to lock the vault with from now on.
    pub(super) fn chosen(raw: &str) -> Result<Self, &'static str> {
        let password = Self::typed(raw)?;
        if password.0.chars().count() < 16 {
            return Err(TOO_SHORT);
        }
        Ok(password)
    }
}

/// The password's key. One at a time: it takes up to a gigabyte.
fn stretch(
    password: &Password,
    salt: &[u8],
    memory: u32,
    passes: u32,
) -> Result<Zeroizing<[u8; KEY_LEN]>, Refused> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The kernel promises memory it does not have and then ends a process.
    if crate::scheduler::memory::available_mb()
        .is_some_and(|free| free < u64::from(memory / MIB) + 32)
    {
        return Err(Refused::Memory);
    }
    let params = Params::new(memory, passes, LANES, Some(KEY_LEN)).map_err(|_| Refused::Wrong)?;
    let count = params.block_count();
    let mut pages = Pages::new(count * Block::SIZE).ok_or(Refused::Memory)?;
    // SAFETY: zeroed, page-aligned memory of exactly this many plain blocks,
    // for which every bit pattern is valid.
    let blocks = unsafe { std::slice::from_raw_parts_mut(pages.start().cast::<Block>(), count) };
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    let done = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into_with_memory(password.0.as_bytes(), salt, &mut out[..], blocks);
    pages.bytes_mut().zeroize();
    done.map_err(|_| Refused::Wrong)?;
    Ok(out)
}

/// The largest memory that is quick enough here and leaves the rest of this
/// computer room.
fn memory() -> u32 {
    let least = *MEMORY.start();
    if cfg!(test) || crate::scheduler::memory::test_override("SF_TEST_SMALL_ARGON2").is_some() {
        return least;
    }
    let most = crate::scheduler::memory::total_mb().unwrap_or(0) / 8;
    let probe = Password(Zeroizing::new("how fast is this computer".into()));
    let mut best = least;
    for size in [64, 128, 256, 512, 1024] {
        if size > 64 && u64::from(size) > most {
            break;
        }
        let started = Instant::now();
        if stretch(&probe, &[0; SALT], size * MIB, PASSES).is_err() || started.elapsed() > PATIENCE
        {
            break;
        }
        best = size * MIB;
        // The next takes twice as long.
        if started.elapsed() * 2 > PATIENCE {
            break;
        }
    }
    best
}

fn slot(secret: &[u8], salt: &[u8], label: &'static [u8]) -> Option<LessSafeKey> {
    let root = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret);
    let key: UnboundKey = root.expand(&[label], &CHACHA20_POLY1305).ok()?.into();
    Some(LessSafeKey::new(key))
}

fn bound(head: &[u8], label: &[u8]) -> Aad<Vec<u8>> {
    Aad::from([head, label].concat())
}

/// A key file's bytes, checked as far as they can be without a password.
#[derive(Clone)]
pub(super) struct Protected([u8; SIZE]);

impl Protected {
    /// None when the bytes are not in this form at all.
    pub(super) fn read(bytes: &[u8]) -> Option<Result<Self, Unreadable>> {
        // A readable key is 32 random bytes, whatever they begin with.
        if bytes.len() == KEY_LEN || !bytes.starts_with(MAGIC) {
            return None;
        }
        let Some(format) = bytes.get(4..6) else {
            return Some(Err(Unreadable::Damaged));
        };
        if format != FORMAT.to_le_bytes() {
            return Some(Err(Unreadable::Newer));
        }
        let Ok(bytes) = <[u8; SIZE]>::try_from(bytes) else {
            return Some(Err(Unreadable::Damaged));
        };
        let file = Self(bytes);
        let (memory, passes) = file.cost();
        let fine = MEMORY.contains(&memory)
            && ALLOWED_PASSES.contains(&passes)
            && u32::from(file.0[30]) == LANES;
        Some(if fine {
            Ok(file)
        } else {
            Err(Unreadable::Damaged)
        })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Which database key it holds. Public, as in `vault_keys`.
    pub(super) fn id(&self) -> &[u8] {
        &self.0[6..22]
    }

    fn cost(&self) -> (u32, u32) {
        let number = |at: usize| {
            u32::from_le_bytes([self.0[at], self.0[at + 1], self.0[at + 2], self.0[at + 3]])
        };
        (number(22), number(26))
    }

    fn salt(&self) -> &[u8] {
        &self.0[31..HEAD]
    }

    /// Lock `key` with a password and a recovery code.
    pub(super) fn new(key: &Key, password: &Password, code: &Code) -> Result<Self, Refused> {
        let mut random = [0u8; SALT + 2 * NONCE_LEN];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| Refused::Wrong)?;
        Self::with(key, password, code, memory(), &random)
    }

    fn with(
        key: &Key,
        password: &Password,
        code: &Code,
        memory: u32,
        random: &[u8; SALT + 2 * NONCE_LEN],
    ) -> Result<Self, Refused> {
        let (salt, nonces) = random.split_at(SALT);
        let mut out = Vec::with_capacity(SIZE);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT.to_le_bytes());
        out.extend_from_slice(key.id());
        out.extend_from_slice(&memory.to_le_bytes());
        out.extend_from_slice(&PASSES.to_le_bytes());
        out.push(LANES as u8);
        out.extend_from_slice(salt);
        let stretched = stretch(password, salt, memory, PASSES)?;
        for (secret, nonce, label) in [
            (&stretched[..], &nonces[..NONCE_LEN], PASSWORD),
            (&code.bytes()[..], &nonces[NONCE_LEN..], RECOVERY),
        ] {
            let mut body = Zeroizing::new(Vec::with_capacity(KEY_LEN + 16));
            body.extend_from_slice(key.master());
            slot(secret, salt, label)
                .and_then(|slot| {
                    slot.seal_in_place_append_tag(
                        Nonce::try_assume_unique_for_key(nonce).ok()?,
                        bound(&out[..HEAD], label),
                        &mut *body,
                    )
                    .ok()
                })
                .ok_or(Refused::Wrong)?;
            out.extend_from_slice(nonce);
            out.extend_from_slice(&body);
        }
        <[u8; SIZE]>::try_from(out)
            .map(Self)
            .map_err(|_| Refused::Wrong)
    }

    fn open(&self, secret: &[u8], index: usize, label: &'static [u8]) -> Option<Own<Key>> {
        let (nonce, sealed) = self.0[HEAD + index * SLOT..][..SLOT].split_at(NONCE_LEN);
        let mut body = Zeroizing::new(sealed.to_vec());
        let master = slot(secret, self.salt(), label)?
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                bound(&self.0[..HEAD], label),
                &mut body,
            )
            .ok()?;
        Key::from_bytes(master).filter(|key| key.id() == self.id())
    }

    pub(super) fn with_password(&self, password: &Password) -> Result<Own<Key>, Refused> {
        let (memory, passes) = self.cost();
        let stretched = stretch(password, self.salt(), memory, passes)?;
        self.open(&stretched[..], 0, PASSWORD).ok_or(Refused::Wrong)
    }

    pub(super) fn with_code(&self, code: &Code) -> Result<Own<Key>, Refused> {
        self.open(&code.bytes()[..], 1, RECOVERY).ok_or(Refused::Wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::code::CODE;

    /// Made outside this program: Argon2id by the reference `argon2` command,
    /// HKDF and ChaCha20-Poly1305 by their RFCs. Key 00..1f, code 00..13.
    const VECTOR: [&str; 6] = [
        "5346564b010094e40b57e10eddaf34423c512f9376ef00000100030000000465",
        "78616d706c652d73616c742d30313611111111111111111111111178573d6bb0",
        "844809200a671676f8c0270d244639df5141cb6116b373872493ccad53dd80ca",
        "858d08e8ed7ec2a52842bf222222222222222222222222ea0b2b1d18e19fc0b2",
        "7287195ee884426915f36b799ec55e145243af4984bd9904a0f4d6fdaad7c7d1",
        "7e5d106dbe1381",
    ];

    fn vector() -> Vec<u8> {
        let hex = VECTOR.concat();
        (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    fn read(bytes: &[u8]) -> Result<Protected, Unreadable> {
        Protected::read(bytes).expect("the locked form")
    }

    fn password(text: &str) -> Password {
        Password::chosen(text).unwrap()
    }

    #[test]
    fn writes_and_opens_the_agreed_bytes() {
        let master: Vec<u8> = (0..32).collect();
        let key = Key::from_bytes(&master).unwrap();
        let mut random = [0; SALT + 2 * NONCE_LEN];
        random[..SALT].copy_from_slice(b"example-salt-016");
        random[SALT..SALT + NONCE_LEN].fill(0x11);
        random[SALT + NONCE_LEN..].fill(0x22);
        // A no-break space and a letter with its dots apart, as some keyboards
        // send them.
        let typed = password("Example\u{a0}Pa\u{308}ssword phrase");
        let code = Code::read(CODE).unwrap();
        let file = Protected::with(&key, &typed, &code, 64 * MIB, &random).unwrap();
        assert_eq!(file.bytes(), vector());

        let file = read(&vector()).unwrap();
        assert_eq!(file.id(), key.id());
        for opened in [
            file.with_password(&password("Example Pässword phrase")),
            file.with_code(&code),
        ] {
            assert_eq!(opened.ok().unwrap().master(), master);
        }
        for wrong in [
            "Example Pässword phrase ",
            "example Pässword phrase",
            "Example Passwordd phrase",
        ] {
            let refused = file.with_password(&password(wrong)).err();
            assert_eq!(refused, Some(Refused::Wrong), "{wrong}");
        }
        let other = Code::random().unwrap();
        assert_eq!(file.with_code(&other).err(), Some(Refused::Wrong));
    }

    #[test]
    fn any_changed_byte_is_refused() {
        let good = vector();
        let code = Code::read(CODE).unwrap();
        // The code reads the head, its own slot and nothing of the other.
        for at in (0..HEAD).chain(HEAD + SLOT..SIZE) {
            let mut bad = good.clone();
            bad[at] ^= 0x01;
            let opened = Protected::read(&bad)
                .and_then(|f| f.ok())
                .map(|f| f.with_code(&code));
            assert!(!matches!(opened, Some(Ok(_))), "byte {at}");
        }
        // The password's own slot, once: each try costs its Argon2.
        let typed = password("Example Pässword phrase");
        for at in [22 + 2, 31, HEAD, HEAD + NONCE_LEN, HEAD + SLOT - 1] {
            let mut bad = good.clone();
            bad[at] ^= 0x01;
            let opened = Protected::read(&bad)
                .and_then(|f| f.ok())
                .map(|f| f.with_password(&typed).err());
            assert!(
                matches!(opened, None | Some(Some(Refused::Wrong))),
                "byte {at}"
            );
        }
    }

    #[test]
    fn settings_out_of_range_are_refused_before_any_work() {
        let change = |at: usize, value: &[u8]| {
            let mut bytes = vector();
            bytes[at..at + value.len()].copy_from_slice(value);
            Protected::read(&bytes).unwrap().err()
        };
        // `read` itself refuses, which never reaches Argon2.
        for memory in [0, 1, 64 * MIB - 1, 4096 * MIB + 1, u32::MAX] {
            assert_eq!(
                change(22, &memory.to_le_bytes()),
                Some(Unreadable::Damaged),
                "{memory}"
            );
        }
        for passes in [0u32, 2, 17, u32::MAX] {
            assert_eq!(
                change(26, &passes.to_le_bytes()),
                Some(Unreadable::Damaged),
                "{passes}"
            );
        }
        for lanes in [0u8, 1, 3, 5, 255] {
            assert_eq!(change(30, &[lanes]), Some(Unreadable::Damaged), "{lanes}");
        }
        assert_eq!(change(22, &(4096 * MIB).to_le_bytes()), None);
        assert_eq!(change(4, &2u16.to_le_bytes()), Some(Unreadable::Newer));
        assert_eq!(change(4, &0u16.to_le_bytes()), Some(Unreadable::Newer));
        // Too short, too long, and a readable key that only begins the same way.
        let good = vector();
        assert_eq!(read(&good[..SIZE - 1]).err(), Some(Unreadable::Damaged));
        assert_eq!(read(&good[..5]).err(), Some(Unreadable::Damaged));
        assert_eq!(
            read(&[&good[..], &[0]].concat()).err(),
            Some(Unreadable::Damaged)
        );
        assert!(Protected::read(&good[..KEY_LEN]).is_none());
        assert!(Protected::read(b"").is_none() && Protected::read(&[7; 64]).is_none());
    }

    #[test]
    fn passwords_need_sixteen_characters_and_keep_their_spaces() {
        assert_eq!(Password::chosen("fifteen letters").err(), Some(TOO_SHORT));
        assert!(Password::chosen("sixteen letters!").is_ok());
        // Characters, not bytes, and as they are after joining.
        assert_eq!(Password::chosen(&"é".repeat(15)).err(), Some(TOO_SHORT));
        assert_eq!(
            Password::chosen(&"e\u{301}".repeat(15)).err(),
            Some(TOO_SHORT)
        );
        assert!(Password::typed("short").is_ok());
        assert!(Password::chosen(&"x".repeat(1024)).is_ok());
        assert_eq!(Password::chosen(&"x".repeat(1025)).err(), Some(TOO_LONG));
        let same = |a: &str, b: &str| *password(a).0 == *password(b).0;
        assert!(same(
            "  four plain words  ",
            "\u{2003} four\u{a0}plain\u{3000}words  "
        ));
        assert!(!same("four plain words", "four plain words "));
    }
}
