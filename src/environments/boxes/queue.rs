//! One request per batch, pinned only when a specific machine was requested.
use super::{Api, Caller, Uuid, Value, bad, conflict, images, json, lease, line};
use crate::changes::{About, What};

impl Caller {
    pub(super) async fn take(
        &self,
        name: Option<String>,
        image: Option<String>,
        (platform, capabilities): (Option<String>, Vec<String>),
        why: String,
        key: Uuid,
    ) -> Api<Value> {
        match image.as_deref() {
            None | Some("fresh" | "ready") => {}
            Some(_) => return Err(bad("Ask for fresh or ready.")),
        }
        let why = line(&why, 80, "Use a single-line reason of up to 80 characters.")?;
        let app = &self.app;
        if !matches!(
            platform.as_deref(),
            None | Some("linux" | "macos" | "windows")
        ) || capabilities.len() > 32
            || !capabilities.iter().all(|s| tool(s))
        {
            return Err(bad("Use a supported platform and executable names."));
        }
        let mut capabilities = capabilities;
        if capabilities.iter().any(|tool| tool == "rust") {
            capabilities.retain(|tool| tool != "rust");
            capabilities.extend(["rustc".into(), "cargo".into()]);
        }
        capabilities.sort_unstable();
        capabilities.dedup();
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
            None => None,
        };
        self.meets(
            machine,
            platform.as_deref(),
            image.as_deref(),
            &capabilities,
        )
        .await?;
        let inserted = sqlx::query(
            "INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,
                request_key,seen_until,image,platform,capabilities,grant_id,environment_revision)
             SELECT $1,$2,'run',r.id,c.project_id,c.owner_login,c.role,$4,$5,
                now(),$6,$7,$8,m.grant_id,p.environment_revision
             FROM runs r JOIN conversations c ON c.id=r.conversation_id LEFT JOIN projects p ON p.id=c.project_id
             LEFT JOIN members m ON m.project_id=p.id AND m.login=c.owner_login WHERE r.id=$3
             AND box_authorized(c.project_id,c.owner_login,c.role,r.id,NULL,m.grant_id,NULL,false)
             ON CONFLICT DO NOTHING",
        )
        .bind(machine)
        .bind(2_i16)
        .bind(self.run)
        .bind(&why)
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

    async fn meets(
        &self,
        machine: Option<Uuid>,
        platform: Option<&str>,
        image: Option<&str>,
        tools: &[String],
    ) -> Api<()> {
        let options: Vec<Vec<String>> = sqlx::query_scalar(
            "SELECT p.features ||
                CASE WHEN NOT p.features @> ARRAY['dedicated-gpu'] AND
                    (coalesce(jsonb_array_length(nullif(p.hardware->'graphics','null')),0)=0
                     OR p.hardware @> '{\"graphics\":[{\"dedicated\":null}]}')
                THEN ARRAY['dedicated-gpu'] ELSE '{}' END
             FROM box_features p JOIN test_boxes b USING(machine_id)
             WHERE p.live AND NOT p.paused AND (p.online OR b.domain IS NOT NULL)
               AND ($1::uuid IS NULL OR p.machine_id=$1)
               AND ($2::text IS NULL OR p.platform=$2)
               AND ($3::text IS NULL OR p.reset='snapshots')
               AND (b.reset='rolling' OR b.state='idle'
                    OR b.state='needs_look' AND box_in_hand(b.look,p.paused))
               AND ($3 IS DISTINCT FROM 'ready' OR EXISTS(
                   SELECT FROM box_current_ready i WHERE i.machine_id=p.machine_id AND i.project_id=$4))",
        )
        .bind(machine).bind(platform).bind(image).bind(self.project)
        .fetch_all(&self.app.db).await?;
        if options.is_empty() {
            return Err(conflict(&format!(
                "No available {}box in the pool meets the request.",
                platform.map(|p| format!("{p} ")).unwrap_or_default()
            )));
        }
        let missing = options
            .iter()
            .map(|options| {
                tools
                    .iter()
                    .filter(|tool| !options.contains(tool))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .min_by_key(Vec::len)
            .unwrap_or_default();
        if !missing.is_empty() {
            return Err(conflict(&format!(
                "No box has everything requested. The closest box is missing {}. Take a box and install what is missing.",
                missing.join(", ")
            )));
        }
        Ok(())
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

    pub(in crate::environments) async fn withdraw_waiting(&self, name: Option<&str>) -> Api<Value> {
        let key = sqlx::query_scalar(
            "SELECT q.request_key FROM box_queue q
             WHERE q.run_id=$1 AND q.finished_at IS NULL AND q.status IN ('waiting','blocked','preparing')
               AND ($2::text IS NULL OR EXISTS(
                   SELECT FROM dev_machines d LEFT JOIN box_aliases a ON a.machine_id=d.id
                   WHERE lower(d.name)=lower($2) AND (
                       coalesce(a.box_id,d.id)=coalesce(q.machine_id,q.last_machine)
                       OR EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id AND m.machine_id=coalesce(a.box_id,d.id)))))
             ORDER BY q.created_at DESC LIMIT 1",
        ).bind(self.run).bind(name).fetch_optional(&self.app.db).await?
            .ok_or_else(|| conflict("This turn is not holding or waiting for that box."))?;
        self.cancel(key).await?;
        Ok(json!({"state":"withdrawn","message":"Withdrew the request for a box."}))
    }

    async fn named(&self, name: &str, image: Option<&str>, platform: Option<&str>) -> Api<Uuid> {
        let (machine, paused, offline, problem, ready) =
            sqlx::query_as::<_, (Uuid, bool, Option<String>, Option<String>, bool)>(
            "SELECT p.machine_id,p.paused,CASE WHEN NOT p.online AND b.domain IS NULL THEN
                CASE WHEN b.platform IN ('windows','macos') THEN d.name||': '||box_sleep_note(b.last_seen,false)
                     ELSE d.name||' is offline.' END END,
                CASE WHEN p.reset='snapshots' AND p.state='needs_look' AND NOT coalesce(box_in_hand(b.look,p.paused),false)
                     THEN coalesce(b.look->>'note',$5) END,
                EXISTS(SELECT FROM box_current_ready i WHERE i.machine_id=p.machine_id AND i.project_id=$3)
             FROM dev_machines d LEFT JOIN box_aliases a ON a.machine_id=d.id
             JOIN box_admission p ON p.machine_id=coalesce(a.box_id,d.id) JOIN test_boxes b ON b.machine_id=p.machine_id
             WHERE lower(d.name)=lower($1) AND p.live AND ($2::text IS NULL OR p.reset='snapshots')
                AND ($4::text IS NULL OR p.platform=$4)",
        )
        .bind(name).bind(image).bind(self.project).bind(platform).bind(lease::NEEDS_LOOK)
        .fetch_optional(&self.app.db).await?
        .ok_or_else(|| conflict("No matching test box."))?;
        if paused {
            return Err(conflict("This test box is paused."));
        }
        if let Some(offline) = offline {
            return Err(conflict(&offline));
        }
        if let Some(problem) = problem {
            return Err(conflict(&crate::vault::detect::box_output(&problem)));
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
            starting: bool,
        }
        let row = sqlx::query_as::<_, Existing>(
            "SELECT q.id,q.request_key,l.machine_id,d.name AS label,l.phase,q.problem,
                q.finished_at IS NOT NULL AS ended,
                coalesce(b.power='starting',false) AS starting,
                ($3::text IS NULL OR EXISTS(
                    SELECT FROM dev_machines n LEFT JOIN box_aliases a ON a.machine_id=n.id
                    WHERE lower(n.name)=lower($3) AND coalesce(a.box_id,n.id)=coalesce(l.machine_id,q.machine_id)
                )) AS fits
             FROM box_queue q LEFT JOIN box_leases l ON l.request_id=q.id AND l.run_id=$1
             LEFT JOIN dev_machines d ON d.id=coalesce(l.machine_id,q.machine_id)
             LEFT JOIN test_boxes b ON b.machine_id=l.machine_id
             WHERE q.run_id=$1 AND (q.request_key=$2 OR (q.finished_at IS NULL AND (
                ($3::text IS NULL AND q.machine_id IS NULL AND q.image IS NOT DISTINCT FROM $4
                   AND q.platform IS NOT DISTINCT FROM $5 AND q.capabilities=$6)
                OR EXISTS(SELECT FROM dev_machines n LEFT JOIN box_aliases a ON a.machine_id=n.id
                    WHERE lower(n.name)=lower($3) AND coalesce(a.box_id,n.id)=coalesce(l.machine_id,q.machine_id))
             )))
             ORDER BY (q.request_key=$2) DESC, (l.phase='held') DESC NULLS LAST, q.created_at LIMIT 1",
        ).bind(self.run).bind(key).bind(name).bind(image).bind(platform).bind(tools)
            .fetch_optional(&self.app.db).await?;
        let Some(row) = row else { return Ok(None) };
        let label = row.label.as_deref().unwrap_or("a compatible test box");
        if row.ended {
            return Err(conflict(
                row.problem
                    .as_deref()
                    .unwrap_or("This checkout request has ended."),
            ));
        }
        if row.phase.as_deref() == Some("releasing") {
            return Ok(Some(json!({"state":"waiting","box":label,"position":0})));
        }
        if !row.fits {
            return Err(conflict(
                "This run already has a different test box request.",
            ));
        }
        // A missing tool can make the request impossible. A failed reset or
        // connection leaves a durable waiter that can use the next good box.
        if let (Some(problem), Some(id)) = (row.problem.as_deref(), row.id)
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM box_capability_gaps g WHERE g.queue_id=$1 AND g.cause IS NULL)
                    AND NOT EXISTS(SELECT FROM box_matches m JOIN test_boxes b USING(machine_id)
                        WHERE m.queue_id=$1 AND (b.reset='rolling' OR b.state='idle'))",
            )
            .bind(id)
            .fetch_one(&self.app.db)
            .await?
        {
            sqlx::query("UPDATE box_queue SET status='finished',finished_at=now() WHERE id=$1 AND status='blocked'")
                .bind(id).execute(&self.app.db).await?;
            return Err(conflict(problem));
        }
        if row.phase.as_deref() == Some("preparing") {
            let message = row.problem.or_else(|| row.starting.then(|| format!("Starting {label}")));
            return Ok(Some(
                json!({"state":"preparing","box":label,"message":message,"request_key":row.request_key}),
            ));
        }
        if let Some(machine) = row.machine_id {
            self.holding_on(machine).await?;
            return Ok(Some(self.held(machine).await?));
        }
        let position: i64 =
            sqlx::query_scalar("SELECT coalesce(min(position),0) FROM box_turns WHERE queue_id=$1")
                .bind(row.id)
                .fetch_one(&self.app.db)
                .await?;
        let busy: Option<String> = sqlx::query_scalar(
            "SELECT format('%s has %s since %s UTC.',
                           CASE WHEN l.role IN ('PLN','DEV','REV','ADM','OPS') THEN l.role
                                ELSE 'Host work' END, d.name,
                           to_char(l.taken_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI'))
             FROM box_matches m JOIN box_leases l ON l.machine_id=m.machine_id
             JOIN dev_machines d ON d.id=l.machine_id
             WHERE m.queue_id=$1 ORDER BY l.taken_at LIMIT 1",
        )
        .bind(row.id)
        .fetch_optional(&self.app.db)
        .await?;
        let detail = sqlx::query_scalar::<_, String>(
            "SELECT CASE WHEN s.setup_until>now() THEN d.name||' is being set up.'
                         WHEN NOT b.online AND b.platform IN ('windows','macos')
                              THEN box_sleep_note(b.last_seen,b.domain IS NOT NULL)
                         WHEN NOT b.online AND b.domain IS NULL THEN d.name||' is offline.'
                         WHEN b.operation IS NOT NULL THEN d.name||' is finishing host work.'
                         ELSE coalesce(b.look->>'note', 'Waiting for a free box.') END
             FROM box_queue q JOIN test_boxes b ON b.machine_id=coalesce(q.machine_id,q.last_machine)
             JOIN dev_machines d ON d.id=b.machine_id JOIN machine_maintenance s ON s.machine_id=b.machine_id
             WHERE q.id=$1",
        ).bind(row.id).fetch_optional(&self.app.db).await?;
        let message = row
            .problem
            .or(busy)
            .or(detail)
            .map(|why| crate::vault::detect::box_output(&why));
        Ok(Some(
            json!({"state":"waiting","box":label,"position":position,"message":message,"request_key":row.request_key}),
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
