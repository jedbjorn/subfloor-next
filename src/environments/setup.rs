//! Shared setup evidence is scoped to the machine, connection revision,
//! versioned pack and (for Revit) selected year. No project data or raw logs.
use super::{Actor, HERE, PROBES, Tx, lock_admin};
use crate::{
    Api, App,
    auth::Operator,
    bad, conflict,
    runner::dev::{self, Machine, Pack},
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

fn contains(array: &Value, id: &str) -> bool {
    array
        .as_array()
        .is_some_and(|v| v.iter().any(|entry| entry == id))
}

pub(crate) fn prerequisites<'a>(
    pack: &Pack,
    probe: &'a Value,
    year: &str,
) -> Option<(&'static str, &'a str)> {
    if probe["runner"] != true {
        return Some((
            "unknown",
            probe["detail"]
                .as_str()
                .unwrap_or("Check the dev machine and pair its runner."),
        ));
    }
    if !contains(&probe["tools"], pack.id) {
        return Some(("missing", pack.setup));
    }
    if pack.requires.is_some_and(|p| !contains(&probe["tools"], p)) {
        return Some((
            "missing",
            "Restore the Windows add-on with PowerShell and Git.",
        ));
    }
    if (probe["legacy"] == true && pack.version != 1)
        || (probe["legacy"] != true && !matches_version(pack, &probe["pack_versions"]))
    {
        return Some((
            "unsupported",
            "Update the paired dev runner to support this add-on version.",
        ));
    }
    if !year.is_empty() {
        if probe["setup_test"] != true {
            return Some((
                "unsupported",
                "Update the paired runner to check and use a specific Revit year.",
            ));
        }
        if !contains(&probe["revit_years"], year) {
            return Some((
                "missing",
                "Install the selected Revit year or choose an installed year for this project.",
            ));
        }
    }
    None
}

fn matches_version(pack: &Pack, versions: &Value) -> bool {
    versions[pack.id] == pack.version
        && pack.requires.is_none_or(|id| dev::compatible(id, versions))
}

fn unavailable(pack: &Pack, probe: &Value) -> Option<&'static str> {
    if probe["setup_test"] != true
        && contains(&probe["tools"], "linux")
        && probe["runner_version"].is_string()
    {
        Some("Tools detected. Check Bubblewrap and user namespaces on the Linux dev runner.")
    } else if probe["setup_test"] != true {
        Some("Tools detected. Update the paired runner to test setup.")
    } else if !contains(&probe["test_packs"], pack.id) {
        Some(if matches!(pack.id, "pm2" | "postgres") {
            "Tools detected. Use a Linux dev runner with Bubblewrap for this isolated setup test."
        } else {
            "Tools detected. This runner cannot perform the isolated setup test."
        })
    } else {
        None
    }
}

pub(super) fn readiness(target: &Value, machine: &Value, inventory: &Value) -> Value {
    let probe = &machine["observation"];
    let mut result = json!({});
    for pack in dev::catalog()
        .iter()
        .filter(|p| contains(&target["packs"], p.id))
    {
        let year = if pack.id == "revit" {
            target["revit_year"].as_str().unwrap_or_default()
        } else {
            ""
        };
        let saved = &inventory["tests"][format!("{}{year}", pack.id)];
        let test = &saved["test"];
        let (state, detail) = if target["pack_versions"][pack.id] != pack.version {
            (
                "unsupported",
                "Review the bundled version and update this project's add-on.",
            )
        } else if !matches_version(pack, &target["pack_versions"]) {
            (
                "unsupported",
                "Review and update the required add-on version first.",
            )
        } else if probe["can_prepare"] == true && inventory["fresh"] == true {
            (
                if probe["runner"] == true {
                    "missing"
                } else {
                    "unknown"
                },
                probe["detail"]
                    .as_str()
                    .unwrap_or("Test setup to prepare this machine."),
            )
        } else if probe["runner"] != true
            && (machine["has_runner"] == false
                || (machine["kind"] != "local" && machine["runner"] == ""))
        {
            (
                "unknown",
                "Pair a dev runner on this machine, then test setup.",
            )
        } else if inventory["fresh"] != true {
            if machine["checked_at"].is_null() && test.is_null() {
                ("unknown", "Check the dev machine or test setup.")
            } else {
                ("stale", "Refresh the machine check or test setup again.")
            }
        } else if let Some(problem) = prerequisites(pack, probe, year) {
            problem
        } else if let Some(reason) = unavailable(pack, probe) {
            ("available", reason)
        } else if test.is_null() {
            (
                "available",
                "Tools detected. Test setup to verify this add-on.",
            )
        } else if saved["current"] != true
            || test["version"] != pack.version
            || test["machine_revision"] != machine["revision"]
            || test["runner_version"] != probe["runner_version"]
            || browsers_moved(pack, test, probe)
        {
            (
                "stale",
                "Test setup again to confirm the current tools and runner.",
            )
        } else {
            (
                test["status"].as_str().unwrap_or("unknown"),
                test["detail"].as_str().unwrap_or_default(),
            )
        };
        result[pack.id] = json!({"state":state,"detail":detail,"test":test});
    }
    result
}

// A browser test proves the version it read; newly prepared browsers need their own.
fn browsers_moved(pack: &Pack, test: &Value, probe: &Value) -> bool {
    let prepared = probe["components"]["playwright-browsers"]["version"].as_str();
    pack.id == "browser"
        && test["status"] == "passed"
        && test["observed"]
            .as_str()
            .and_then(|o| o.strip_prefix("Playwright "))
            .and_then(|o| o.split(' ').next())
            != prepared
}

// Filter the shared inventory to only the variants enabled on each target.
pub(super) fn describe(machines: &mut Value) {
    for machine in machines.as_array_mut().into_iter().flatten() {
        let inventory = machine
            .as_object_mut()
            .unwrap()
            .remove("inventory")
            .unwrap_or_default();
        if let Some(mut rows) = machine.as_object_mut().unwrap().remove("projects") {
            for project in rows.as_array_mut().into_iter().flatten() {
                project["readiness"] = readiness(project, machine, &inventory);
            }
            machine["projects"] = rows;
        } else {
            machine["readiness"] = readiness(machine, machine, &inventory);
        }
    }
}

// Once lost, a prerequisite cannot silently regain a previous green test.
// A changed capability invalidates scheduled work and integrated evidence for
// affected active projects, without touching saved commands or pack settings.
fn signature(p: &Pack, v: &Value) -> Value {
    json!([
        v["runner"],
        v["runner_version"],
        v["pack_versions"][p.id],
        contains(&v["tools"], p.id),
        p.requires
            .map(|dep| (contains(&v["tools"], dep), &v["pack_versions"][dep])),
        contains(&v["test_packs"], p.id),
        v["setup_test"],
        (p.id == "revit").then_some(&v["revit_years"]),
        (p.id == "browser").then_some(&v["components"]["playwright-browsers"]["version"])
    ])
}

pub(crate) async fn save(
    tx: &mut Tx<'_>,
    machine: &Machine,
    probe: &Value,
    token: Option<Uuid>,
) -> Api<(Value, bool)> {
    let prior = sqlx::query_scalar::<_, Option<Value>>(
        "SELECT m.observation FROM dev_machines m JOIN machine_maintenance s ON s.machine_id=m.id
         WHERE m.id=$1 AND m.revision=$2 AND (s.setup_until<=statement_timestamp() OR s.setup_id=$3)
         FOR UPDATE OF m FOR SHARE OF s",
    )
    .bind(machine.id)
    .bind(machine.revision)
    .bind(token)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        conflict("The machine changed or is testing setup. Refresh before checking again.")
    })?;
    let result = sqlx::query_scalar(
        "UPDATE dev_machines SET checked_at=clock_timestamp(),observation=$2 WHERE id=$1
         RETURNING jsonb_build_object('checked_at',checked_at,'observation',observation)",
    )
    .bind(machine.id)
    .bind(probe)
    .fetch_one(&mut **tx)
    .await?;
    let changed: Vec<_> = dev::catalog()
        .iter()
        .filter(|p| {
            p.platforms.contains(&machine.platform.as_str())
                && prior.as_ref().map_or_else(
                    || prerequisites(p, probe, "").is_some(),
                    |old| signature(p, old) != signature(p, probe),
                )
        })
        .map(|p| p.id)
        .collect();
    let mut refresh = false;
    if !changed.is_empty() {
        sqlx::query("UPDATE pack_tests SET invalidated=true WHERE machine_id=$1 AND pack=ANY($2)")
            .bind(machine.id)
            .bind(&changed)
            .execute(&mut **tx)
            .await?;
        refresh = sqlx::query("UPDATE projects p SET environment_revision=environment_revision+1 FROM dev_environments e
            WHERE p.id=e.project_id AND p.machine_id=e.machine_id AND p.machine_id=$1 AND e.packs && $2")
            .bind(machine.id).bind(&changed).execute(&mut **tx).await?.rows_affected()>0;
    }
    Ok((result, refresh))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    revision: i64,
    machine_revision: i64,
    pack: String,
}

struct Test {
    machine: Machine,
    token: Uuid,
    grant: Uuid,
    project: Uuid,
    revision: i64,
    pack: &'static Pack,
    year: String,
}

const CHANGED: &str = "The project, access or dev target changed. Refresh and test setup again.";
const BUSY: &str = "Wait for work or maintenance on this dev machine to finish.";

impl Test {
    async fn reserve(app: &App, login: &str, pid: Uuid, id: Uuid, r: Request) -> Api<Self> {
        let mut tx = app.db.begin().await?;
        lock_admin(&mut tx, pid, login).await?;
        let pack = dev::catalog()
            .iter()
            .find(|p| p.id == r.pack)
            .ok_or_else(|| bad("Unknown add-on."))?;
        let (packs, versions, year, grant) =
            sqlx::query_as::<_, (Vec<String>, Value, String, Uuid)>(
                "SELECT e.packs,e.pack_versions,e.revit_year,m.grant_id FROM dev_environments e
             JOIN members m ON m.project_id=e.project_id
             WHERE e.project_id=$1 AND e.machine_id=$2 AND e.revision=$3 AND m.login=$4",
            )
            .bind(pid)
            .bind(id)
            .bind(r.revision)
            .bind(login)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| conflict(CHANGED))?;
        let machine=sqlx::query_as::<_,Machine>(
            "SELECT d.* FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
             WHERE d.id=$1 AND d.revision=$2 AND NOT s.paused AND s.setup_until<=statement_timestamp()
             FOR SHARE OF d FOR UPDATE OF s")
            .bind(id).bind(r.machine_revision).fetch_optional(&mut *tx).await?
            .ok_or_else(||conflict("Refresh the machine and wait for maintenance or setup tests to finish."))?;
        dev::validate_packs(&packs, &machine.platform)?;
        if !packs.contains(&r.pack) {
            return Err(bad("Enable this add-on on the selected machine first."));
        }
        if !matches_version(pack, &versions) {
            return Err(conflict(
                "Review and update the add-on and its required versions first.",
            ));
        }
        if id == HERE {
            sqlx::query("SELECT pg_advisory_xact_lock(1820103371)")
                .execute(&mut *tx)
                .await?;
        }
        if crate::acceptance::busy(&mut tx, id).await? {
            return Err(conflict(BUSY));
        }
        let token = Uuid::new_v4();
        sqlx::query(
            "UPDATE machine_maintenance SET setup_until=clock_timestamp()+interval '60 seconds',
            setup_project=$2,setup_id=$3 WHERE machine_id=$1",
        )
        .bind(id)
        .bind(pid)
        .bind(token)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Self {
            machine,
            token,
            grant,
            project: pid,
            revision: r.revision,
            pack,
            year: if pack.id == "revit" {
                year
            } else {
                String::new()
            },
        })
    }

    async fn recheck(&self, tx: &mut Tx<'_>) -> Api<()> {
        sqlx::query("SELECT 1 FROM dev_environments e JOIN members m ON m.project_id=e.project_id
            JOIN dev_machines d ON d.id=e.machine_id JOIN machine_maintenance s ON s.machine_id=d.id
            WHERE e.project_id=$1 AND e.machine_id=$2 AND e.revision=$3 AND m.grant_id=$4 AND m.role='admin'
            AND d.revision=$5 AND s.setup_id=$6 AND s.setup_until>statement_timestamp() AND NOT s.paused
            AND $7=ANY(e.packs) AND ($7<>'revit' OR e.revit_year=$8)
            FOR SHARE OF e,m,d,s")
            .bind(self.project).bind(self.machine.id).bind(self.revision).bind(self.grant)
            .bind(self.machine.revision).bind(self.token).bind(self.pack.id).bind(&self.year).fetch_optional(&mut **tx).await?
            .ok_or_else(||conflict(CHANGED))?;
        Ok(())
    }

    // Managed guests can spend longer than a minute booting or returning.
    // Renew only this live reservation. Lost access stops the operation and
    // a disconnected client still leaves at most a minute on the token.
    async fn monitor(&self, app: &App) -> Api {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let mut tx = app.db.begin().await?;
            self.recheck(&mut tx).await?;
            sqlx::query("UPDATE machine_maintenance SET setup_until=clock_timestamp()+interval '60 seconds'
                         WHERE machine_id=$1 AND setup_id=$2 AND setup_until>clock_timestamp() AND NOT paused
                         RETURNING machine_id")
                .bind(self.machine.id).bind(self.token).fetch_optional(&mut *tx).await?
                .ok_or_else(|| conflict(CHANGED))?;
            tx.commit().await?;
        }
    }

    async fn run(&self, app: &App) -> Api {
        let _check = self.machine.checking(&app.db).await.map_err(conflict)?;
        let guest = self
            .machine
            .prepare_tagged_probe(app, _check.as_ref(), Some(self.project))
            .await
            .map_err(|e| conflict(&e.to_string()))?;
        let probe = self.machine.inspect(&app.cfg.state).await;
        let pack = self.pack;
        let receipt = exercise(app, &self.machine, pack, &self.year, &probe, async {
            let mut tx = app.db.begin().await?;
            self.recheck(&mut tx).await?;
            tx.commit().await?;
            Ok::<(), crate::ApiError>(())
        })
        .await?;
        super::boxes::lease::finish_probe(app, guest)
            .await
            .map_err(|e| conflict(&e.to_string()))?;
        let mut tx = app.db.begin().await?;
        self.recheck(&mut tx).await?;
        save(&mut tx, &self.machine, &probe, Some(self.token)).await?;
        let saved = save_test(&mut tx, &self.machine, pack, &self.year, &receipt).await?;
        tx.commit().await?;
        Ok(Json(saved))
    }
}

// Manual setup and ADM proposals use identical built-in tests and evidence.
// Their authority differs because a proposal may add a new pack or year.
pub(crate) async fn exercise<E>(
    app: &App,
    machine: &Machine,
    pack: &Pack,
    year: &str,
    probe: &Value,
    authorize: impl Future<Output = Result<(), E>> + Send,
) -> Result<Value, E> {
    let mut observed = String::new();
    let (status, detail) = if let Some((_, issue)) = prerequisites(pack, probe, year) {
        ("unknown", issue)
    } else if let Some(reason) = unavailable(pack, probe) {
        ("unknown", reason)
    } else {
        authorize.await?;
        match timeout(
            Duration::from_secs(25),
            machine.test_setup(&app.cfg.state, pack, year, &probe["runner_version"]),
        )
        .await
        {
            Ok(Ok(Some(proof))) => {
                observed = proof;
                ("passed", pack.test)
            }
            // The browser test reads Chrome's libraries: a failure names them.
            Ok(Ok(None)) if pack.id == "browser" => (
                "failed",
                crate::components::browser::failed(&machine.platform),
            ),
            Ok(Ok(None)) => ("failed", pack.setup),
            Ok(Err(_)) => (
                "unknown",
                "No matching setup result. Check the sandbox or paired runner and try again.",
            ),
            Err(_) => (
                "unknown",
                "The test timed out. Check the dev machine and try again.",
            ),
        }
    };
    let receipt = json!({"status":status,"detail":detail,"version":pack.version,"machine_revision":machine.revision,
            "runner_version":probe["runner_version"],"observed":observed});
    Ok(receipt)
}

pub(crate) async fn save_test(
    tx: &mut Tx<'_>,
    machine: &Machine,
    pack: &Pack,
    year: &str,
    receipt: &Value,
) -> sqlx::Result<Value> {
    let prior = sqlx::query_scalar::<_, Value>(
        "SELECT receipt FROM pack_tests WHERE machine_id=$1 AND pack=$2 AND revit_year=$3",
    )
    .bind(machine.id)
    .bind(pack.id)
    .bind(year)
    .fetch_optional(&mut **tx)
    .await?;
    if prior
        .as_ref()
        .is_some_and(|v| v["status"] != receipt["status"] || v["observed"] != receipt["observed"])
        || (prior.is_none() && receipt["status"] == "failed")
    {
        sqlx::query("UPDATE projects p SET environment_revision=environment_revision+1 FROM dev_environments e
                WHERE p.id=e.project_id AND p.machine_id=e.machine_id AND p.machine_id=$1
                AND $2=ANY(e.packs) AND ($2<>'revit' OR e.revit_year=$3)")
                .bind(machine.id).bind(pack.id).bind(year).execute(&mut **tx).await?;
    }
    let saved = sqlx::query_scalar::<_, Value>(
        "INSERT INTO pack_tests(machine_id,pack,revit_year,receipt) VALUES($1,$2,$3,$4)
             ON CONFLICT(machine_id,pack,revit_year) DO UPDATE SET receipt=excluded.receipt,
                checked_at=excluded.checked_at,invalidated=false
             RETURNING receipt||jsonb_build_object('checked_at',checked_at)",
    )
    .bind(machine.id)
    .bind(pack.id)
    .bind(year)
    .bind(receipt)
    .fetch_one(&mut **tx)
    .await?;
    Ok(saved)
}

pub(super) async fn test(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id)): Path<(Uuid, Uuid)>,
    Json(request): Json<Request>,
) -> Api {
    let _permit = PROBES
        .try_acquire()
        .map_err(|_| conflict("Two machine checks are running. Try again shortly."))?;
    let _harness = app.harness.try_read().map_err(|_| conflict(BUSY))?;
    let test = Test::reserve(&app, &login, pid, id, request).await?;
    let result = tokio::select! {
        result = test.run(&app) => result,
        stopped = test.monitor(&app) => stopped,
    };
    sqlx::query(
        "UPDATE machine_maintenance SET setup_until='-infinity',setup_id=NULL,setup_project=NULL
        WHERE machine_id=$1 AND setup_id=$2",
    )
    .bind(id)
    .bind(test.token)
    .execute(&app.db)
    .await?;
    app.changed();
    result
}
