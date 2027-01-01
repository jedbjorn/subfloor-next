//! The GitHub token for one host push. A project's vault `github` entry wins;
//! otherwise the server owner's `gh` sign-in is read once with `gh auth token`.
//! The value lives only in memory, is never formatted, logged or returned,
//! and reaches exactly one child: the sandboxed push, through a pipe.
use crate::{
    auth::LOCAL,
    login::program,
    runner::process,
    vault::{self, Secret},
};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, time::timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const SIGNED_OUT: &str = "GitHub isn't signed in on this server. Run gh auth login on the server, or add a GitHub token to this project's vault.";

const CLOSED: &str = "This project's GitHub token is in the closed vault. This goes on once the server owner opened it.";

/// The project's `github` vault entry (the server owner's), if the vault can
/// open one. A vault that waits for its password opens it again soon: the
/// owner's `gh` login never stands in for it. Any other locked vault, an
/// emptied entry or another vault error falls back to that login without a
/// message: the call then behaves exactly as before.
pub(crate) async fn project_token(project: Uuid) -> Result<Option<(Uuid, Secret)>, &'static str> {
    let Some(vault) = vault::get() else {
        return Ok(None);
    };
    match vault.resolve(LOCAL, "github", None, Some(project)).await {
        // github entries are project-scoped only; never use another scope.
        Ok(Some(found)) if found.project_id == Some(project) => Ok(Some((found.id, found.value))),
        Err(vault::Error::Locked(vault::Lock::Password)) => Err(CLOSED),
        _ => Ok(None),
    }
}

/// The projects whose own token waits for the vault password. What reads
/// GitHub by itself leaves them alone until then; the others go on.
pub(crate) async fn waiting<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<Vec<Uuid>> {
    if !vault::closed().await {
        return Ok(Vec::new());
    }
    sqlx::query_scalar(
        "SELECT project_id FROM vault_entries
         WHERE kind='github' AND project_id IS NOT NULL AND owner_login=$1 AND sealed IS NOT NULL",
    )
    .bind(LOCAL)
    .fetch_all(db)
    .await
}

/// A token and the vault entry it came from, if any. No Debug or Display.
pub(crate) struct Token {
    pub value: Secret,
    pub entry: Option<Uuid>,
}

impl Token {
    /// Record a use of the vault entry. The owner's own sign-in has no record.
    pub(crate) async fn used(self) {
        let Token { value, entry } = self;
        drop(value);
        if let (Some(id), Some(vault)) = (entry, vault::get()) {
            let _ = vault.touch(id).await;
        }
    }
}

pub(crate) async fn token(project: Uuid) -> Result<Token, &'static str> {
    if let Some((id, value)) = project_token(project).await? {
        return plausible(value.expose())
            .then_some(Token {
                value,
                entry: Some(id),
            })
            .ok_or(SIGNED_OUT);
    }
    let value = signed_in().await.ok_or(SIGNED_OUT)?;
    Ok(Token { value, entry: None })
}

/// `gh auth token` for github.com, read once into zeroized memory. Its
/// standard error and exit details are dropped: they can name accounts.
async fn signed_in() -> Option<Secret> {
    let gh = program("SF_GH", "/usr/bin/gh");
    let mut cmd = process::provider(&gh, Path::new("/"), "GH_CONFIG_DIR", None).ok()?;
    cmd.args(["auth", "token", "--hostname", "github.com"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let read = async {
        let mut child = cmd.spawn().ok()?;
        let group = process::ProcessGroup(child.id()? as i32);
        let mut out = Zeroizing::new(Vec::with_capacity(512));
        let mut pipe = child.stdout.take()?.take(512);
        pipe.read_to_end(&mut out).await.ok()?;
        let status = child.wait().await.ok()?;
        drop(group);
        status.success().then_some(out)
    };
    let out = timeout(Duration::from_secs(8), read).await.ok()??;
    let text = std::str::from_utf8(&out).ok()?.trim();
    plausible(text).then(|| Secret::outside(Zeroizing::new(text.to_owned())))
}

/// GitHub token shapes only: a credential helper line must never carry a
/// newline, and an empty or odd value is a sign-in problem, not a token.
fn plausible(token: &str) -> bool {
    (20..=255).contains(&token.len())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_token_shaped_values_are_used() {
        let sample = ["gh", "p_", &"A1".repeat(18)].concat();
        assert!(plausible(&sample));
        for bad in [
            "",
            "short",
            &format!("{sample}\nusername=x"),
            &format!("{sample} extra"),
            &"x".repeat(256),
        ] {
            assert!(!plausible(bad));
        }
    }
}
