use super::*;
use crate::changes::{About, What};
use std::time::Duration;

impl Session<'_> {
    pub(super) async fn maintenance(
        &mut self,
        choice: &Choice,
        paused: bool,
        pause_note: String,
    ) -> Api<()> {
        let m = choice.registration()?;
        let mut tx = self.begin(Some(choice)).await?;
        pause(
            &mut tx,
            m.machine.id,
            &Pause {
                revision: m.machine.revision,
                pause_revision: m.pause_revision,
                paused,
                pause_note,
            },
        )
        .await?;
        let work = sqlx::query_scalar::<_, Value>("SELECT dev_work_counts($1)")
            .bind(m.machine.id)
            .fetch_one(&mut *tx)
            .await?;
        let state = if paused {
            "Paused new work on"
        } else {
            "Resumed new work on"
        };
        let receipt = format!(
            "{state} {}. {} projects selected, {} running, {} queued, {} follow-ups and {} background jobs.",
            choice.shown(),
            work["selected"],
            work["running"],
            work["queued"],
            work["follow_ups"],
            work["background"]
        );
        self.commit(tx, &receipt).await
    }

    pub(super) async fn offer(&mut self, choice: &Choice, note: &str) -> Api<()> {
        let q = self.request.as_ref().ok_or_else(denied)?;
        let m = choice.registration()?;
        let mut tx = self.begin(Some(choice)).await?;
        let action = requests::Action::Offer {
            id: m.machine.id,
            machine_revision: m.machine.revision,
            pause_revision: m.pause_revision,
        };
        let admins =
            requests::apply(&mut tx, q.project, &self.login, q.revision, action, note).await?;
        self.commit(
            tx,
            &format!(
                "Offered {} to {}. A project admin can now verify it before switching.",
                choice.shown(),
                q.name
            ),
        )
        .await?;
        for admin in admins {
            self.app.private_changed(&admin)
        }
        Ok(())
    }

    pub(super) async fn connect(&mut self, choice: &mut Choice) -> Api<()> {
        if choice.settings.is_some() {
            return Ok(());
        }
        if self.login != LOCAL {
            return Err(denied());
        }
        let pid = self.project.as_ref().ok_or_else(denied)?.id;
        let id = choice.registration()?.machine.id;
        let mut tx = self.begin(Some(choice)).await?;
        let mut admins = Vec::new();
        let mut receipt = format!("Attached {} as an inactive environment.", choice.label());
        if choice.pooled {
            super::super::prepare_dev(&mut tx, pid, id, &self.app.cfg.state).await?;
            receipt = format!("Prepared {} for project saved checks.", choice.label());
        } else if let Some(q) = &self.request {
            let m = choice.registration()?;
            let action = requests::Action::Offer {
                id,
                machine_revision: m.machine.revision,
                pause_revision: m.pause_revision,
            };
            admins = requests::apply(&mut tx, pid, &self.login, q.revision, action, "").await?;
            receipt.push_str(" Fulfilled the pending machine request.");
        } else if !attach(&mut tx, pid, id, &[]).await? {
            return Err(stale());
        }
        choice.settings = Some(settings::load(&mut tx, pid, id).await?.ok_or_else(stale)?.0);
        self.commit(tx, &receipt).await?;
        self.request = None;
        for login in admins {
            self.app.private_changed(&login);
        }
        Ok(())
    }

    // Only the server owner can register a new machine. Both identifiers come from
    // the pinned owner configuration, never the action or a project file.
    pub(super) async fn register(&mut self, choice: &mut Choice, inspect_only: bool) -> Api<()> {
        if self.login != LOCAL && choice.settings.is_none() {
            return Err(denied());
        }
        // A pool record can outlive its tag. Confirm the current peer
        // before taking the box route. Preserve explicit SSH bindings.
        if choice.pooled && choice.trust.is_none() && choice.platform() != "windows" {
            let registered = choice.registration()?;
            if registered.paused && !inspect_only {
                return Err(conflict("This test box is paused for maintenance."));
            }
            if !registered
                .machine
                .tagged(&self.app.db, &self.app.cfg.state)
                .await
            {
                return Err(conflict(
                    "The live Tailscale test device could not be verified. Check its connection and test tag.",
                ));
            }
            let tx = self.begin(Some(choice)).await?;
            return self.commit(tx, "").await;
        }
        if choice.trust.is_none()
            && choice
                .registered
                .as_ref()
                .is_none_or(|m| m.machine.id != HERE)
        {
            return Err(conflict(
                "The server does not trust this machine's connection yet. DevOps proposes it with trust_device and the server owner approves it with one tap.",
            ));
        }
        let mut tx = self.begin(Some(choice)).await?;
        let mut receipt = String::new();
        if choice.registered.is_none() {
            if inspect_only || self.login != LOCAL {
                return Err(bad(if matches!(self.who, Who::Adm { owner: true }) {
                    "Use sc ops setup TARGET to enroll the approved device and save this project's checks."
                } else if matches!(self.who, Who::Adm { owner: false } | Who::Project) {
                    "Ask server DevOps to enroll the approved device, then check it here."
                } else {
                    "Use sc ops enroll TARGET to enroll this approved device."
                }));
            }
            let t = choice.trust.as_ref().ok_or_else(denied)?;
            let registration = Registration {
                name: choice.label().into(),
                kind: t.kind.clone(),
                platform: t.platform.clone(),
                address: t.address.clone(),
                runner: t.runner.clone(),
            };
            let id = if choice.pooled {
                // Reuse a blank discovery record. Never exchange an existing
                // project's runner or change a guest in use.
                registration.validate()?;
                let id = sqlx::query_scalar::<_, Uuid>(
                    "UPDATE dev_machines d SET runner=$3,name=$4,revision=d.revision+1,
                       checked_at=NULL,observation=NULL
                     FROM test_boxes b JOIN machine_maintenance s ON s.machine_id=b.machine_id
                     WHERE d.id=b.machine_id AND b.live AND b.platform=d.platform
                       AND d.address=$1 AND d.platform=$2 AND d.runner=''
                       AND NOT s.paused AND s.setup_until<=statement_timestamp()
                       AND b.state='idle' AND b.operation IS NULL
                       AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=d.id)
                       AND NOT EXISTS(SELECT FROM project_environments e WHERE e.machine_id=d.id)
                     RETURNING d.id",
                )
                .bind(&t.address)
                .bind(&t.platform)
                .bind(&t.runner)
                .bind(&registration.name)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| {
                    conflict(
                        "The box is busy or has a dev connection. Choose its existing target.",
                    )
                })?;
                if super::super::boxes::exclusion::checking(id)
                    || super::super::boxes::lease::busy(id)
                {
                    return Err(conflict("Wait for the box to finish its current work."));
                }
                id
            } else {
                registration.register(&mut tx).await?
            };
            choice.registered=Some(sqlx::query_as::<_,Registered>(
                "SELECT d.*,s.paused,s.pause_revision FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id WHERE d.id=$1")
                .bind(id).fetch_one(&mut *tx).await?);
            receipt = format!("Registered {} as a dev box ({id}).", choice.label());
        }
        let m = choice.registered.as_mut().ok_or_else(stale)?;
        if m.paused && !inspect_only {
            return Err(conflict(
                "New work is paused on this machine. Have the server owner resume it after maintenance.",
            ));
        }
        if let Some(t) = &choice.trust {
            t.bind(&mut m.machine).map_err(problem)?;
        }
        if !m.machine.bound() {
            return Err(denied());
        }
        self.commit(tx, &receipt).await
    }

    // Stop waiting and drop a running child if the current operator loses
    // access. Each later effect must independently acquire the same locks.
    pub(super) async fn guarded<T>(
        &self,
        choice: &Choice,
        f: impl Future<Output = Api<T>>,
    ) -> Api<T> {
        let mut stop = self.stop.clone();
        let authority = async {
            loop {
                tokio::time::sleep(Duration::from_millis(300)).await;
                self.lock(Some(choice), false).await?.commit().await?;
            }
        };
        self.running()?;
        tokio::select! {
            biased;
            _=stop.changed()=>Err(stale()),
            result=authority=>result,
            result=f=>result
        }
    }

    // A one-minute exclusion lease covers the bounded install. The claim
    // survives a host interruption, then expires without any forced unlock.
    async fn install(&mut self, choice: &Choice, target: &Target) -> Api<()> {
        if !target.install {
            return Err(denied());
        }
        let m = &choice.registration()?.machine;
        use crate::environments::boxes::exclusion::{self, Work};
        let work = Work::Run(self.run);
        let token = Uuid::new_v4();
        let tx = exclusion::brief(|| async {
            let mut tx = match self.begin(Some(choice)).await {
                Ok(tx) => tx,
                Err(error) => return Ok(Err(error)),
            };
            if crate::acceptance::busy(&mut tx, m.id).await? {
                return Err(dev::MachineBusy("A check is using this box.").into());
            }
            sqlx::query(
                "UPDATE machine_maintenance SET setup_id=$2,setup_project=$3,
                setup_until=clock_timestamp()+interval '60 seconds' WHERE machine_id=$1 AND NOT paused
                AND setup_until<=statement_timestamp() RETURNING machine_id",
            )
            .bind(m.id)
            .bind(token)
            .bind(self.project.as_ref().map(|p| p.id))
            .fetch_one(&mut *tx)
            .await?;
            Ok(Ok(tx))
        }).await.map_err(problem)??;
        self.commit(tx, "Started the approved dev runner installation.")
            .await?;
        let authorize = || async {
            let mut tx = self
                .begin(Some(choice))
                .await
                .map_err(|e| anyhow::Error::msg(e.1))?;
            let lease = sqlx::query(
                "UPDATE machine_maintenance SET setup_until=clock_timestamp()+interval '60 seconds'
                 WHERE machine_id=$1 AND setup_id=$2
                   AND setup_until>clock_timestamp() AND NOT paused RETURNING machine_id",
            )
            .bind(m.id)
            .bind(token)
            .fetch_optional(&mut *tx)
            .await;
            anyhow::ensure!(
                matches!(lease, Ok(Some(_))),
                "The setup window ended. Check the dev box before retrying."
            );
            tx.commit()
                .await
                .map_err(|_| anyhow::anyhow!("Check the setup reservation and retry."))?;
            self.running().map_err(|e| anyhow::Error::msg(e.1))
        };
        let result = self
            .guarded(choice, async {
                let setup = Work::Setup { run: Some(self.run), token };
                let _check = exclusion::brief(|| async {
                    authorize().await?;
                    Ok(setup.reserve(&self.app.db, m.id, Some(self.run)).await?)
                }).await.map_err(problem)?;
                exclusion::acquire(self.app, work, || async {
                    target.install(&self.app.cfg.state, m, authorize()).await
                }).await.map_err(problem)
            })
            .await;
        sqlx::query("UPDATE machine_maintenance SET setup_id=NULL,setup_project=NULL,setup_until='-infinity'
            WHERE machine_id=$1 AND setup_id=$2").bind(m.id).bind(token).execute(&self.app.db).await?;
        self.app.changed_in(What::about(About::Machines));
        result?;
        let tx = self.begin(Some(choice)).await?;
        self.commit(
            tx,
            "The dedicated dev account confirmed its runner pairing.",
        )
        .await
    }

    pub(super) async fn inspect(&mut self, choice: &mut Choice, inspect_only: bool) -> Api<Value> {
        self.register(choice, inspect_only).await?;
        let machine = choice.registration()?.machine.clone();
        let inspect = || async {
            self.guarded(choice, async {
                machine.ready(
                    self.app, crate::environments::boxes::exclusion::Work::Request,
                    Some(self.run), self.project.as_ref().map(|p| p.id),
                    !inspect_only && choice.pooled, true, || async { Ok(()) },
                ).await.map_err(problem)?.finish(self.app).await.map_err(problem)
            }).await
        };
        let mut probe = inspect().await?;
        if !inspect_only
            && probe["available"] == true
            && probe["runner"] != true
            && let Some(t) = choice.trust.as_ref().filter(|t| t.install)
        {
            self.install(choice, t).await?;
            probe = self.guarded(choice, async {
                machine.ready(
                    self.app, crate::environments::boxes::exclusion::Work::Request,
                    Some(self.run), self.project.as_ref().map(|p| p.id),
                    false, true, || async { Ok(()) },
                ).await.map_err(problem)?.finish(self.app).await.map_err(problem)
            }).await?;
        }
        let mut tx = self.begin(Some(choice)).await?;
        let (_, refresh) = setup::save(&mut tx, &machine, &probe, None).await?;
        if refresh && let Some(p) = &mut self.project {
            // The project remains locked since begin. Only this observation
            // could have invalidated the active machine's pack evidence.
            p.environment_revision =
                sqlx::query_scalar("SELECT environment_revision FROM projects WHERE id=$1")
                    .bind(p.id)
                    .fetch_one(&mut *tx)
                    .await?;
        }
        let online = probe["available"] == true && probe["runner"] == true;
        let mut receipt = format!(
            "{} · {}",
            choice.label(),
            probe["detail"]
                .as_str()
                .unwrap_or("Check the dev connection.")
        );
        if online {
            let tools = dev::catalog()
                .iter()
                .filter(|pack| {
                    probe["tools"]
                        .as_array()
                        .is_some_and(|tools| tools.iter().any(|id| id == pack.id))
                })
                .map(|p| p.id)
                .collect::<Vec<_>>();
            if !tools.is_empty() {
                receipt.push_str(&format!(" Detected {}.", tools.join(", ")))
            }
        }
        self.commit(tx, &receipt).await?;
        if online && machine.platform == "windows" && !inspect_only {
            crate::components::ensure(self.app, machine.clone(), &probe);
        }
        if !online {
            if probe["available"] == true
                && self.login == LOCAL
                && let Some(t) = &choice.trust
            {
                return Err(conflict(&t.instructions(&self.app.cfg.state, machine.id)));
            }
            return Err(conflict(
                "Restore the dev box and its paired runner, then retry.",
            ));
        }
        if let Some(request) = &self.request {
            for id in &request.packs {
                let pack = dev::catalog()
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(stale)?;
                if !probe["tools"]
                    .as_array()
                    .is_some_and(|tools| tools.iter().any(|v| v == id))
                {
                    return Err(conflict(pack.setup));
                }
                if probe["legacy"] != true && !dev::compatible(id, &probe["pack_versions"]) {
                    return Err(conflict(
                        "Update the paired runner for the requested add-ons and retry the offer.",
                    ));
                }
            }
        }
        Ok(probe)
    }
}
