//! An optional, administrator-supplied interaction on a fresh copy. The host
//! records what it observed. REV decides whether it exercises the agreed work.
use super::{Job, Outcome, checks::Stop, confirm, git, process, sandbox};
use crate::{App, outputs};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use tokio::fs;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub passed: bool,
    pub log: String,
    pub proofs: Vec<Proof>,
    pub omitted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Proof {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub sha256: String,
}

/// The most a reply with this much proof takes: base64, JSON escaping and the
/// transcript come on top.
pub(super) fn reply_limit(proof: usize) -> usize {
    proof / 3 * 4 + (4 << 20)
}

#[derive(Deserialize)]
pub(super) struct Observation {
    code: i32,
    #[serde(skip)]
    pub(super) note: String,
    pub(super) log: String,
    tcp: Option<u64>,
    files: Vec<(String, String)>,
    omitted: bool,
    /// The files left out, `[name, reason]`. None from older runners.
    #[serde(default)]
    skipped: Vec<(String, String)>,
    /// Benchmarks the scenario left, `[path, base64]`. None from older runners.
    #[serde(default)]
    benchmarks: Vec<(String, String)>,
}

// The delivery transaction already holds the run and its grants. Lock the
// exact captured files through the decision or publication. Expiry after
// completion only affects playback, never the saved judgment.
pub(crate) async fn confirm_proofs(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: Uuid,
) -> Result<()> {
    let missing = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(
           SELECT FROM runs r,
             jsonb_array_elements(r.delivery->'rounds') WITH ORDINALITY AS attempt(item,n),
             jsonb_array_elements(attempt.item#>'{drive,proofs}') AS proof
           WHERE r.id=$1 AND NOT EXISTS (
             SELECT FROM outputs o WHERE o.run_id=r.id AND o.drive_round=attempt.n
               AND o.id=(proof->>'id')::uuid AND o.name=proof->>'name' AND o.kind=proof->>'kind'
               AND (o.kept_at IS NOT NULL OR o.expires_at>clock_timestamp()) AND encode(sha256(o.bytes),'hex')=proof->>'sha256'
             FOR SHARE OF o
           )
         )",
    )
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    ensure!(
        !missing,
        "Live drive proof changed, expired or became unavailable. Verify again."
    );
    Ok(())
}

pub(crate) async fn copy_proofs(
    app: &App,
    run_id: Uuid,
    round: usize,
    receipt: &Receipt,
    path: &Path,
) -> Result<()> {
    for proof in &receipt.proofs {
        ensure!(
            Path::new(&proof.name).file_name() == Some(proof.name.as_ref()),
            "Invalid proof name"
        );
        let bytes = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT bytes FROM outputs WHERE run_id=$1 AND id=$2 AND drive_round=$3 AND name=$4
             AND kind=$5 AND (kept_at IS NOT NULL OR expires_at>now()) AND encode(sha256(bytes),'hex')=$6",
        )
        .bind(run_id)
        .bind(proof.id)
        .bind(i32::try_from(round)?)
        .bind(&proof.name)
        .bind(&proof.kind)
        .bind(&proof.sha256)
        .fetch_optional(&app.db)
        .await?
        .context("Live drive proof expired or unavailable")?;
        let mut file = fs::File::create_new(path.join(&proof.name)).await?;
        tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await?;
        file.sync_all().await?;
    }
    Ok(())
}

pub(crate) async fn run(
    app: &App,
    run_id: Uuid,
    job: &Job,
    candidate: &Outcome,
    script: &str,
    round: usize,
) -> Result<Receipt> {
    ensure!(
        !script.trim().is_empty() && script.len() <= 8192,
        "Configure Live drive in Admin → Environments"
    );
    ensure!(
        job.worktree.try_exists()?,
        "The candidate worktree is missing"
    );
    let mut checkout = git::Checkout::prepare(job).await?;
    if job.maintenance || job.bot_pr {
        confirm(&checkout, candidate).await?;
    }
    checkout.base.clone_from(&candidate.base);
    crate::delivery::current(app, run_id).await?;
    let tree = &candidate.tree;
    ensure!(
        !job.bot_pr || job.remote.is_none(),
        "Dependabot Live drive requires the local runner."
    );
    let script = super::local_script(script, job.bot_pr);
    let observed = observe(
        &checkout,
        tree,
        &script,
        &job.packs,
        round,
        job.remote.as_ref(),
        None,
        job.records.as_ref().map(|grant| &grant.bench),
        job.test_files.as_ref().map(|t| &t.project),
    )
    .await?;
    if job.maintenance || job.bot_pr {
        confirm(&checkout, candidate).await?;
    }
    crate::delivery::current(app, run_id).await?;
    record(app, run_id, tree, observed, round, None).await
}

pub(super) enum Guard<'a> {
    Acceptance(&'a sqlx::PgPool, Uuid),
    Baseline(&'a super::baseline::Lease<'a>),
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn observe(
    checkout: &git::Checkout,
    tree: &str,
    script: &str,
    packs: &[String],
    round: usize,
    remote: Option<&super::dev::Remote>,
    guard: Option<Guard<'_>>,
    measured: Option<&crate::benchmarks::Bench>,
    tests: Option<&crate::test_files::Project>,
) -> Result<Observation> {
    let observed = if let Some(remote) = remote {
        let lease = match guard {
            Some(Guard::Baseline(lease)) => Some(lease),
            _ => None,
        };
        remote
            .drive(checkout, tree, script, packs, round, lease)
            .await?
    } else {
        let _lease = super::dev::lease(crate::environments::HERE).await;
        let flat = git::flat(checkout, tree).await?;
        let (checkout, tree) = flat
            .as_ref()
            .map_or((checkout, tree), |f| (&f.checkout, f.tree.as_str()));
        let browser = super::project_browsers(checkout, tree, packs).await?;
        let tests = match tests {
            Some(project) => project.checks(&checkout.path, tree).await?,
            None => None,
        };
        let scratch = super::scratch::drive()?;
        let dir = scratch.path().join("checkout");
        fs::create_dir(&dir).await?;
        git::task_copy(&checkout.path, tree, &dir).await?;
        if let Some(guard) = guard {
            ensure!(checkout.copy_matches(&dir, tree).await?);
            match guard {
                Guard::Acceptance(db, id) => {
                    crate::acceptance::authorized(db, id).await?;
                }
                Guard::Baseline(lease) => lease.authorized().await?,
            }
        }
        // A drive here that is stopped sends nothing back: read its copy.
        let _left =
            measured.and_then(|bench| Some(bench.reading(crate::benchmarks::folder(&dir)?)));
        let mut cmd = sandbox(&dir, &scratch, super::Sandbox::Offline)?;
        cmd.args(crate::components::browser::sandbox_args(packs, browser)?);
        if let Some(tests) = &tests {
            cmd.args(tests.sandbox_args());
        }
        cmd.args([
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--",
            "/usr/bin/python3",
            "-I",
            "-c",
            include_str!("../../scripts/subfloor-dev-runner"),
            "--observe",
        ]);
        let room = crate::scheduler::memory::room();
        let input =
            serde_json::to_vec(&json!({"script":script, "setup":super::check_setup(packs),
            "proof_bytes":room}))?;
        let (status, out, err) =
            process::execute(&mut cmd, &input, |p| process::capture(p, reply_limit(room))).await?;
        ensure!(
            status.success() && !out.truncated,
            "Live drive could not run in the local sandbox. {}",
            err.display()
        );
        let mut observation: Observation =
            serde_json::from_slice(&out.bytes).context("Missing Live drive observation")?;
        let (changed, untracked) = checkout.check_copy(&dir, tree, true).await?;
        if changed.as_ref().is_none_or(|paths| !paths.is_empty()) {
            return Err(Stop::ChangedFiles.with_output(
                super::checks::changed_paths(changed.into_iter().flatten()),
                &crate::vault::scrub::scrub(&observation.log),
            ));
        }
        observation.note_new_paths(untracked);
        observation
    };
    // Proof files are media and are not scanned. The transcript is text.
    let mut observed = observed;
    crate::vault::detect::seen(
        crate::vault::detect::At::new("live drive", crate::vault::detect::Direction::Command),
        &observed.log,
    );
    observed.log = if remote.is_some() {
        crate::vault::detect::box_output(&observed.log)
    } else {
        crate::vault::scrub::scrub_owned(observed.log)
    };
    Ok(observed)
}

impl Observation {
    pub(super) fn note_new_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        if self.code == 0 {
            self.note = super::checks::new_paths(paths);
        }
    }

    fn exit(&self) -> Result<i32> {
        if matches!(self.code, 126 | 127) {
            return Err(
                Stop::Unavailable(self.code.into()).error("Live drive command unavailable.")
            );
        }
        ensure!(
            self.log.len() <= 100_000,
            "Live drive response exceeded capture limits"
        );
        Ok(self.code)
    }
}

// Setup keeps only the outcome, not the transcript or files.
pub(super) fn baseline(observed: Observation) -> Result<(i32, bool)> {
    let code = observed.exit()?;
    let silent = observed.log.trim().is_empty()
        && !observed.files.iter().any(|(name, data)| {
            STANDARD
                .decode(data)
                .is_ok_and(|bytes| outputs::proof_format(name, &bytes).is_some())
        });
    Ok((code, silent))
}

impl Receipt {
    async fn save<'e>(
        &self,
        db: impl sqlx::PgExecutor<'e>,
        run: Uuid,
        round: usize,
        tree: &str,
        acceptance: Option<Uuid>,
    ) -> Result<()> {
        if let Some(id) = acceptance {
            sqlx::query("UPDATE acceptance_checks SET drive=$2 WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id")
                .bind(id).bind(sqlx::types::Json(self)).fetch_one(db).await?;
        } else {
            sqlx::query(
                "UPDATE runs SET delivery=jsonb_set(delivery,ARRAY['rounds',$2,'drive'],$3)
                WHERE id=$1 AND status='running' AND NOT cancel_requested
                AND delivery#>>ARRAY['rounds',$2,'tree']=$4 RETURNING id",
            )
            .bind(run)
            .bind((round - 1).to_string())
            .bind(sqlx::types::Json(self))
            .bind(tree)
            .fetch_one(db)
            .await?;
        }
        Ok(())
    }
}

pub(super) async fn record(
    app: &App,
    run: Uuid,
    tree: &str,
    observed: Observation,
    round: usize,
    acceptance: Option<Uuid>,
) -> Result<Receipt> {
    let code = observed.exit()?;
    let mut log = match acceptance {
        Some(_) => format!("Live drive · integrated tree {tree} · exit {code}"),
        None => format!("Live drive · round {round} · candidate {tree} · exit {code}"),
    };
    if let Some(n) = observed.tcp {
        log.push_str(&format!(
            "\nPrivate loopback · {n} accepted TCP connections"
        ));
    }
    let transcript = observed.log.replace('\0', "�");
    let result = |proofs: Vec<Proof>, omitted: bool, skipped: &[(String, String)]| {
        let mut log = log.clone();
        if !skipped.is_empty() {
            let skipped = crate::receipt::refused(skipped).replace(char::is_control, " ");
            log.push_str(&format!("\nNot taken as proof: {skipped}."));
        } else if omitted {
            log.push_str("\nSome proof files could not be saved.");
        }
        if !transcript.trim().is_empty() {
            log.push_str("\nScenario output\n");
            log.push_str(&transcript);
        } else if proofs.is_empty() {
            log.push_str("\nLive drive: no transcript or media.");
        }
        if !observed.note.is_empty() {
            log.push('\n');
            log.push_str(&observed.note);
        }
        Receipt {
            passed: code == 0,
            log,
            proofs,
            omitted,
        }
    };
    // A restart from here must not repeat the scenario. Publish any files
    // and their links in one later transaction, never one without the other.
    let mut skipped = observed.skipped;
    let omitted = observed.omitted || !skipped.is_empty();
    let exit = result(Vec::new(), omitted || !observed.files.is_empty(), &skipped);
    exit.save(&app.db, run, round, tree, acceptance).await?;
    let measured = crate::benchmarks::Bench::default();
    measured.sent(&observed.benchmarks);
    crate::benchmarks::store(&app.db, &measured, run, "DEV").await;
    if observed.files.is_empty() {
        return Ok(exit);
    }
    let mut tx = app.db.begin().await?;
    let mut files = Vec::new();
    for (name, data) in observed.files {
        match STANDARD.decode(data) {
            Ok(bytes) => files.push((name, bytes)),
            Err(_) => skipped.push((name, "it did not arrive whole".into())),
        }
    }
    let proofs = match outputs::proofs(&mut tx, run, round, files, acceptance).await {
        Ok((saved, refused)) => {
            skipped.extend(refused);
            saved
        }
        Err(e) => {
            eprintln!("Could not save the proof files of {run}: {e:#}");
            return Ok(exit);
        }
    };
    let receipt = result(proofs, omitted || !skipped.is_empty(), &skipped);
    receipt.save(&mut *tx, run, round, tree, acceptance).await?;
    tx.commit().await?;
    Ok(receipt)
}
