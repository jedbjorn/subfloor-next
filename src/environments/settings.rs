//! Both the editor and an ADM assignment propose a full configuration.
//! Only the assignment needs to test that proposal before saving it.
use super::{Tx, activate};
use crate::{
    Api, bad, conflict,
    runner::{checks, dev},
};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone, serde::Deserialize, sqlx::FromRow)]
pub(super) struct Settings {
    pub assignment_id: Uuid,
    pub revision: i64,
    pub verify: String,
    pub named_checks: Value,
    pub live_drive: String,
    pub packs: Vec<String>,
    pub pack_versions: Value,
    pub revit_year: String,
}

pub(super) struct Edit {
    pub verify: String,
    pub named_checks: Option<Value>,
    pub live_drive: Option<String>,
    pub packs: Vec<String>,
    pub update_pack: Option<String>,
    pub revit_year: Option<String>,
}

pub(super) fn configure_packs(
    packs: &mut Vec<String>,
    saved: &[String],
    platform: &str,
) -> Api<()> {
    for pack in dev::catalog() {
        if let Some(required) = pack.requires
            && packs.iter().any(|id| id == pack.id)
            && !packs.iter().any(|id| id == required)
        {
            if saved.iter().any(|id| id == pack.id) && saved.iter().any(|id| id == required) {
                return Err(bad(&format!("Remove {} before removing {required}.", pack.id)));
            }
            packs.push(required.into());
        }
    }
    packs.sort();
    packs.dedup();
    dev::validate_packs(packs, platform)
}

pub(super) async fn load(tx: &mut Tx<'_>, pid: Uuid, id: Uuid) -> Api<Option<(Settings, String)>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        settings: Settings,
        platform: String,
    }
    Ok(sqlx::query_as::<_, Row>(
        "SELECT e.*,m.platform FROM dev_environments e JOIN dev_machines m ON m.id=e.machine_id
         WHERE project_id=$1 AND machine_id=$2 FOR UPDATE OF e",
    )
    .bind(pid)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .map(|row| (row.settings, row.platform)))
}

impl Settings {
    pub fn configure(&self, platform: &str, edit: Edit) -> Api<Self> {
        let Edit {
            verify,
            named_checks,
            live_drive,
            mut packs,
            update_pack,
            revit_year,
        } = edit;
        if verify.contains('\0') || verify.len() > 8192 {
            return Err(bad("Invalid saved check."));
        }
        if live_drive
            .as_ref()
            .is_some_and(|s| s.contains('\0') || s.len() > 8192)
        {
            return Err(bad(
                "Live drive script must fit in 8192 bytes and contain no null characters.",
            ));
        }
        let named_checks = match named_checks {
            Some(list) => checks::normalize(&verify, &list).map_err(bad)?,
            None if self.named_checks == json!([]) => json!([]),
            None => {
                return Err(conflict(
                    "Refresh and confirm the additional checks on this environment.",
                ));
            }
        };
        configure_packs(&mut packs, &self.packs, platform)?;
        let mut versions = dev::versions(&packs);
        if update_pack
            .as_ref()
            .is_some_and(|p| !packs.contains(p) || !self.packs.contains(p))
        {
            return Err(bad("Choose an enabled add-on to update."));
        }
        for id in &packs {
            if self.packs.contains(id) && update_pack.as_ref() != Some(id) {
                versions[id] = self.pack_versions[id].clone();
            }
        }
        let revit = packs.iter().any(|id| id == "revit");
        let year = revit_year
            .as_deref()
            .unwrap_or(if revit { &self.revit_year } else { "" });
        if !year.is_empty() && (!revit || !dev::valid_year(year)) {
            return Err(bad(
                "Choose a four-digit Revit year with the Revit add-in enabled.",
            ));
        }
        Ok(Self {
            assignment_id: self.assignment_id,
            revision: self.revision,
            verify: verify.trim().into(),
            named_checks,
            live_drive: live_drive
                .as_deref()
                .map(str::trim)
                .unwrap_or(&self.live_drive)
                .into(),
            packs,
            pack_versions: versions,
            revit_year: year.into(),
        })
    }

    pub async fn save(
        &self,
        tx: &mut Tx<'_>,
        pid: Uuid,
        id: Uuid,
        next: &Self,
        make_active: bool,
    ) -> Api<()> {
        let changed = next.packs != self.packs
            || next.pack_versions != self.pack_versions
            || next.revit_year != self.revit_year
            || next.named_checks != self.named_checks;
        if changed || next.verify != self.verify || next.live_drive != self.live_drive {
            sqlx::query("UPDATE project_environments SET verify=$3,packs=$4,live_drive=$5,pack_versions=$6,revit_year=$7,named_checks=$8,revision=revision+1 WHERE project_id=$1 AND machine_id=$2 AND revision=$9 AND assignment_id=$10 RETURNING machine_id")
                .bind(pid).bind(id).bind(&next.verify).bind(&next.packs).bind(&next.live_drive)
                .bind(&next.pack_versions).bind(&next.revit_year).bind(&next.named_checks)
                .bind(self.revision).bind(self.assignment_id).fetch_one(&mut **tx).await?;
        }
        // A scenario-only edit advances the project revision, but does not
        // change a check that skips Live drive. Carry only still-current work
        // with it, never old evidence or work waiting for a merge.
        if make_active
            && !changed
            && next.verify == self.verify
            && next.live_drive != self.live_drive
        {
            sqlx::query(
                "UPDATE runs r SET environment_revision=p.environment_revision+1
                 FROM conversations c JOIN projects p ON p.id=c.project_id
                 WHERE p.id=$1 AND p.machine_id=$2 AND p.verify=$3 AND p.live_drive<>$4
                   AND r.conversation_id=c.id AND r.machine_id=p.machine_id
                   AND r.environment_revision=p.environment_revision AND r.kind IN ('build','sprint')
                   AND r.status IN ('queued','running') AND r.review_fingerprint IS NULL
                   AND r.delivery->>'live_drive' IS NULL",
            )
            .bind(pid).bind(id).bind(&next.verify).bind(&next.live_drive)
            .execute(&mut **tx).await?;
        }
        if make_active {
            activate(tx, pid, id, changed).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configure_adds_prerequisites_and_respects_removal() {
        let current = Settings {
            assignment_id: Uuid::nil(),
            revision: 1,
            verify: String::new(),
            named_checks: json!([]),
            live_drive: String::new(),
            packs: vec![],
            pack_versions: json!({}),
            revit_year: String::new(),
        };
        let edit = |packs: &[&str]| Edit {
            verify: String::new(),
            named_checks: None,
            live_drive: None,
            packs: packs.iter().map(|id| (*id).into()).collect(),
            update_pack: None,
            revit_year: None,
        };
        let configured = current.configure("windows", edit(&["revit"])).unwrap();
        assert_eq!(configured.packs, ["revit", "windows"]);
        assert_eq!(configured.pack_versions, dev::versions(&configured.packs));
        let Err(error) = configured.configure("windows", edit(&["revit"])) else {
            panic!("removing Windows should ask to remove Revit first");
        };
        assert_eq!(error.1, "Remove revit before removing windows.");
        assert!(configured.configure("windows", edit(&[])).unwrap().packs.is_empty());
    }
}
