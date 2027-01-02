//! SQL for vault entries. Every value write seals inside the key read guard,
//! so a key reset cannot interleave with a create, rotate or base URL change.
//! Lock order everywhere: the key guard first, then row locks.
use super::{Error, Keyring, Secret, Vault, crypto, crypto::Binding, providers::Provider};
use crate::auth::LOCAL;
use serde_json::{Value, json};
use sqlx::PgConnection;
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
    pub owner_login: String,
}

/// Who a value is bound to besides the server owner.
fn member(owner: &str) -> Option<&str> {
    (owner != LOCAL).then_some(owner)
}

impl Candidate {
    pub(super) fn binding<'a>(&'a self, kind: &'a str, version: i32) -> Binding<'a> {
        Binding {
            entry: self.id,
            kind,
            version,
            project: self.project_id,
            alias: self.alias.as_deref(),
            base_url: self.base_url.as_deref(),
            member: member(&self.owner_login),
        }
    }
}

/// A row with its sealed columns and everything they are bound to.
#[derive(sqlx::FromRow)]
pub(super) struct Sealed {
    pub id: Uuid,
    pub kind: String,
    pub version: i32,
    pub project_id: Option<Uuid>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
    pub sealed: Option<Vec<u8>>,
    pub previous: Option<Vec<u8>>,
    pub owner_login: String,
}

impl Sealed {
    pub(super) fn binding(&self, version: i32) -> Binding<'_> {
        Binding {
            entry: self.id,
            kind: &self.kind,
            version,
            project: self.project_id,
            alias: self.alias.as_deref(),
            base_url: self.base_url.as_deref(),
            member: member(&self.owner_login),
        }
    }
}

/// Project entry overrides the global one; model lists come from the global
/// entry. A project entry without a value (after a key reset) does not hide a
/// global entry that still has one.
pub(super) fn pick(rows: Vec<Candidate>) -> Option<(Candidate, Vec<String>)> {
    let (project, global): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|c| c.project_id.is_some());
    let mut global = global.into_iter().next();
    let models = global
        .as_ref()
        .map(|g| g.models.clone())
        .unwrap_or_default();
    let mut project = project.into_iter().next();
    let chosen = match (&project, &global) {
        (Some(p), Some(g)) if p.sealed.is_none() && g.sealed.is_some() => global.take(),
        (Some(_), _) => project.take(),
        (None, _) => global.take(),
    }?;
    Some((chosen, models))
}

pub(super) struct NewEntry {
    /// The login the entry belongs to.
    pub owner: String,
    pub name: String,
    pub provider: &'static Provider,
    pub project: Option<Uuid>,
    pub note: String,
    pub expires: Option<String>,
    /// Remind this many days after each rotation. 0 is off.
    pub remind: i32,
    pub models: Vec<String>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Default)]
pub(super) struct Edit {
    pub name: Option<String>,
    pub note: Option<String>,
    /// Some("") clears the expiry.
    pub expires: Option<String>,
    /// Some(0) turns the rotation reminder off.
    pub remind: Option<i32>,
    pub models: Option<Vec<String>>,
    pub base_url: Option<String>,
}

pub(super) enum Refused {
    Stale,
    Invalid(&'static str),
    WriteOnly,
    Missing,
    /// Not in this state of the vault.
    Conflict(&'static str),
    /// Not the password, or not the recovery code.
    Wrong {
        code: bool,
    },
    /// Too many wrong tries.
    Wait,
    /// Too little free memory to check a password.
    Memory,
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

/// Last four characters, only for integrated values long enough that four
/// characters give little away.
fn hint(provider: &Provider, value: &str) -> Option<String> {
    (provider.integrated && value.len() >= 20 && value.is_ascii())
        .then(|| value[value.len() - 4..].to_owned())
}

const EXPIRES: &str = "($1::date::timestamp AT TIME ZONE 'UTC')";

pub(super) async fn event(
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

/// The ready key behind a guard, or the reason there is none.
fn ready(guard: &Keyring) -> Result<&crypto::Key, Error> {
    match guard {
        Keyring::Ready(key) => Ok(key),
        Keyring::Locked(lock) => Err(Error::Locked(*lock)),
        Keyring::Empty => Err(Error::NoValue),
    }
}

/// Whose entry it is, for the checks before anything is done with it.
#[derive(sqlx::FromRow)]
pub(super) struct Scope {
    pub kind: String,
    pub project_id: Option<Uuid>,
    pub alias: Option<String>,
    pub owner_login: String,
}

impl Vault {
    /// `login`'s own entries for one kind. A member's count only while they
    /// are in the project, or in any project for a run outside one: removal
    /// ends their use with the next request.
    pub(super) async fn candidates(
        &self,
        login: &str,
        kind: &str,
        alias: Option<&str>,
        project: Option<Uuid>,
    ) -> sqlx::Result<Vec<Candidate>> {
        sqlx::query_as(
            "SELECT id, project_id, alias, base_url, models, version, sealed, owner_login
             FROM vault_entries
             WHERE kind=$1 AND coalesce(alias,'')=coalesce($2,'')
               AND (project_id IS NULL OR project_id=$3) AND owner_login=$4
               AND ($4=$5 OR EXISTS(SELECT FROM members m
                    WHERE m.login=$4 AND ($3::uuid IS NULL OR m.project_id=$3)))",
        )
        .bind(kind)
        .bind(alias)
        .bind(project)
        .bind(login)
        .bind(LOCAL)
        .fetch_all(&self.db)
        .await
    }

    pub(crate) async fn box_keys(
        &self,
        login: &str,
        project: Option<Uuid>,
        names: &[String],
    ) -> Result<Vec<(String, Secret)>, &'static str> {
        const MISSING: &str = "A named test key is unavailable in your vault for this project.";
        let guard = self.reader().await.map_err(|_| MISSING)?;
        let key = ready(&guard).map_err(|_| MISSING)?;
        let mut keys = Vec::new();
        for name in names {
            let row = sqlx::query_as::<_, Sealed>(
                "SELECT id,kind,version,project_id,alias,base_url,sealed,
                        NULL::bytea AS previous,owner_login
                 FROM vault_entries WHERE owner_login=$1 AND lower(name)=lower($2)
                   AND test_key AND (project_id IS NULL OR project_id=$3)
                   AND (expires_at IS NULL OR expires_at>now())
                   AND ($1=$4 OR EXISTS(SELECT FROM members
                       WHERE login=$1 AND project_id=$3))
                 ORDER BY project_id NULLS LAST LIMIT 1",
            )
            .bind(login)
            .bind(name)
            .bind(project)
            .bind(LOCAL)
            .fetch_optional(&self.db)
            .await
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
            let value = key
                .open(
                    &row.binding(row.version),
                    row.sealed.as_deref().ok_or(MISSING)?,
                )
                .ok_or(MISSING)?;
            // Keep the command environment under a dedicated namespace.
            let variable = format!(
                "SF_TEST_KEY_{}",
                name.chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect::<String>()
            );
            if keys.iter().any(|(existing, _)| existing == &variable) {
                return Err("Test key names must give distinct environment variables.");
            }
            if value.len() < 8 || value.contains('\0') {
                return Err(
                    "A test key needs at least eight bytes and must be valid in an environment variable.",
                );
            }
            keys.push((variable, Secret::outside(value)));
        }
        Ok(keys)
    }

    /// Metadata of `login`'s entries in one scope. Never selects a value column.
    pub(super) async fn list(
        &self,
        login: &str,
        project: Option<Uuid>,
    ) -> sqlx::Result<Vec<Value>> {
        let rows: Value = sqlx::query_scalar(
            "SELECT coalesce(jsonb_agg(jsonb_build_object(
                'id',id,'name',name,'kind',kind,'project_id',project_id,'alias',alias,
                'base_url',base_url,'models',models,'hint',hint,'fingerprint',fingerprint,
                'note',note,'expires_at',expires_at,'created_at',created_at,
                'rotated_at',rotated_at,'last_used_at',last_used_at,'revealed_at',revealed_at,
                'check_status',check_status,'checked_at',checked_at,'version',version,
                'revision',revision,'test_key',test_key,'locked',sealed IS NULL,'rotate_days',rotate_days,
                'was_readable',was_readable AND sealed IS NOT NULL,
                'rotate_due',sealed IS NOT NULL AND coalesce(
                    coalesce(rotated_at,created_at)+make_interval(days=>rotate_days)<=now(),false),
                'previous_hint',CASE WHEN previous_until>now() THEN previous_hint END
             ) ORDER BY lower(name)),'[]'::jsonb)
             FROM vault_entries WHERE project_id IS NOT DISTINCT FROM $1 AND owner_login=$2",
        )
        .bind(project)
        .bind(login)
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
        let key = ready(&guard)?;
        let id = Uuid::new_v4();
        let at = Binding {
            entry: id,
            kind: p.kind,
            version: 1,
            project: new.project,
            alias: new.alias.as_deref(),
            base_url: new.base_url.as_deref(),
            member: member(&new.owner),
        };
        let sealed = key.seal(&at, value.as_bytes()).ok_or(Error::KeyFile)?;
        let fingerprint = key.fingerprint(value.as_bytes());
        let hint = hint(p, value);
        let mut tx = self.db.begin().await?;
        sqlx::query(&format!(
            "INSERT INTO vault_entries(expires_at,id,project_id,kind,name,note,alias,base_url,
                models,sealed,hint,fingerprint,owner_login,rotate_days)
             VALUES ({EXPIRES},$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,nullif($14,0))"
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
        .bind(&new.owner)
        .bind(new.remind)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, Some(id), "create", remote).await?;
        tx.commit().await?;
        drop(guard);
        self.changed();
        Ok(json!({"id":id,"fingerprint":fingerprint,"hint":hint,"version":1,"revision":1}))
    }

    async fn locked_row(conn: &mut PgConnection, id: Uuid) -> Result<(Sealed, i32), Failure> {
        #[derive(sqlx::FromRow)]
        struct Row {
            #[sqlx(flatten)]
            sealed: Sealed,
            revision: i32,
        }
        let row = sqlx::query_as::<_, Row>(
            "SELECT id, kind, version, project_id, alias, base_url, sealed, previous, owner_login, revision
             FROM vault_entries WHERE id=$1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(Refused::Missing)?;
        Ok((row.sealed, row.revision))
    }

    /// The one rotate spot: new value, optimistic version, previous value kept
    /// for the scrub grace window.
    pub(super) async fn rotate(
        &self,
        id: Uuid,
        version: i32,
        value: &str,
        remind: Option<i32>,
        find: impl Fn(&str) -> Option<&'static Provider>,
        remote: bool,
    ) -> Result<Value, Failure> {
        let guard = self.writer().await?;
        let key = ready(&guard)?;
        let mut tx = self.db.begin().await?;
        let (row, _) = Self::locked_row(&mut tx, id).await?;
        if row.version != version {
            return Err(Refused::Stale.into());
        }
        let p = find(&row.kind).ok_or(Refused::Missing)?;
        p.rule.check(value).map_err(Refused::Invalid)?;
        let next = version + 1;
        let sealed = key
            .seal(&row.binding(next), value.as_bytes())
            .ok_or(Error::KeyFile)?;
        let fingerprint = key.fingerprint(value.as_bytes());
        let hint = hint(p, value);
        let (rotated_at, previous_hint, revision): (Value, Option<String>, i32) =
            sqlx::query_as(&format!(
                "UPDATE vault_entries SET
                    previous=sealed, previous_hint=CASE WHEN sealed IS NULL THEN NULL ELSE hint END,
                    previous_until=CASE WHEN sealed IS NULL THEN NULL ELSE now()+interval '{GRACE}' END,
                    sealed=$2, hint=$3, fingerprint=$4, version=$5, revision=revision+1, was_readable=false,
                    rotated_at=now(), check_status=NULL, checked_at=NULL,
                    rotate_days=CASE WHEN $6::int IS NULL THEN rotate_days ELSE nullif($6,0) END
                 WHERE id=$1
                 RETURNING to_jsonb(rotated_at), previous_hint, revision"
            ))
            .bind(id)
            .bind(&sealed)
            .bind(&hint)
            .bind(&fingerprint)
            .bind(next)
            .bind(remind)
            .fetch_one(&mut *tx)
            .await?;
        event(&mut tx, Some(id), "rotate", remote).await?;
        tx.commit().await?;
        drop(guard);
        self.changed();
        Ok(
            json!({"version":next,"revision":revision,"fingerprint":fingerprint,"hint":hint,
                  "rotated_at":rotated_at,"previous_hint":previous_hint}),
        )
    }

    pub(super) async fn scope(&self, id: Uuid) -> sqlx::Result<Option<Scope>> {
        sqlx::query_as("SELECT kind, project_id, alias, owner_login FROM vault_entries WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.db)
            .await
    }

    /// Metadata edit: the last one wins, but another base URL sends the key
    /// elsewhere and needs the `revision` it was read at. The value `version` stays:
    /// it is bound into the sealed value and changes only on rotate. A base
    /// URL change re-seals the current and previous values under the new URL
    /// from their opened values (the request never carries a value) and clears
    /// the last check result.
    pub(super) async fn edit(
        &self,
        id: Uuid,
        revision: i32,
        edit: Edit,
        remote: bool,
    ) -> Result<Value, Failure> {
        // Key guard before row locks, the same order as rotate and reset.
        let guard = match edit.base_url {
            Some(_) => Some(self.key.read().await),
            None => None,
        };
        let mut tx = self.db.begin().await?;
        let (row, current) = Self::locked_row(&mut tx, id).await?;
        let moved = edit
            .base_url
            .as_deref()
            .filter(|url| row.base_url.as_deref() != Some(*url));
        if moved.is_some() && current != revision {
            return Err(Refused::Stale.into());
        }
        let (mut sealed, mut previous) = (row.sealed.clone(), row.previous.clone());
        if let (Some(url), Some(guard)) = (moved, &guard)
            && (sealed.is_some() || previous.is_some())
        {
            let key = ready(guard)?;
            let reseal = |old: &[u8], version: i32| {
                let value = key.open(&row.binding(version), old)?;
                let at = Binding {
                    base_url: Some(url),
                    ..row.binding(version)
                };
                key.seal(&at, value.as_bytes())
            };
            if let Some(old) = &row.sealed {
                sealed = Some(reseal(old, row.version).ok_or(Error::Unreadable)?);
            }
            // A previous value that no longer opens is dropped rather than
            // left bound to the old URL.
            previous = row
                .previous
                .as_deref()
                .and_then(|old| reseal(old, row.version - 1));
        }
        let expires = edit.expires.as_deref();
        let revision: i32 = sqlx::query_scalar(&format!(
            "UPDATE vault_entries SET
                expires_at=CASE WHEN $1::text IS NULL THEN expires_at WHEN $1='' THEN NULL
                    ELSE {EXPIRES} END,
                name=coalesce($3,name), note=coalesce($4,note),
                models=coalesce($5,models), base_url=coalesce($6,base_url),
                sealed=$7, previous=$8,
                previous_until=CASE WHEN $8::bytea IS NULL THEN NULL ELSE previous_until END,
                previous_hint=CASE WHEN $8::bytea IS NULL THEN NULL ELSE previous_hint END,
                check_status=CASE WHEN $9 THEN NULL ELSE check_status END,
                checked_at=CASE WHEN $9 THEN NULL ELSE checked_at END,
                rotate_days=CASE WHEN $10::int IS NULL THEN rotate_days ELSE nullif($10,0) END,
                revision=revision+1
             WHERE id=$2
             RETURNING revision"
        ))
        .bind(expires)
        .bind(id)
        .bind(&edit.name)
        .bind(&edit.note)
        .bind(&edit.models)
        .bind(&edit.base_url)
        .bind(&sealed)
        .bind(&previous)
        .bind(moved.is_some())
        .bind(edit.remind)
        .fetch_one(&mut *tx)
        .await?;
        event(&mut tx, Some(id), "edit", remote).await?;
        tx.commit().await?;
        drop(guard);
        self.changed();
        Ok(json!({"revision": revision}))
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
        let row = sqlx::query_as::<_, Sealed>(
            "SELECT id, kind, version, project_id, alias, base_url, sealed, NULL::bytea AS previous, owner_login
             FROM vault_entries WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?
        .ok_or(Refused::Missing)?;
        if !find(&row.kind).is_some_and(|p| p.revealable) {
            return Err(Refused::WriteOnly.into());
        }
        let guard = self.reader().await?;
        let key = ready(&guard)?;
        let sealed = row.sealed.as_deref().ok_or(Error::NoValue)?;
        let value = key
            .open(&row.binding(row.version), sealed)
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
            sealed: Some(vec![1]),
            owner_login: LOCAL.to_owned(),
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
        // A project entry emptied by a reset gives way to a global value...
        let (global, mut project) = (row(false, &["gpt-x"]), row(true, &[]));
        project.sealed = None;
        let gid = global.id;
        assert_eq!(pick(vec![project, global]).unwrap().0.id, gid);
        // ...but not to a global entry that is empty too.
        let (mut global, mut project) = (row(false, &[]), row(true, &[]));
        (global.sealed, project.sealed) = (None, None);
        let pid = project.id;
        assert_eq!(pick(vec![global, project]).unwrap().0.id, pid);
    }

    #[test]
    fn hints_only_for_long_integrated_values() {
        let find = super::super::providers::find;
        let long = "sk-test-0123456789abcd";
        assert_eq!(hint(find("openai").unwrap(), long).as_deref(), Some("abcd"));
        assert_eq!(
            hint(find("github").unwrap(), &long[..20]).as_deref(),
            Some("89ab")
        );
        assert_eq!(hint(find("openai").unwrap(), &long[..19]), None);
        assert_eq!(hint(find("openai").unwrap(), "sk-test-abcd"), None);
        assert_eq!(hint(find("cloudflare").unwrap(), long), None);
        assert_eq!(hint(find("custom").unwrap(), long), None);
    }
}
