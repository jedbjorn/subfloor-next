//! A sprint that goes on from one whose spec was wrong. The earlier sprint
//! stops, PLN corrects the spec with the person, and the new sprint starts on
//! the earlier one's branch: the units that landed there stay done, and PLN
//! plans only what is left or has to change.
//!
//! What it keeps is one part of the new sprint's own candidate from the
//! first round on, so the check, REV and the verification judge it again,
//! now against the corrected spec. Units that had not landed are dropped.
use super::*;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Linked {
    run: Uuid,
    /// The earlier sprint's number.
    number: i32,
    /// Its branch, with every unit that landed.
    tip: String,
    units: Vec<Kept>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Kept {
    title: String,
    #[serde(default)]
    summary: String,
}

/// The person's own sprint `$3` of a project, by number or by its run, where
/// units landed that no pull request merged.
const EARLIER: &str = "SELECT r.id,l.number,r.sprint_branch AS tip,r.delivery,r.status IN ('queued','running','blocked') AS open,
        (SELECT coalesce(jsonb_agg(jsonb_build_object('title',w.title,'summary',coalesce(w.summary,'')) ORDER BY w.position),'[]')
         FROM work_items w WHERE w.run_id=r.id AND w.landed IS NOT NULL) AS units
     FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN work_labels l ON l.run_id=r.id
     WHERE c.project_id=$1 AND c.owner_login=$2 AND r.kind='sprint' AND r.sprint_run IS NULL
       AND (l.number=$3 OR r.id=$4) AND r.status<>'verified'
       AND NOT EXISTS(SELECT FROM pull_requests p WHERE p.run_id=r.id AND p.state='merged')";

#[derive(sqlx::FromRow)]
struct Earlier {
    id: Uuid,
    number: i32,
    tip: Option<String>,
    delivery: Json<Plan>,
    open: bool,
    units: Json<Vec<Kept>>,
}

impl Earlier {
    fn keep(self) -> Option<Linked> {
        let mut units = self.delivery.0.linked.map(|l| l.units).unwrap_or_default();
        units.extend(self.units.0);
        let tip = self.tip.filter(|_| !units.is_empty())?;
        Some(Linked {
            run: self.id,
            number: self.number,
            tip,
            units,
        })
    }
}

/// What the launch form shows for `"continues": number`, or why the new
/// sprint starts from nothing.
pub(crate) async fn offer(
    db: &sqlx::PgPool,
    project: Uuid,
    login: &str,
    number: i32,
) -> sqlx::Result<Result<Value, String>> {
    let row = sqlx::query_as::<_, Earlier>(EARLIER)
        .bind(project)
        .bind(login)
        .bind(number)
        .bind(None::<Uuid>)
        .fetch_optional(db)
        .await?;
    let open = row.as_ref().is_some_and(|r| r.open);
    Ok(match row.map(Earlier::keep) {
        None => Err(format!(
            "#{number} is no unfinished sprint of yours. This one starts new."
        )),
        Some(None) => Err(format!(
            "Sprint #{number} has no finished units to keep. This one starts new."
        )),
        Some(Some(kept)) => {
            let units: Vec<_> = kept.units.iter().map(|u| &u.title).collect();
            Ok(json!({"id":kept.run,"number":number,"units":units,"stops":open}))
        }
    })
}

impl Plan {
    /// Start from the earlier sprint `run` and stop it, in the launch's own
    /// transaction: both happen or neither does.
    pub(crate) async fn link(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        project: Uuid,
        login: &str,
        run: Uuid,
    ) -> Api<()> {
        // Nothing lands on it from here on.
        sqlx::query("SELECT 1 FROM runs WHERE id=$1 FOR UPDATE")
            .bind(run)
            .execute(&mut **tx)
            .await?;
        let row = sqlx::query_as::<_, Earlier>(EARLIER)
            .bind(project)
            .bind(login)
            .bind(None::<i32>)
            .bind(run)
            .fetch_optional(&mut **tx)
            .await?;
        let kept = row.and_then(Earlier::keep).ok_or_else(|| {
            crate::conflict("That sprint ended or has no finished units to keep. Start a new one.")
        })?;
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
             WHERE c.project_id=$1 AND r.status IN ('queued','running','blocked')
               AND r.delivery#>>'{linked,run}'=$2)",
        )
        .bind(project)
        .bind(run.to_string())
        .fetch_one(&mut **tx)
        .await?;
        if taken {
            return Err(crate::conflict(
                "Another sprint already goes on from that one. Check Sprints.",
            ));
        }
        // Its units stop with it, by the same rule as Cancel.
        sqlx::query(
            "UPDATE runs SET cancel_requested=true,question=NULL,
                progress=CASE status WHEN 'running' THEN 'Stopping…' ELSE 'Stopped. A new sprint goes on from here.' END,
                finished_at=CASE WHEN status='running' THEN finished_at ELSE now() END,
                status=CASE status WHEN 'running' THEN 'running' ELSE 'cancelled' END
             WHERE id=$1 AND status IN ('queued','running','blocked')",
        )
        .bind(run)
        .execute(&mut **tx)
        .await?;
        self.linked = Some(kept);
        Ok(())
    }

    /// The finished units it began with: DEV's account of them for PLN to plan
    /// on, only what they were for those who judge the whole later.
    pub(super) fn kept_units(&self) -> Option<Value> {
        self.linked.as_ref().map(|l| {
            let units = match &self.plan {
                None => json!(l.units),
                Some(_) => l.units.iter().map(|u| json!({"title":u.title})).collect(),
            };
            json!({"from_sprint":l.number,"units":units})
        })
    }

    /// Told to PLN when it plans.
    pub(super) fn linked_note(&self) -> String {
        self.linked.as_ref().map_or_else(String::new, |l| {
            format!(
                "This sprint goes on from Sprint #{}, which stopped because its spec was wrong. candidate/ and changes.patch already hold its finished units, listed as kept_units. Keep them. The spec covers the whole; plan only what is left or has to change.\n",
                l.number
            )
        })
    }

    /// Told to REV: those approvals were given to another spec.
    pub(super) fn linked_review(&self) -> &'static str {
        if self.linked.is_some() && self.part.is_none() {
            "kept_units were finished under an earlier spec: judge them against this one.\n"
        } else {
            ""
        }
    }

    /// The kept units, for the pull request and the record.
    pub(super) fn linked_results(&self) -> Vec<(String, String)> {
        let kept = self.linked.iter().flat_map(|l| {
            l.units.iter().map(|u| {
                let from = format!("Kept from Sprint #{} · {}", l.number, u.title);
                (from, u.summary.clone())
            })
        });
        kept.collect()
    }
}

impl Sprint<'_> {
    /// Put the earlier sprint's branch in this one's fresh worktree. Again
    /// after a restart, it is there already.
    pub(super) async fn begin_linked(&self, job: &Job) -> Result<()> {
        let Some(linked) = &self.plan.linked else {
            return Ok(());
        };
        // The sprint's first step: this makes its worktree.
        runner::planned_checkout(job).await?;
        runner::branch::take_up(&job.worktree, &linked.tip)
            .await
            .with_context(|| format!("Sprint #{} could not be taken up", linked.number))
    }
}

/// The new sprint is saved: end the turns that still run in the one before.
pub(crate) async fn replaced(app: &App, run: Uuid) -> sqlx::Result<()> {
    crate::scheduler::interrupt(run);
    crate::conductor::parallel::stop_units(app, run).await
}
