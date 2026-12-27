//! DevOps on the machines in the pool: wait for a busy one, share one with a
//! project that asked, and clean a test box a run left something on.
use super::*;
use crate::environments::boxes::manage::{self, Command};
use std::time::Duration;

/// How much of a command's output a receipt keeps, from each stream's end.
const OUTPUT: usize = 6 * 1024;

fn tail(text: &str) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(OUTPUT))..]
}

impl Session<'_> {
    /// Why sharing this machine with the project that asked needs the owner:
    /// another admin's project needs the owner's word.
    pub(super) async fn not_mine(&self, choice: &Choice) -> Api<Option<&'static str>> {
        let (Some(q), Ok(_)) = (&self.request, choice.registration()) else {
            return Ok(Some(
                "Not done: this machine is not registered yet. Enroll it first.",
            ));
        };
        let fine = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM machine_requests WHERE project_id=$1 AND requester=$2)",
        )
        .bind(q.project)
        .bind(LOCAL)
        .fetch_one(&self.app.db)
        .await?;
        Ok((!fine).then_some(
            "Not done: another member asked. Ask the owner whether that project may use it.",
        ))
    }

    /// Wait until no lease or check uses the machine. The person can
    /// cancel; nothing else ends it. Work that has not started is not waited
    /// for: it can need the turn this wait itself holds.
    pub(super) async fn wait(&mut self, choice: &Choice) -> Api<()> {
        let id = choice.registration()?.machine.id;
        let name = json!(choice.shown());
        drop(self.begin(Some(choice)).await?);
        let mut stop = self.stop.clone();
        let mut waited = false;
        loop {
            // The assigned sprint itself may need this repair. Only server
            // recovery on an unpaused, withheld guest waits for actual use
            // instead of the entire sprint. Ordinary drains stay unchanged.
            let (machine, paused, look, busy) = sqlx::query_as::<_, (Uuid, bool, bool, bool)>(
                "SELECT coalesce(b.machine_id,$1),coalesce(b.paused,s.paused),coalesce(b.state='needs_look',false),
                    EXISTS(SELECT FROM test_boxes t WHERE t.machine_id=b.machine_id AND t.operation IS NOT NULL)
                    OR CASE WHEN $2 AND b.state='needs_look' AND NOT b.paused THEN
                        EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
                        OR EXISTS(SELECT FROM box_aliases x JOIN machine_maintenance z USING(machine_id)
                            WHERE x.box_id=b.machine_id AND (z.setup_until>statement_timestamp() OR
                            EXISTS(SELECT FROM acceptance_checks c WHERE c.machine_id=x.machine_id AND c.status='running')))
                    ELSE EXISTS(SELECT FROM machine_work w WHERE w.status NOT IN ('queued','follow_up') AND
                        (w.machine_id=$1 OR w.machine_id IN
                         (SELECT machine_id FROM box_aliases WHERE box_id=b.machine_id))) END
                 FROM machine_maintenance s LEFT JOIN box_aliases a USING(machine_id)
                 LEFT JOIN box_pool b ON b.machine_id=a.box_id WHERE s.machine_id=$1",
            )
            .bind(id)
            .bind(self.who == Who::Server)
            .fetch_optional(&self.app.db)
            .await?
            .ok_or_else(stale)?;
            if !busy && !manage::working(machine) {
                let state = if paused {
                    "is paused, and nothing uses it"
                } else if look {
                    "needs a look before its next use. No check or lease is active"
                } else if waited {
                    "is free now"
                } else {
                    "is free"
                };
                return self.note(&format!("{name} {state}.")).await;
            }
            if !waited {
                self.progress(&format!("Waiting for {name} to be free"))
                    .await;
                waited = true;
            }
            tokio::select! {
                _ = stop.changed() => {}
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            }
            // Cancelled, stopped or access gone.
            drop(self.begin(None).await?);
        }
    }

    pub(super) async fn box_command(
        &mut self,
        choice: &Choice,
        command: &str,
        handles: &Handles,
    ) -> Api<()> {
        let (id, revision) = self.test_box_of(choice, handles)?;
        let command = command.trim();
        if command.is_empty() || command.len() > 8192 || command.contains('\0') {
            return Err(bad("Use a command of up to 8 KiB."));
        }
        let name = choice.registration()?.name.clone();
        drop(self.begin(Some(choice)).await?);
        self.progress(&format!("Cleaning {}", json!(name))).await;
        let mut stop = self.stop.clone();
        let (app, run) = (self.app, self.run);
        let ran = tokio::select! {
            biased;
            _ = stop.changed() => return Err(stale()),
            _ = async {
                while !super::v1::cancelled(app, run).await {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            } => return Err(stale()),
            ran = manage::command(app, id, revision, run, &name, command) => ran,
        };
        // Whatever came of it, DevOps reads it and goes on.
        let said = match ran {
            Ok(Command {
                how,
                stdout,
                stderr,
            }) => {
                let mut said = how;
                for text in [&stdout, &stderr] {
                    let text = tail(text.trim());
                    if !text.is_empty() {
                        said += &format!("\n{text}");
                    }
                }
                said
            }
            Err(e) => e.1.to_string(),
        };
        let shown: String = command.chars().take(400).collect();
        let receipt = crate::vault::detect::scrub_owned(
            crate::vault::detect::At::new("devops", crate::vault::detect::Direction::Host),
            format!("On {}: {shown}\n{said}", json!(name)),
        );
        self.note(&receipt).await
    }
}

impl Session<'_> {
    /// Propose a listed device's connection. The owner's tap is what makes
    /// it trusted (src/environments/trust.rs).
    pub(super) async fn trust_device(
        &mut self,
        handle: &str,
        account: &str,
        handles: &Handles,
    ) -> Api<()> {
        let device = handles
            .devices
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, d)| d)
            .ok_or_else(|| bad("Choose a device from the current server picture."))?;
        if device.production {
            return Err(conflict("Production devices stay outside Subfloor."));
        }
        drop(self.begin(None).await?);
        self.progress(&format!("Reading the host key of {}", json!(device.name)))
            .await;
        let device = (
            device.name.as_str(),
            device.platform.as_str(),
            device.address.as_str(),
        );
        let proposal =
            crate::environments::trust::Proposal::read(self.app, device, account).await?;
        let mut tx = self.begin(None).await?;
        proposal.save(&mut tx, self.run).await?;
        self.commit(tx, &proposal.receipt()).await
    }
}
