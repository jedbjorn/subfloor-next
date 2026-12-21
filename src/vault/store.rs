//! SQL for vault entries. Every value write seals inside the key read guard,
//! so a key reset cannot interleave with a create or rotate.
use super::{Error, Keyring, Secret, Vault, crypto, providers::Provider};
use serde_json::{Value, json};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

/// Scrub grace window for a rotated-out value.
const GRACE: &str = "7 days";

#[derive(sqlx::FromRow)]
pub(super) struct Candidate {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
    pub models: Vec<String>,
    pub version: i32,
    pub sealed: Option<Vec<u8>>,
}

/// Project entry overrides the global one; model lists come from the global entry.
pub(super) fn pick(rows: Vec<Candidate>) -> Option<(Candidate, Vec<String>)> {
    let (project, global): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|c| c.project_id.is_some());
    let mut global = global.into_iter().next();
    let models = global
        .as_ref()
        .map(|g| g.models.clone())
        .unwrap_or_default();
    let chosen = project.into_iter().next().or_else(|| global.take())?;
    Some((chosen, models))
}

pub(super) struct NewEntry {
    pub name: String,
    pub provider: &'static Provider,
    pub project: Option<Uuid>,
    pub note: String,
    pub expires: Option<String>,
    pub models: Vec<String>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
}

pub(super) struct Edit {
    pub name: Option<String>,
    pub note: Option<String>,
    /// Some("") clears the expiry.
    pub expires: Option<String>,
    pub models: Option<Vec<String>>,
    pub base_url: Option<String>,
}

pub(super) enum Refused {
    Stale,
    Invalid(&'static str),
    WriteOnly,
    Missing,
}

pub(super) enum Failure {
    Vault(Error),
    Refused(Refused),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Vault(e)
    }
}
impl From<sqlx::Error> for Failure {
    fn from(e: sqlx::Error) -> Self {
        Self::Vault(Error::Db(e))
    }
}
impl From<Refused> for Failure {
    fn from(r: Refused) -> Self {
        Self::Refused(r)
    }
}

fn hint(provider: &Provider, value: &str) -> Option<String> {
    // Integrated values are printable ASCII of at least 8 bytes.
    (provider.integrated && value.len() >= 8 && value.is_ascii())
        .then(|| value[value.len() - 4..].to_owned())
}

const EXPIRES: &str = "($1::date::timestamp AT TIME ZONE 'UTC')";

async fn event(
    conn: &mut PgConnection,
    entry: Option<Uuid>,
    action: &str,
    remote: bool,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO vault_events(entry_id,action,remote) VALUES ($1,$2,$3)")
        .bind(entry)
        .bind(action)
        .bind(remote)
        .execute(conn)
        .await
        .map(|_| ())
}

impl Vault {
    pub(super) async fn candidates(
        &self,
        kind: &str,
        alias: Option<&str>,
        project: Option<Uuid>,
    ) -> sqlx::Result<Vec<Candidate>> {
        sqlx::query_as(
            "SELECT id, project_id, alias, base_url, models, version, sealed FROM vault_entries
             WHERE kind=$1 AND coalesce(alias,'')=coalesce($2,'')
               AND (project_id IS NULL OR project_id=$3)",
        )
        .bind(kind)
        .bind(alias)
        .bind(project)
        .fetch_all(&self.db)
        .await
    }

    /// Metadata of one scope. Never selects a value column.
    pub(super) async fn list(&self, project: Option<Uuid>) -> sqlx::Result<Vec<Value>> {
        let rows: Value = sqlx::query_scalar(
            "SELECT coalesce(jsonb_agg(jsonb_build_object(
                'id',id,'name',name,'kind',kind,'project_id',project_id,'alias',alias,
                'base_url',base_url,'models',models,'hint',hint,'fingerprint',fingerprint,
                'note',note,'expires_at',expires_at,'created_at',created_at,
                'rotated_at',rotated_at,'last_used_at',last_used_at,'revealed_at',revealed_at,
                'check_status',check_status,'checked_at',checked_at,'version',version,
                'locked',sealed IS NULL,
                'previous_hint',CASE WHEN previous_until>now() THEN previous_hint END
             ) ORDER BY lower(name)),'[]'::jsonb)
             FROM vault_entries WHERE project_id IS NOT DISTINCT FROM $1",
        )
        .bind(project)
        .fetch_one(&self.db)
        .await?;
        Ok(match rows {
            Value::Array(rows) => rows,
            _ => vec![],
        })
    }

    pub(super) async fn create(
        &self,
        new: NewEntry,
        value: &str,
        remote: bool,
    ) -> Result<Value, Failure> {
        let p = new.provider;
        p.rule.check(value).map_err(Refused::Invalid)?;
        let guard = self.writer().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked.into());
        };
        let id = Uuid::new_v4();
        let sealed = key
            .seal(id, p.kind, 1, value.as_bytes())
            .ok_or(Error::KeyFile)?;
        let fingerprint = key.fingerprint(value.as_bytes());
        let hint = hint(p, value);
        let mut tx = self.db.begin().await?;
        sqlx::query(&format!(
            "INSERT INTO vault_entries(expires_at,id,project_id,kind,name,note,alias,base_url,
                models,sealed,hint,fingerprint)
             VALUES ({EXPIRES},$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)"
        ))
        .bind(&new.expires)
        .bind(id)
        .bind(new.project)
        .bind(p.kind)
        .bind(&new.name)
        .bind(&new.note)
        .bind(&new.alias)
        .bind(&new.base_url)
        .bind(&new.models)
        .bind(&sealed)
        .bind(&hint)
        .bind(&fingerprint)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, Some(id), "create", remote).await?;
        tx.commit().await?;
        drop(guard);
        self.changed();
        Ok(json!({"id":id,"fingerprint":fingerprint,"hint":hint,"version":1}))
    }

    /// The one rotate spot: new value, optimistic version, previous value kept
    /// for the scrub grace window.
    pub(super) async fn rotate(
        &self,
        id: Uuid,
        version: i32,
        value: &str,
        find: impl Fn(&str) -> Option<&'static Provider>,
        remote: bool,
    ) -> Result<Value, Failure> {
        let guard = self.writer().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked.into());
        };
        let mut tx = self.db.begin().await?;
        let row = sqlx::query("SELECT kind, version FROM vault_entries WHERE id=$1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Refused::Missing)?;
        let (kind, current): (String, i32) = (row.get(0), row.get(1));
        if current != version {
            return Err(Refused::Stale.into());
        }
        let p = find(&kind).ok_or(Refused::Missing)?;
        p.rule.check(value).map_err(Refused::Invalid)?;
        let next = version + 1;
        let sealed = key
            .seal(id, p.kind, next, value.as_bytes())
            .ok_or(Error::KeyFile)?;
        let fingerprint = key.fingerprint(value.as_bytes());
        let hint = hint(p, value);
        let row = sqlx::query(&format!(
            "UPDATE vault_entries SET
                previous=sealed, previous_hint=CASE WHEN sealed IS NULL THEN NULL ELSE hint END,
                previous_until=CASE WHEN sealed IS NULL THEN NULL ELSE now()+interval '{GRACE}' END,
                sealed=$2, hint=$3, fingerprint=$4, version=$5, rotated_at=now(),
                check_status=NULL, checked_at=NULL
             WHERE id=$1
             RETURNING to_jsonb(rotated_at), previous_hint"
        ))
        .bind(id)
        .bind(&sealed)
        .bind(&hint)
        .bind(&fingerprint)
        .bind(next)
        .fetch_one(&mut *tx)
        .await?;
        let (rotated_at, previous_hint): (Value, Option<String>) = (row.get(0), row.get(1));
        event(&mut tx, Some(id), "rotate", remote).await?;
        tx.commit().await?;
        drop(guard);
        self.changed();
        Ok(json!({"version":next,"fingerprint":fingerprint,"hint":hint,
                  "rotated_at":rotated_at,"previous_hint":previous_hint}))
    }

    /// Kind, scope and alias of an entry, for checks before an edit.
    pub(super) async fn scope(
        &self,
        id: Uuid,
    ) -> sqlx::Result<Option<(String, Option<Uuid>, Option<String>)>> {
        sqlx::query_as("SELECT kind, project_id, alias FROM vault_entries WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.db)
            .await
    }

    pub(super) async fn edit(&self, id: Uuid, edit: Edit) -> Result<(), Failure> {
        let expires = edit.expires.as_deref();
        let done = sqlx::query(&format!(
            "UPDATE vault_entries SET
                expires_at=CASE WHEN $1::text IS NULL THEN expires_at WHEN $1='' THEN NULL
                    ELSE {EXPIRES} END,
                name=coalesce($3,name), note=coalesce($4,note),
                models=coalesce($5,models), base_url=coalesce($6,base_url)
             WHERE id=$2"
        ))
        .bind(expires)
        .bind(id)
        .bind(&edit.name)
        .bind(&edit.note)
        .bind(&edit.models)
        .bind(&edit.base_url)
        .execute(&self.db)
        .await?;
        if done.rows_affected() == 0 {
            return Err(Refused::Missing.into());
        }
        self.changed();
        Ok(())
    }

    pub(super) async fn delete(&self, id: Uuid, version: i32, remote: bool) -> Result<(), Failure> {
        let mut tx = self.db.begin().await?;
        let current: Option<i32> =
            sqlx::query_scalar("SELECT version FROM vault_entries WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        match current {
            None => return Err(Refused::Missing.into()),
            Some(v) if v != version => return Err(Refused::Stale.into()),
            _ => {}
        }
        sqlx::query("DELETE FROM vault_entries WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        event(&mut tx, Some(id), "delete", remote).await?;
        tx.commit().await?;
        self.changed();
        Ok(())
    }

    /// Open a stash value for the owner on loopback. Integrated kinds are write-only.
    pub(super) async fn reveal(
        &self,
        id: Uuid,
        find: impl Fn(&str) -> Option<&'static Provider>,
    ) -> Result<Secret, Failure> {
        let row = sqlx::query("SELECT kind, version, sealed FROM vault_entries WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Refused::Missing)?;
        let (kind, version, sealed): (String, i32, Option<Vec<u8>>) =
            (row.get(0), row.get(1), row.get(2));
        if !find(&kind).is_some_and(|p| p.revealable) {
            return Err(Refused::WriteOnly.into());
        }
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked.into());
        };
        let sealed = sealed.ok_or(Error::Locked)?;
        let value = key
            .open(id, &kind, version, &sealed)
            .ok_or(Error::Unreadable)?;
        let mut tx = self.db.begin().await?;
        sqlx::query("UPDATE vault_entries SET revealed_at=now() WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        event(&mut tx, Some(id), "reveal", false).await?;
        tx.commit().await?;
        Ok(Secret(value))
    }

    /// New key, every sealed value dropped, metadata kept. Re-entering a value
    /// is the normal rotate flow afterwards.
    pub(super) async fn reset(&self) -> Result<(), Failure> {
        let mut key = self.key.write().await;
        let pending = crypto::Pending::new(&self.path).ok_or(Error::KeyFile)?;
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "INSERT INTO vault_keys(id,key_id) VALUES (1,$1)
             ON CONFLICT (id) DO UPDATE SET key_id=EXCLUDED.key_id, created_at=now()",
        )
        .bind(pending.id())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE vault_entries SET sealed=NULL, previous=NULL, previous_until=NULL,
                previous_hint=NULL, fingerprint='', check_status=NULL, checked_at=NULL",
        )
        .execute(&mut *tx)
        .await?;
        event(&mut tx, None, "reset", false).await?;
        let fresh = pending.commit().map_err(|_| Error::KeyFile)?;
        // The file is replaced. If the commit fails now the database still
        // names the old key, so report locked until the next reset.
        *key = Keyring::Locked;
        tx.commit().await?;
        *key = Keyring::Ready(Box::new(fresh));
        drop(key);
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(project: bool, models: &[&str]) -> Candidate {
        Candidate {
            id: Uuid::new_v4(),
            project_id: project.then(Uuid::new_v4),
            alias: None,
            base_url: None,
            models: models.iter().map(|m| m.to_string()).collect(),
            version: 1,
            sealed: None,
        }
    }

    #[test]
    fn project_overrides_global_but_keeps_global_models() {
        assert!(pick(vec![]).is_none());
        let global = row(false, &["gpt-x"]);
        let gid = global.id;
        let (chosen, models) = pick(vec![global]).unwrap();
        assert_eq!((chosen.id, models), (gid, vec!["gpt-x".to_owned()]));
        for project_first in [false, true] {
            let (global, project) = (row(false, &["gpt-x"]), row(true, &[]));
            let pid = project.id;
            let rows = if project_first {
                vec![project, global]
            } else {
                vec![global, project]
            };
            let (chosen, models) = pick(rows).unwrap();
            assert_eq!((chosen.id, models), (pid, vec!["gpt-x".to_owned()]));
        }
        let (chosen, models) = pick(vec![row(true, &[])]).unwrap();
        assert!(chosen.project_id.is_some() && models.is_empty());
    }

    #[test]
    fn hints_only_for_integrated_kinds() {
        let find = super::super::providers::find;
        assert_eq!(
            hint(find("openai").unwrap(), "sk-test-abcd").as_deref(),
            Some("abcd")
        );
        assert_eq!(hint(find("cloudflare").unwrap(), "cf-test-abcd"), None);
        assert_eq!(hint(find("custom").unwrap(), "anything here"), None);
    }
}
