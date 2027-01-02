//! DevOps on the machines in the pool: wait for a busy one, share one with a
//! project that asked, and clean a test box a run left something on.
use super::*;
use crate::environments::boxes::manage;
use std::time::Duration;

impl Session<'_> {
    /// Why sharing this machine with the project that asked needs the server owner:
    /// another admin's project needs the server owner's word.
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
            "Not done: another member asked. Ask the server owner whether that project may use it.",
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
                "SELECT coalesce(b.machine_id,$1),coalesce(b.paused,s.paused),coalesce(b.reset='snapshots' AND b.state='needs_look',false),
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
                    "needs a look before its next use. No check or checkout is active"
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
            drop(self.lock(None, false).await?);
        }
    }


}

impl Session<'_> {
    /// Propose a listed device's connection. The server owner's tap is what makes
    /// it trusted (src/environments/trust.rs).
    pub(super) async fn trust_device(
        &mut self,
        handle: &str,
        account: &str,
        handles: &Handles,
    ) -> Api<()> {
        let device = super::server::named(&handles.devices, handle)?;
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
