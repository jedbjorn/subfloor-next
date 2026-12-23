//! Which AI providers OpenCode may use, read from vault metadata only. No
//! value is opened here: the key proxy resolves the key per request.
use super::{
    Error,
    providers::{self, PROVIDERS},
};
use uuid::Uuid;

/// One OpenCode provider backed by a vault entry.
pub(crate) struct Account {
    pub kind: &'static str,
    /// The OpenCode provider id: the built-in id or the entry alias.
    pub id: String,
    /// The openai-compatible entry's alias, which the proxy lease names.
    pub alias: Option<String>,
    /// The real upstream base URL, for operator messages only.
    pub upstream: String,
    /// Bare model names from the global entry.
    pub models: Vec<String>,
    /// The provider refused this key when it was last tested.
    pub refused: bool,
}

impl Account {
    /// `<id>/<model>` for every listed model.
    pub(crate) fn model_ids(&self) -> impl Iterator<Item = String> + '_ {
        self.models.iter().map(|m| format!("{}/{m}", self.id))
    }
}

/// Every AI provider entry of `login` usable in `project` (its own entries
/// plus global ones), one per kind and alias. A project entry overrides the base URL;
/// models always come from the global entry, as in `Vault::resolve`.
pub(crate) async fn list(login: &str, project: Option<Uuid>) -> Result<Vec<Account>, Error> {
    let Some(vault) = super::get() else {
        return Ok(vec![]);
    };
    let kinds: Vec<&str> = PROVIDERS
        .iter()
        .filter(|p| p.ai.is_some())
        .map(|p| p.kind)
        .collect();
    let rows = sqlx::query_as::<
        _,
        (
            String,
            Option<String>,
            Option<String>,
            Option<Uuid>,
            Vec<String>,
            bool,
        ),
    >(
        "SELECT kind, alias, base_url, project_id, models,
                coalesce(check_status='rejected',false) OR sealed IS NULL FROM vault_entries
         WHERE kind = ANY($1) AND (project_id IS NULL OR project_id=$2) AND owner_login=$3
           AND ($3='local' OR EXISTS(SELECT FROM members m
                WHERE m.login=$3 AND ($2::uuid IS NULL OR m.project_id=$2)))
         ORDER BY kind, alias, project_id NULLS FIRST",
    )
    .bind(&kinds)
    .bind(project)
    .bind(login)
    .fetch_all(&vault.db)
    .await?;
    let mut out: Vec<Account> = Vec::new();
    for (kind, alias, base_url, project_id, models, refused) in rows {
        let Some(p) = providers::find(&kind) else {
            continue;
        };
        let Some(ai) = &p.ai else { continue };
        let id = alias.clone().unwrap_or_else(|| ai.opencode_id.to_owned());
        let upstream = base_url.unwrap_or_else(|| ai.upstream.to_owned());
        match out.iter_mut().find(|a| a.kind == p.kind && a.id == id) {
            // Global rows sort first; a project row overrides where the key goes.
            Some(found) if project_id.is_some() => found.upstream = upstream,
            Some(_) => {}
            None => out.push(Account {
                kind: p.kind,
                id,
                alias,
                upstream,
                models: if project_id.is_none() { models } else { vec![] },
                refused,
            }),
        }
    }
    Ok(out)
}

/// The account serving `model` (`<id>/<name>`) and whether the model is
/// listed on it.
pub(crate) fn pick<'a>(accounts: &'a [Account], model: &str) -> Option<&'a Account> {
    let (id, name) = model.split_once('/')?;
    accounts
        .iter()
        .find(|a| a.id == id && a.models.iter().any(|m| m == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_select_their_account() {
        let accounts = vec![
            Account {
                kind: "openai",
                id: "openai".into(),
                alias: None,
                upstream: "https://api.openai.com/v1".into(),
                models: vec!["gpt-5".into()],
                refused: false,
            },
            Account {
                kind: "openai-compatible",
                id: "demo".into(),
                alias: Some("demo".into()),
                upstream: "http://127.0.0.1:9/v1".into(),
                models: vec!["office-8107".into(), "a/b:c".into()],
                refused: false,
            },
        ];
        assert_eq!(pick(&accounts, "openai/gpt-5").unwrap().kind, "openai");
        assert_eq!(pick(&accounts, "demo/a/b:c").unwrap().id, "demo");
        for missing in ["openai/gpt-4", "demo", "other/gpt-5", "demo/office"] {
            assert!(pick(&accounts, missing).is_none(), "{missing}");
        }
        let ids: Vec<_> = accounts.iter().flat_map(Account::model_ids).collect();
        assert_eq!(ids, ["openai/gpt-5", "demo/office-8107", "demo/a/b:c"]);
    }
}
