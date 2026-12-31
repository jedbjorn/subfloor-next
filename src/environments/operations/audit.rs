//! A read-only audit of the server for its owner, built on the host from
//! what the owner can already see in the app. Vault entries by name, scope
//! and age only: never a value, a hint, a note or an endpoint. No files are
//! read beyond the size walk the owner's own disk check makes.
use super::*;
use command::AuditPart;
use std::fmt::Write as _;

/// Keys older than this are called out.
const OLD_KEY_DAYS: i64 = 90;
/// Lines per section before the rest is counted.
const LINES: usize = 40;

fn days(n: i64) -> String {
    match n {
        i64::MIN..=0 => "today".into(),
        1 => "1 day".into(),
        n => format!("{n} days"),
    }
}

fn ago(n: Option<i64>) -> String {
    match n {
        None => "never".into(),
        Some(i64::MIN..=0) => "today".into(),
        Some(n) => format!("{} ago", days(n)),
    }
}

fn minutes(n: i64) -> String {
    match n {
        i64::MIN..=59 => format!("{} min", n.max(0)),
        60..=2879 => format!("{} h", n / 60),
        n => format!("{} days", n / 1440),
    }
}

fn size(bytes: i64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes.max(0) as f64;
    if b >= 1024.0 * MIB {
        format!("{:.1} GiB", b / 1024.0 / MIB)
    } else {
        format!("{:.1} MiB", b / MIB)
    }
}

struct Section {
    title: &'static str,
    lines: Vec<String>,
}

impl Section {
    fn new(title: &'static str) -> Self {
        Self {
            title,
            lines: Vec::new(),
        }
    }
    fn push(&mut self, line: String) {
        self.lines.push(line);
    }
    fn render(&self, out: &mut String) {
        let _ = write!(out, "\n\n{}", self.title);
        if self.lines.is_empty() {
            out.push_str("\n- nothing to report");
        }
        for line in self.lines.iter().take(LINES) {
            let _ = write!(out, "\n- {line}");
        }
        if self.lines.len() > LINES {
            let _ = write!(out, "\n- and {} more", self.lines.len() - LINES);
        }
    }
}

impl Session<'_> {
    pub(super) async fn audit(
        &mut self,
        parts: &[AuditPart],
        inventory: &[Choice],
        handles: &Handles,
    ) -> Api<()> {
        let all = [
            AuditPart::Access,
            AuditPart::Keys,
            AuditPart::Machines,
            AuditPart::Updates,
            AuditPart::Disk,
            AuditPart::Work,
        ];
        let parts: Vec<_> = all
            .into_iter()
            .filter(|p| parts.is_empty() || parts.contains(p))
            .collect();
        drop(self.begin(None).await?);
        self.progress("Auditing the server").await;
        let mut out = String::from("Audit of this server (read-only).");
        for part in parts {
            let section = match part {
                AuditPart::Access => self.access(handles).await?,
                AuditPart::Keys => self.keys(handles).await?,
                AuditPart::Machines => self.machines(inventory).await?,
                AuditPart::Updates => self.updates(handles).await,
                AuditPart::Disk => self.disk(handles).await?,
                AuditPart::Work => self.stuck(handles).await?,
            };
            section.render(&mut out);
        }
        self.note(&out).await
    }

    async fn access(&self, handles: &Handles) -> Api<Section> {
        let mut s = Section::new("Access");
        let remote = self.app.access().host.is_some();
        s.push(format!(
            "Remote access over the tailnet is {}.",
            if remote { "on" } else { "off" }
        ));
        let ids: Vec<Uuid> = handles.projects.iter().map(|(_, p)| p.id).collect();
        let members = sqlx::query_as::<_, (Uuid, String, String)>(
            "SELECT project_id,login,role FROM members WHERE project_id=ANY($1)
             ORDER BY project_id,login<>$2,role,login",
        )
        .bind(&ids)
        .bind(LOCAL)
        .fetch_all(&self.app.db)
        .await?;
        let invited = sqlx::query_as::<_, (Uuid, String, String, i64)>(
            "SELECT project_id,login,role,(extract(epoch FROM now()-invited_at)/86400)::bigint
             FROM project_invitations WHERE project_id=ANY($1) ORDER BY project_id,invited_at",
        )
        .bind(&ids)
        .fetch_all(&self.app.db)
        .await?;
        for (handle, p) in &handles.projects {
            let people: Vec<_> = members
                .iter()
                .filter(|m| m.0 == p.id)
                .map(|m| {
                    if m.1 == LOCAL {
                        format!("you ({})", m.2)
                    } else {
                        format!("{} ({})", json!(m.1), m.2)
                    }
                })
                .collect();
            let mut line = format!("{handle} {}: {}", json!(p.name), people.join(", "));
            let pending: Vec<_> = invited
                .iter()
                .filter(|i| i.0 == p.id)
                .map(|i| format!("{} ({}, {} ago)", json!(i.1), i.2, days(i.3)))
                .collect();
            if !pending.is_empty() {
                let _ = write!(line, ". Invited, not yet accepted: {}", pending.join(", "));
            }
            s.push(line);
        }
        Ok(s)
    }

    async fn keys(&self, handles: &Handles) -> Api<Section> {
        type Key = (
            String,
            String,
            Option<Uuid>,
            i64,
            Option<i64>,
            Option<i64>,
            Option<String>,
            bool,
        );
        let mut s = Section::new("Vault keys (names and ages only)");
        let rows = sqlx::query_as::<_, Key>(
            "SELECT left(name,80),kind,project_id,
                (extract(epoch FROM now()-coalesce(rotated_at,created_at))/86400)::bigint,
                (extract(epoch FROM expires_at-now())/86400)::bigint,
                (extract(epoch FROM now()-last_used_at)/86400)::bigint,
                check_status,sealed IS NULL
             FROM vault_entries WHERE owner_login='local' ORDER BY coalesce(rotated_at,created_at),lower(name) LIMIT 200",
        )
        .fetch_all(&self.app.db)
        .await?;
        for (name, kind, project, age, expires, used, check, empty) in rows {
            let scope = match project {
                None => "global".to_owned(),
                Some(id) => handles
                    .project_handle(id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| "a project you are not in".into()),
            };
            let mut line = format!(
                "{} ({kind}, {scope}): {} since set or rotated",
                json!(name),
                days(age)
            );
            if age >= OLD_KEY_DAYS {
                line.push_str(&format!(", over {OLD_KEY_DAYS} days"));
            }
            line.push_str(&match used {
                Some(_) => format!(", last used {}", ago(used)),
                None => ", never used".into(),
            });
            if let Some(d) = expires {
                line.push_str(&if d < 0 {
                    ", expired".to_owned()
                } else {
                    format!(", expires in {}", days(d))
                });
            }
            if let Some(check) = check {
                line.push_str(&format!(", last test {check}"));
            }
            if empty {
                line.push_str(", needs its value entered again");
            }
            s.push(line);
        }
        Ok(s)
    }

    async fn machines(&self, inventory: &[Choice]) -> Api<Section> {
        type Row = (
            Uuid,
            String,
            String,
            String,
            bool,
            Option<i64>,
            Option<bool>,
            bool,
            i64,
            Option<String>,
            Option<String>,
            Option<i64>,
            bool,
        );
        let mut s = Section::new("Machines (the server does not record when a runner was paired)");
        let rows = sqlx::query_as::<_, Row>(
            "SELECT d.id,left(d.name,64),d.kind,d.platform,d.kind='local' OR d.runner<>'',
                (extract(epoch FROM now()-d.checked_at)/86400)::bigint,(d.observation->>'runner')::boolean,
                s.paused,(SELECT count(*) FROM dev_environments e WHERE e.machine_id=d.id),
                b.reset,CASE WHEN NOT b.live THEN 'test tag unverified'
                  WHEN NOT b.online AND b.power IS DISTINCT FROM 'off' AND b.reset='rolling' AND b.state='idle' THEN 'offline'
                  WHEN b.state='needs_look' THEN 'needs a look' ELSE b.state END,(extract(epoch FROM now()-b.checked_at)/86400)::bigint,
                EXISTS(SELECT FROM box_leases l WHERE l.machine_id=d.id)
             FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
             LEFT JOIN test_boxes b ON b.machine_id=d.id ORDER BY d.kind<>'local',lower(d.name) LIMIT 64",
        )
        .fetch_all(&self.app.db)
        .await?;
        for r in rows {
            let handle = inventory
                .iter()
                .find(|c| c.registered.as_ref().is_some_and(|m| m.machine.id == r.0))
                .map(|c| c.handle.as_str())
                .unwrap_or("-");
            let mut line = format!("{handle} {} ({}, {})", json!(r.1), r.2, r.3);
            if let Some(mode) = &r.9 {
                let _ = write!(
                    line,
                    ": {mode} test box, {}, census {}",
                    if r.12 {
                        "in use"
                    } else {
                        r.10.as_deref().unwrap_or("unknown")
                    },
                    ago(r.11)
                );
            } else {
                let _ = write!(
                    line,
                    ": runner {}, last check {}",
                    match (r.4, r.6) {
                        _ if r.2 == "local" => "on this server",
                        (false, _) => "not set up",
                        (true, Some(true)) => "answered",
                        (true, Some(false)) => "did not answer",
                        (true, None) => "configured",
                    },
                    ago(r.5)
                );
            }
            let _ = match r.8 {
                _ if r.9.is_some() => write!(line, ", shared test pool, {} selected for dev", r.8),
                0 => write!(line, ", no project attached"),
                1 => write!(line, ", 1 project attached"),
                n => write!(line, ", {n} projects attached"),
            };
            if r.7 {
                line.push_str(", paused");
            }
            s.push(line);
        }
        // What agents ran there, newest first. The output is never kept.
        type Command = (
            i64,
            String,
            String,
            String,
            Option<String>,
            String,
            String,
            Option<i32>,
        );
        let commands = sqlx::query_as::<_, Command>(
            "SELECT (extract(epoch FROM now()-k.started_at)/60)::bigint,left(k.machine,64),k.login,k.role,
                left(p.name,64),left(regexp_replace(k.command,'\\s+',' ','g'),120),k.state,k.exit_code
             FROM machine_commands k LEFT JOIN projects p ON p.id=k.project_id ORDER BY k.id DESC LIMIT 10",
        )
        .fetch_all(&self.app.db)
        .await?;
        for (age, machine, login, role, project, command, state, code) in commands {
            s.push(format!(
                "{} ago {} ({role}, {}) ran {} on {}: {}",
                minutes(age),
                json!(login),
                json!(project.unwrap_or_default()),
                json!(command),
                json!(machine),
                code.map_or(state, |c| format!("exit {c}")),
            ));
        }
        Ok(s)
    }

    async fn updates(&self, handles: &Handles) -> Section {
        let mut s = Section::new("Updates");
        let version = crate::server_update::picture(self.app).await;
        s.push(format!(
            "Server runs {}{}{}",
            version["running"].as_str().unwrap_or("unknown"),
            version["available"]
                .as_str()
                .map(|v| format!("; {v} is available"))
                .unwrap_or_default(),
            version["problem"]
                .as_str()
                .map(|p| format!(". {p}"))
                .unwrap_or_else(|| ".".into())
        ));
        if let Ok(summary) = crate::harness_updates::summary(self.app).await {
            for p in summary.0["providers"].as_array().into_iter().flatten() {
                s.push(format!(
                    "{} CLI: {}, version {}{}",
                    p["provider"].as_str().unwrap_or_default(),
                    p["state"].as_str().unwrap_or("unknown"),
                    p["version"].as_str().unwrap_or("unknown"),
                    p["reason"]
                        .as_str()
                        .map(|r| format!(". {r}"))
                        .unwrap_or_default()
                ));
            }
        }
        for (handle, a) in &handles.addons {
            if let Some(newer) = &a.newer {
                s.push(format!(
                    "{handle} {}: {newer} is listed and not pinned",
                    json!(a.name)
                ));
            }
        }
        s
    }

    async fn disk(&self, handles: &Handles) -> Api<Section> {
        let mut s = Section::new("Disk");
        let report = crate::outputs::disk::by_project(self.app, self.loopback).await?;
        if let Some(free) = report["state_available_bytes"].as_i64() {
            s.push(format!("Free space for Subfloor's state: {}", size(free)));
        }
        if let Some(db) = report["database_bytes"].as_i64() {
            s.push(format!("Database: {}", size(db)));
        }
        if !self.loopback {
            s.push("Worktree sizes are measured only for a request sent on the server itself, as the disk check is.".into());
        }
        for (handle, p) in &handles.projects {
            let entry = &report["projects"][p.id.to_string()];
            if entry.is_null() {
                continue;
            }
            let mut line = format!(
                "{handle} {}: outputs {}",
                json!(p.name),
                size(entry["outputs_bytes"].as_i64().unwrap_or(0))
            );
            if let Some(trees) = entry["worktree_bytes"].as_i64() {
                let _ = write!(
                    line,
                    ", {} worktrees {}{}",
                    entry["worktrees"].as_i64().unwrap_or(0),
                    size(trees),
                    if entry["partial"] == true {
                        " or more"
                    } else {
                        ""
                    }
                );
            }
            s.push(line);
        }
        Ok(s)
    }

    async fn stuck(&self, handles: &Handles) -> Api<Section> {
        type Row = (Uuid, Uuid, String, String, String, i64, bool, bool);
        let mut s = Section::new("Work that is stuck or waiting on a person");
        let rows = sqlx::query_as::<_, Row>(
            "WITH latest AS (
                SELECT DISTINCT ON (r.conversation_id) r.*,c.project_id AS project,c.owner_login AS owner,c.role
                FROM runs r JOIN conversations c ON c.id=r.conversation_id
                JOIN members me ON me.project_id=c.project_id AND me.login=$1
                WHERE c.project_id IS NOT NULL
                ORDER BY r.conversation_id,r.created_at DESC,r.id DESC
             )
             SELECT id,project,role,status,left(coalesce(progress,''),200),
                (extract(epoch FROM now()-coalesce(finished_at,started_at,created_at))/60)::bigint,
                question IS NOT NULL AND NOT question_set_aside,owner=$1
             FROM latest
             -- Reviewed work is stuck when its current step is, not when it began.
             WHERE (status='running' AND coalesce((SELECT max(coalesce(s.started_at,s.created_at))
                    FROM runs s WHERE s.parent_run=latest.id),started_at)<now()-interval '2 hours')
                OR (status='queued' AND created_at<now()-interval '1 hour')
                OR (question IS NOT NULL AND NOT question_set_aside)
                OR (status IN ('blocked','failed') AND NOT cancel_requested
                    AND finished_at>now()-interval '7 days')
             ORDER BY 6 DESC LIMIT 60",
        )
        .bind(LOCAL)
        .fetch_all(&self.app.db)
        .await?;
        for (run, project, role, status, reason, age, question, own) in rows {
            let handle = handles
                .work
                .iter()
                .find(|(_, w)| w.run == run)
                .map(|(h, _)| h.as_str())
                .unwrap_or("-");
            let project = handles.project_handle(project).unwrap_or("-");
            let who = if own { "you" } else { "its member" };
            let mut line = format!("{handle} {project} {role}: {status} for {}", minutes(age));
            if question {
                let _ = write!(line, ", waiting on {who} to answer");
            } else if status == "blocked" || status == "failed" {
                let _ = write!(line, ", needs {who}");
            }
            if !reason.is_empty() {
                let _ = write!(
                    line,
                    ". Host: {}",
                    json!(crate::vault::detect::scrub_owned(
                        crate::vault::detect::At::new(
                            "devops",
                            crate::vault::detect::Direction::Host
                        ),
                        reason
                    ))
                );
            }
            s.push(line);
        }
        let requests = sqlx::query_as::<_, (Uuid, String, String, i64)>(
            "SELECT project_id,kind,platform,(extract(epoch FROM now()-requested_at)/86400)::bigint
             FROM machine_requests WHERE status='pending' ORDER BY requested_at LIMIT 24",
        )
        .fetch_all(&self.app.db)
        .await?;
        for (project, kind, platform, age) in requests {
            s.push(format!(
                "{} asks for a {platform} {} for {}, waiting on you",
                handles.project_handle(project).unwrap_or("A project"),
                if kind == "vm" { "VM" } else { "machine" },
                days(age)
            ));
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_and_sizes_read_plainly() {
        assert_eq!(days(0), "today");
        assert_eq!(days(1), "1 day");
        assert_eq!(days(120), "120 days");
        assert_eq!(ago(Some(0)), "today");
        assert_eq!(ago(Some(3)), "3 days ago");
        assert_eq!(ago(None), "never");
        assert_eq!(minutes(5), "5 min");
        assert_eq!(minutes(150), "2 h");
        assert_eq!(minutes(4320), "3 days");
        assert_eq!(size(3 * 1024 * 1024), "3.0 MiB");
        assert_eq!(size(2 * 1024 * 1024 * 1024), "2.0 GiB");
        let mut s = Section::new("Keys");
        for i in 0..42 {
            s.push(format!("k{i}"));
        }
        let mut out = String::new();
        s.render(&mut out);
        assert!(out.starts_with("\n\nKeys\n- k0") && out.ends_with("\n- and 2 more"));
    }
}
