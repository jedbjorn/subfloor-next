//! A project's release signing key: Ed25519, made here on first use, sealed
//! with the vault's key file. It is apart from the vault's entries, so no
//! list, reveal, grant or command reaches it: this module opens it for one
//! signature and drops it.
//!
//! Signatures are OpenSSH's own format (`PROTOCOL.sshsig`), which anyone can
//! check with `ssh-keygen -Y verify`.
use super::{
    Error, Keyring, Secret, Vault,
    crypto::{Binding, Key},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256, Sha512};
use uuid::Uuid;
use zeroize::Zeroizing;

const KIND: &str = "signing";
const ALGORITHM: &[u8] = b"ssh-ed25519";
/// What the signature is for: `ssh-keygen -Y verify -n file`.
pub(crate) const NAMESPACE: &str = "file";

/// The half everybody may have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Public {
    pub id: Uuid,
    key: [u8; 32],
}

fn string(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as u32).to_be_bytes());
    out.extend_from_slice(value);
}

impl Public {
    fn new(id: Uuid, key: &[u8]) -> Option<Self> {
        Some(Self {
            id,
            key: key.try_into().ok()?,
        })
    }

    fn blob(&self) -> Vec<u8> {
        let mut out = Vec::new();
        string(&mut out, ALGORITHM);
        string(&mut out, &self.key);
        out
    }

    /// `ssh-ed25519 AAAA…`, as in a `.pub` file.
    pub(crate) fn line(&self) -> String {
        format!("ssh-ed25519 {}", STANDARD.encode(self.blob()))
    }

    /// `SHA256:…`, as `ssh-keygen -l` prints it.
    pub(crate) fn fingerprint(&self) -> String {
        let sum = STANDARD.encode(Sha256::digest(self.blob()));
        format!("SHA256:{}", sum.trim_end_matches('='))
    }
}

/// The bytes that are signed for `message`, and the same fields as the
/// signature file repeats them.
fn signed(message: &[u8]) -> Vec<u8> {
    let mut out = b"SSHSIG".to_vec();
    string(&mut out, NAMESPACE.as_bytes());
    string(&mut out, b"");
    string(&mut out, b"sha512");
    string(&mut out, &Sha512::digest(message));
    out
}

fn sign(pair: &Ed25519KeyPair, public: &Public, message: &[u8]) -> String {
    let mut signature = Vec::new();
    string(&mut signature, ALGORITHM);
    string(&mut signature, pair.sign(&signed(message)).as_ref());
    let mut out = b"SSHSIG".to_vec();
    out.extend_from_slice(&1u32.to_be_bytes());
    string(&mut out, &public.blob());
    string(&mut out, NAMESPACE.as_bytes());
    string(&mut out, b"");
    string(&mut out, b"sha512");
    string(&mut out, &signature);
    let text = STANDARD.encode(out);
    let mut file = String::from("-----BEGIN SSH SIGNATURE-----\n");
    for line in text.as_bytes().chunks(70) {
        file += std::str::from_utf8(line).expect("base64");
        file.push('\n');
    }
    file + "-----END SSH SIGNATURE-----\n"
}

fn binding(id: Uuid, project: Uuid) -> Binding<'static> {
    Binding {
        entry: id,
        kind: KIND,
        version: 1,
        project: Some(project),
        alias: None,
        base_url: None,
        member: None,
    }
}

/// The same keys, sealed under another vault key. One that did not open
/// before stays as it is.
pub(super) async fn seal_again(
    conn: &mut sqlx::PgConnection,
    old: &Key,
    fresh: &Key,
) -> Result<(), Error> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid, Vec<u8>)>(
        "SELECT id,project_id,sealed FROM vault_signing_keys WHERE sealed IS NOT NULL FOR UPDATE",
    )
    .fetch_all(&mut *conn)
    .await?;
    for (id, project, sealed) in rows {
        let at = binding(id, project);
        let Some(seed) = old.open(&at, &sealed) else {
            continue;
        };
        let sealed = fresh.reseal(&at, &seed).ok_or(Error::Unsaved)?;
        sqlx::query("UPDATE vault_signing_keys SET sealed=$2 WHERE id=$1")
            .bind(id)
            .bind(sealed)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

impl Vault {
    /// The project's current public key, if it ever signed anything.
    pub(crate) async fn signing_public(&self, project: Uuid) -> sqlx::Result<Option<Public>> {
        let row = sqlx::query_as::<_, (Uuid, Vec<u8>)>(
            "SELECT id,public FROM vault_signing_keys WHERE project_id=$1 AND sealed IS NOT NULL",
        )
        .bind(project)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.and_then(|(id, key)| Public::new(id, &key)))
    }

    /// The same, made now if there is none.
    pub(crate) async fn signing_key(&self, project: Uuid) -> Result<Public, Error> {
        if let Some(public) = self.signing_public(project).await? {
            return Ok(public);
        }
        let guard = self.writer().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::NoValue);
        };
        let mut seed = Zeroizing::new([0u8; 32]);
        SystemRandom::new()
            .fill(&mut *seed)
            .map_err(|_| Error::KeyFile)?;
        let pair = Ed25519KeyPair::from_seed_unchecked(&*seed).map_err(|_| Error::Unreadable)?;
        let id = Uuid::new_v4();
        let text = Zeroizing::new(STANDARD.encode(*seed));
        let sealed = key
            .seal(&binding(id, project), text.as_bytes())
            .ok_or(Error::Unreadable)?;
        sqlx::query(
            "INSERT INTO vault_signing_keys(id,project_id,sealed,public) VALUES ($1,$2,$3,$4)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(project)
        .bind(sealed)
        .bind(pair.public_key().as_ref())
        .execute(&self.db)
        .await?;
        drop(guard);
        // Another release may have made it first.
        self.signing_public(project).await?.ok_or(Error::NoValue)
    }

    /// Sign one text with this project's key. Returns the signature file.
    pub(crate) async fn sign_release(
        &self,
        project: Uuid,
        public: &Public,
        message: &[u8],
    ) -> Result<String, Error> {
        let sealed = sqlx::query_scalar::<_, Vec<u8>>(
            "UPDATE vault_signing_keys SET last_used_at=now()
             WHERE id=$1 AND project_id=$2 AND sealed IS NOT NULL RETURNING sealed",
        )
        .bind(public.id)
        .bind(project)
        .fetch_optional(&self.db)
        .await?
        .ok_or(Error::NoValue)?;
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::NoValue);
        };
        let seed = Secret(
            key.open(&binding(public.id, project), &sealed)
                .ok_or(Error::Unreadable)?,
        );
        let seed = Zeroizing::new(
            STANDARD
                .decode(seed.expose())
                .map_err(|_| Error::Unreadable)?,
        );
        // Refuses a seed that is not the one behind the public key.
        let pair = Ed25519KeyPair::from_seed_and_public_key(&seed, &public.key)
            .map_err(|_| Error::Unreadable)?;
        Ok(sign(&pair, public, message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_keygen_accepts_the_signature_and_refuses_a_changed_text() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let public = Public::new(Uuid::nil(), pair.public_key().as_ref()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        std::fs::write(
            path("allowed_signers"),
            format!("example/calculator namespaces=\"file\" {}\n", public.line()),
        )
        .unwrap();
        std::fs::write(path("sig"), sign(&pair, &public, b"one\n")).unwrap();
        let verify = |text: &[u8]| {
            std::fs::write(path("text"), text).unwrap();
            std::process::Command::new("ssh-keygen")
                .args(["-Y", "verify", "-n", "file", "-I", "example/calculator"])
                .arg("-f")
                .arg(path("allowed_signers"))
                .arg("-s")
                .arg(path("sig"))
                .stdin(std::fs::File::open(path("text")).unwrap())
                .output()
                .unwrap()
        };
        let good = verify(b"one\n");
        assert!(good.status.success(), "{good:?}");
        assert!(String::from_utf8_lossy(&good.stdout).contains(&public.fingerprint()));
        assert!(!verify(b"two\n").status.success());
    }
}
