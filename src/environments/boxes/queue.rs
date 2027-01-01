//! One request per batch, pinned only when a specific machine was requested.
use super::{Api, Caller, Uuid, Value, bad, conflict, images, json, lease, line, manage, rules};
use crate::changes::{About, What};

impl Caller {
    pub(super) const WAITING: &str =
        "EXISTS(SELECT FROM box_matches m JOIN box_queue q ON q.id=m.queue_id
        WHERE m.machine_id=l.machine_id AND q.project_id<>l.project_id)";
    pub(super) const YIELD: &str =
        "Another project is waiting. Finish this batch, clean up and release the box first.";

    pub(super) async fn take(
        &self,
        name: Option<String>,
        image: Option<String>,
        (platform, capabilities): (Option<String>, Vec<String>),
        minutes: i64,
        why: String,
        key: Uuid,
    ) -> Api<Value> {
        match image.as_deref() {
            None | Some("fresh" | "ready") => {}
            Some(_) => return Err(bad("Ask for fresh or ready.")),
        }
        let why = line(&why, 80, "Use a single-line reason of up to 80 characters.")?;
        if !(5..=rules::MAX_MINUTES).contains(&minutes) {
            return Err(bad("Lease length must be 5–1440 minutes."));
        }
        let app = &self.app;
        if !matches!(
            platform.as_deref(),
            None | Some("linux" | "macos" | "windows")
        ) || capabilities.len() > 32
            || !capabilities.iter().all(|s| tool(s))
        {
            return Err(bad("Use a supported platform and executable names."));
        }
        let name = name.as_deref().map(str::trim);
        if let Some(reply) = self
            .current(
                key,
                name,
                image.as_deref(),
                platform.as_deref(),
                &capabilities,
            )
            .await?
        {
            return Ok(reply);
        }
        // A name resolves once, to a stable guest. No transport probe and no
        // choice of guest for a flexible request until the goal is committed.
        let machine = match name {
            Some(name) => Some(
                self.named(name, image.as_deref(), platform.as_deref())
                    .await?,
            ),
            None => {
                // No one waits for a machine that is never lent.
                let windows: bool = sqlx::query_scalar(
                    "SELECT $1::text IS NOT DISTINCT FROM 'windows' OR $1 IS NULL
                        AND coalesce((SELECT bool_and(platform='windows') FROM test_boxes WHERE live),false)",
                )
                .bind(&platform)
                .fetch_one(&app.db)
                .await?;
                if windows {
                    return Err(conflict(lease::NOT_LENT));
                }
                None
            }
        };
        let inserted = sqlx::query(
            "INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,
                request_key,seen_until,image,platform,capabilities,grant_id,environment_revision)
             SELECT $1,$2,'run',r.id,c.project_id,c.owner_login,c.role,$4,$5,$6,
                now(),$7,$8,$9,m.grant_id,p.environment_revision
             FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
             JOIN members m ON m.project_id=p.id AND m.login=c.owner_login WHERE r.id=$3
             AND NOT EXISTS(SELECT FROM box_leases l WHERE l.run_id=r.id)
             ON CONFLICT DO NOTHING",
        )
        .bind(machine)
        .bind(rules::lane(&self.login))
        .bind(self.run)
        .bind(&why)
        .bind(minutes as i32)
        .bind(key)
        .bind(&image)
        .bind(&platform)
        .bind(&capabilities)
        .execute(&app.db)
        .await?;
        if inserted.rows_affected() > 0 {
            app.changed_in(What::about(About::Machines));
            lease::poke();
        }
        self.current(
            key,
            name,
            image.as_deref(),
            platform.as_deref(),
            &capabilities,
        )
        .await?
        .ok_or_else(|| conflict("This test box request has ended."))
    }

    // A CLI wait limit is an explicit withdrawal, not a lost heartbeat.
    // If promotion won the race, LIVE withdraws the grant as well; only
    // the normal return path may remove the lease.
    pub(super) async fn cancel(&self, key: Uuid) -> Api<Value> {
        let cancelled = sqlx::query(
            "UPDATE box_queue SET status='cancelled',finished_at=now(),end_reason='The person stopped or cancelled it'
                  WHERE run_id=$1 AND request_key=$2 AND finished_at IS NULL",
        )
        .bind(self.run)
        .bind(key)
        .execute(&self.app.db)
        .await?;
        if cancelled.rows_affected() == 0 {
            return Err(conflict("This test box request has ended."));
        }
        self.app.changed_in(What::about(About::Machines));
        lease::poke();
        Ok(json!({"state":"cancelled"}))
    }

    async fn named(&self, name: &str, image: Option<&str>, platform: Option<&str>) -> Api<Uuid> {
        let (machine, paused, dirty, ready) = sqlx::query_as::<_, (Uuid, bool, bool, bool)>(
            "SELECT p.machine_id,p.paused,p.state='needs_look' AND b.look->>'reason' NOT IN ('access','setup','capability'),
                EXISTS(SELECT FROM box_current_ready i WHERE i.machine_id=p.machine_id AND i.project_id=$3)
             FROM dev_machines d JOIN box_aliases a ON a.machine_id=d.id
             JOIN box_admission p ON p.machine_id=a.box_id JOIN test_boxes b ON b.machine_id=p.machine_id
             WHERE lower(d.name)=lower($1) AND p.live AND ($2::text IS NULL OR p.reset='snapshots')
                AND ($4::text IS NULL OR p.platform=$4)",
        )
        .bind(name).bind(image).bind(self.project).bind(platform)
        .fetch_optional(&self.app.db).await?
        .ok_or_else(|| conflict("No matching test box."))?;
        manage::shared_route(&self.app, machine).await?;
        if paused {
            return Err(conflict("This test box is paused."));
        }
        if dirty {
            return Err(conflict(lease::NEEDS_LOOK));
        }
        if image == Some("ready") && !ready {
            return Err(conflict(images::NO_READY));
        }
        Ok(machine)
    }

    // A resumed turn need not remember the mailbox key. Return the original
    // one for subsequent polls and cancellation of this exact batch.
    async fn current(
        &self,
        key: Uuid,
        name: Option<&str>,
        image: Option<&str>,
        platform: Option<&str>,
        tools: &[String],
    ) -> Api<Option<Value>> {
        #[derive(sqlx::FromRow)]
        struct Existing {
            id: Option<Uuid>,
            request_key: Option<Uuid>,
            machine_id: Option<Uuid>,
            label: Option<String>,
            phase: Option<String>,
            problem: Option<String>,
            ended: bool,
            fits: bool,
            must_yield: bool,
            starting: bool,
        }
        let row = sqlx::query_as::<_,Existing>(&format!(
            "SELECT q.id,q.request_key,l.machine_id,d.name AS label,l.phase,q.problem,q.finished_at IS NOT NULL AS ended,
               coalesce((SELECT power='starting' FROM test_boxes b WHERE b.machine_id=l.machine_id),false) AS starting,
               (q.id IS NULL OR (q.image IS NOT DISTINCT FROM $4 AND q.platform IS NOT DISTINCT FROM $5
                 AND q.capabilities=$6))
               AND (($3::text IS NULL AND q.machine_id IS NULL) OR EXISTS(
                    SELECT FROM box_aliases a JOIN dev_machines m ON m.id=a.machine_id
                    WHERE a.box_id=coalesce(q.machine_id,l.machine_id) AND lower(m.name)=lower($3))) AS fits,
               q.status IS DISTINCT FROM 'preparing' AND l.request_key IS DISTINCT FROM $2 AND {} AS must_yield
             FROM (SELECT * FROM box_queue WHERE run_id=$1 AND (finished_at IS NULL OR request_key=$2)) q
             FULL JOIN (SELECT * FROM box_leases WHERE run_id=$1) l ON l.request_id=q.id
             LEFT JOIN dev_machines d ON d.id=coalesce(l.machine_id,q.machine_id)
             ORDER BY q.request_key=$2 DESC NULLS LAST LIMIT 1",Self::WAITING))
            .bind(self.run).bind(key).bind(name).bind(image).bind(platform).bind(tools)
            .fetch_optional(&self.app.db).await?;
        let Some(row) = row else { return Ok(None) };
        let label = row.label.as_deref().unwrap_or("a compatible test box");
        if row.ended {
            return Err(conflict(match row.problem.as_deref() {
                Some(lease::NOT_LENT) => lease::NOT_LENT,
                _ => "This test box request has ended.",
            }));
        }
        if row.phase.as_deref() == Some("releasing") {
            return Ok(Some(json!({"state":"waiting","box":label,"position":0})));
        }
        if !row.fits {
            return Err(conflict(
                "This run already has a different test box request.",
            ));
        }
        if row.must_yield {
            return Err(conflict(Self::YIELD));
        }
        if row.phase.as_deref() == Some("preparing") {
            let message = row.starting.then(|| format!("Starting {label}"));
            return Ok(Some(
                json!({"state":"preparing","box":label,"message":message,"request_key":row.request_key}),
            ));
        }
        if let Some(machine) = row.machine_id {
            self.holding().await?;
            return Ok(Some(self.held(machine).await?));
        }
        let position: i64 =
            sqlx::query_scalar("SELECT coalesce(min(position),0) FROM box_turns WHERE queue_id=$1")
                .bind(row.id)
                .fetch_one(&self.app.db)
                .await?;
        Ok(Some(
            json!({"state":"waiting","box":label,"position":position,"message":row.problem,"request_key":row.request_key}),
        ))
    }
}

pub(super) fn tool(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.+".contains(&c))
}
