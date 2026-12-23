//! A family is a concrete, numbered Codex release. Keep enrollment out of
//! assignments and provider policies, which must retain their exact choices.
use super::{LOCAL, Preset};
use crate::models::effort_level;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, PartialEq, Clone, Copy)]
struct Release<'a> {
    id: &'a str,
    family: &'a str,
    version: [u16; 3],
}

fn release(id: &str) -> Option<Release<'_>> {
    let (number, family) = id.strip_prefix("gpt-")?.split_once('-')?;
    if !matches!(family, "astra" | "sol" | "luna") {
        return None;
    }
    let mut version = [0; 3];
    for (index, part) in number.split('.').enumerate() {
        if part.len() > 4
            || (part.starts_with('0') && part.len() != 1)
            || !part.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        *version.get_mut(index)? = part.parse().ok()?;
    }
    (version[0] > 0).then_some(Release {
        id,
        family,
        version,
    })
}

// Index the bounded catalog once per explicit refresh. Treat duplicate IDs
// as ambiguous, since two listings may contradict each other about effort.
type Catalog<'a> = HashMap<(&'a str, &'a str), Release<'a>>;

fn latest(rows: &[Value]) -> Catalog<'_> {
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    for id in rows.iter().filter_map(|row| row["id"].as_str()) {
        if !seen.insert(id) {
            duplicates.insert(id);
        }
    }
    let mut choices = Catalog::new();
    for row in rows {
        let Some(candidate) = row["id"].as_str().and_then(release) else {
            continue;
        };
        if duplicates.contains(candidate.id) {
            continue;
        }
        for effort in row["efforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let best = choices
                .entry((candidate.family, effort))
                .or_insert(candidate);
            if candidate.version > best.version {
                *best = candidate;
            }
        }
    }
    choices
}

/// The newest listed release of `family` that offers `effort`. Research
/// follows the latest Sol this way without an enrollment row.
pub(in crate::models) fn newest(rows: &[Value], family: &str, effort: &str) -> Option<String> {
    latest(rows).get(&(family, effort)).map(|r| r.id.to_owned())
}

/// The version of `id` when it is a numbered release of `family`.
pub(in crate::models) fn version(id: &str, family: &str) -> Option<[u16; 3]> {
    release(id)
        .filter(|r| r.family == family)
        .map(|r| r.version)
}

/// The family of a numbered Codex release id.
pub(in crate::models) fn family(id: &str) -> Option<&str> {
    release(id).map(|r| r.family)
}

fn newer<'a>(catalog: &Catalog<'a>, old: &Release<'_>, effort: &str) -> Option<Release<'a>> {
    catalog
        .get(&(old.family, effort))
        .copied()
        .filter(|candidate| candidate.version > old.version)
}

impl Preset {
    pub(super) fn can_follow(&self) -> bool {
        self.family().is_some()
    }

    pub(super) fn follows_same_model(&self, other: &Self) -> bool {
        self.family()
            .zip(other.family())
            .is_some_and(|((old, _, slot), (new, _, next))| old == new && slot == next)
    }

    fn family(&self) -> Option<(Release<'_>, &str, &'static str)> {
        let (model, effort, slot) = if self.provider == "codex" {
            (&self.model, &self.effort, "primary")
        } else {
            let alt = &self.fallback.as_ref()?.lead;
            if alt.provider != "codex" {
                return None;
            }
            (&alt.model, &alt.effort, "fallback")
        };
        let effort = effort.as_deref().filter(|e| effort_level(e))?;
        Some((release(model.as_deref()?)?, effort, slot))
    }
}

// Snapshot enrollment before the potentially slow probe without holding
// locks. Any preset save or change to project access rotates one of the IDs.
pub(in crate::models) struct Snapshot {
    grants: Vec<Uuid>,
    revisions: Vec<Uuid>,
}

pub(in crate::models) async fn snapshot(db: &PgPool, login: &str) -> sqlx::Result<Snapshot> {
    let (grants, revisions) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT m.grant_id,p.follow_revision FROM model_presets p JOIN members m USING(project_id,login)
            WHERE p.login=$1 AND p.follow_revision IS NOT NULL",
    )
    .bind(login)
    .fetch_all(db)
    .await?
    .into_iter()
    .unzip();
    Ok(Snapshot { grants, revisions })
}

#[derive(sqlx::FromRow)]
struct Enrolled {
    project_id: Uuid,
    grant_id: Uuid,
    armed: bool,
    #[sqlx(flatten)]
    preset: Preset,
}

pub(in crate::models) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    snapshot: &Snapshot,
    models: &Value,
) -> sqlx::Result<Value> {
    let catalog = models.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut entries = Vec::new();
    if !snapshot.revisions.is_empty() {
        let choices = latest(catalog);
        // Same lock as a manual edit. Re-read only after acquiring all locks,
        // so an admission sees one coherent set of leads and helper policies.
        sqlx::query(
            "SELECT m.project_id FROM members m WHERE m.login=$1 AND EXISTS (
            SELECT FROM model_presets p WHERE p.project_id=m.project_id AND p.login=$1
            AND p.follow_revision=ANY($2)) ORDER BY m.project_id FOR NO KEY UPDATE",
        )
        .bind(login)
        .bind(&snapshot.revisions)
        .fetch_all(&mut **tx)
        .await?;
        let rows = sqlx::query_as::<_, Enrolled>(
            "SELECT p.project_id,m.grant_id,coalesce(s.event_action<>'off',false) AS armed,
                p.role,p.workload,p.provider,p.model,p.effort,p.fallback
             FROM model_presets p JOIN members m USING(project_id,login)
             LEFT JOIN maintenance_projects s ON s.project_id=p.project_id
             WHERE p.login=$1 AND p.follow_revision=ANY($2) AND m.grant_id=ANY($3)
             ORDER BY p.project_id,p.role,p.workload",
        )
        .bind(login)
        .bind(&snapshot.revisions)
        .bind(&snapshot.grants)
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            let preset = &row.preset;
            let mut entry = json!({"grant":row.grant_id});
            if let Some((old, effort, slot)) = preset.family()
                && let Some(next) = newer(&choices, &old, effort)
            {
                // A reviewer edit disarms maintenance event authorization.
                // Keep that policy and existing event assignments intact.
                if login == LOCAL
                    && row.armed
                    && preset.role == "REV"
                    && preset.workload == "medium"
                {
                    entry["held"] = json!(true);
                } else {
                    sqlx::query(
                        "UPDATE model_presets SET
                        model=CASE WHEN provider='codex' THEN $5 ELSE model END,
                        fallback=CASE WHEN provider='codex' THEN fallback
                            ELSE jsonb_set(fallback,'{model}',to_jsonb($5::text)) END
                        WHERE project_id=$1 AND login=$2 AND role=$3 AND workload=$4",
                    )
                    .bind(row.project_id)
                    .bind(login)
                    .bind(&preset.role)
                    .bind(&preset.workload)
                    .bind(next.id)
                    .execute(&mut **tx)
                    .await?;
                    entry = json!({"grant":row.grant_id,"role":preset.role,"workload":preset.workload,
                        "slot":slot,"before":old.id,"after":next.id,"effort":effort});
                }
            }
            entries.push(entry);
        }
    }
    sqlx::query_scalar("UPDATE operators SET
        codex_cache=jsonb_build_object('models',CASE WHEN $2 THEN $3 ELSE coalesce(codex_cache->'models','[]') END,
           'families',jsonb_build_object('checked_at',now(),'catalog_available',$2,'entries',$4::jsonb)),
        codex_checked_at=CASE WHEN $2 THEN now() ELSE codex_checked_at END
        WHERE login=$1 RETURNING family_receipt(operators)")
        .bind(login).bind(!catalog.is_empty()).bind(models).bind(json!(entries)).fetch_one(&mut **tx).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_numbered_releases() {
        for id in [
            "astra",
            "gpt-astra",
            "gpt-0-astra",
            "gpt-01-astra",
            "gpt-6.02-astra",
            "gpt-6.-astra",
            "gpt-6.2.1.4-astra",
            "gpt-10000-astra",
            "gpt-+1-astra",
            "gpt-6.2-ASTRA",
            "gpt-6.2-astra-preview",
            "gpt-6.2-astra\n",
            "prefix-gpt-6-astra",
            "gpt-6-opus",
            "gpt-6.2-whatever",
            "gpt-6.2-astra-mini",
        ] {
            assert!(release(id).is_none(), "{id}");
        }
        assert_eq!(release("gpt-7-luna").unwrap().version, [7, 0, 0]);
        assert_eq!(release("gpt-6.10.3-sol").unwrap().version, [6, 10, 3]);
    }

    #[test]
    fn compare_numerically_with_exact_effort_and_no_sideways_moves() {
        let list = [
            json!({"id":"gpt-6.10-astra","efforts":["high"]}),
            json!({"id":"gpt-6.9.9-astra","efforts":["high"]}),
            json!({"id":"gpt-8-astra","efforts":["medium"]}),
            json!({"id":"gpt-9-astra","efforts":[]}),
            json!({"id":"gpt-9-luna","efforts":["high"]}),
            json!({"id":"gpt-9-astra-beta","efforts":["high"]}),
            json!({"id":"gpt-10-astra","efforts":["high"]}),
            json!({"id":"gpt-10-astra","efforts":[]}),
        ];
        let list = latest(&list);
        let old = release("gpt-6.9-astra").unwrap();
        assert_eq!(newer(&list, &old, "high"), release("gpt-6.10-astra"));
        assert_eq!(newer(&list, &old, "medium"), release("gpt-8-astra"));
        assert_eq!(newer(&list, &old, "xhigh"), None);
        assert_eq!(
            newer(&list, &release("gpt-6.10.0-astra").unwrap(), "high"),
            None
        );
    }

    #[test]
    fn newest_release_per_family_and_effort() {
        let rows = [
            json!({"id":"gpt-6.2-sol","efforts":["low","medium"]}),
            json!({"id":"gpt-6.10-sol","efforts":["medium","high"]}),
            json!({"id":"gpt-7-sol","efforts":["high"]}),
            json!({"id":"gpt-7-sol-preview","efforts":["medium"]}),
            json!({"id":"gpt-9-astra","efforts":["medium"]}),
        ];
        assert_eq!(
            newest(&rows, "sol", "medium").as_deref(),
            Some("gpt-6.10-sol")
        );
        assert_eq!(newest(&rows, "sol", "high").as_deref(), Some("gpt-7-sol"));
        assert_eq!(newest(&rows, "sol", "low").as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(newest(&rows, "sol", "xhigh"), None);
        assert_eq!(newest(&rows, "luna", "medium"), None);
    }
}
