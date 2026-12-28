//! Server DevOps on machines, test boxes and add-ons. The model names a
//! target, device, add-on, VM or snapshot from what the host listed; the host
//! applies the same checks as the owner's own controls and writes the receipt.
//! Production devices, VM creation and server packages stay out.
use super::*;
use crate::environments::boxes::{manage, upkeep};
use reply::{BoxVerb, CliVerb, UpdateVerb};

const NOT_LISTED: &str = "Choose a target from the current server picture.";

impl Session<'_> {
    /// Handle a machine, box, add-on, update, audit or work operation, or
    /// hand the action back.
    pub(super) async fn fleet(
        &mut self,
        action: Action,
        inventory: &[Choice],
        handles: &Handles,
    ) -> Result<Api<()>, Box<Action>> {
        let pick = |handle: &str| {
            inventory
                .iter()
                .find(|c| c.handle == handle)
                .ok_or_else(|| bad(NOT_LISTED))
        };
        Ok(match action {
            Action::AddDevice { device } => self.add_device(&device, handles).await,
            Action::RenameMachine { target, name } => match pick(&target) {
                Ok(c) => self.rename(c, &name).await,
                Err(e) => Err(e),
            },
            Action::ForgetMachine { target } => match pick(&target) {
                Ok(c) => self.forget(c).await,
                Err(e) => Err(e),
            },
            Action::RegisterBox { target } => match pick(&target) {
                Ok(c) => self.register_box(c, None).await,
                Err(e) => Err(e),
            },
            Action::AdoptBox {
                target,
                vm,
                snapshot,
            } => match pick(&target) {
                Ok(c) => self.register_box(c, Some((&vm, &snapshot))).await,
                Err(e) => Err(e),
            },
            Action::ListVms {} => self.list_vms().await,
            Action::TestBox { target, verb } => match pick(&target) {
                Ok(c) => self.test_box(c, verb, handles).await,
                Err(e) => Err(e),
            },
            Action::BoxCommand { target, command } => match pick(&target) {
                Ok(c) => self.box_command(c, &command, handles).await,
                Err(e) => Err(e),
            },
            Action::TrustDevice { device, account } => {
                self.trust_device(&device, &account, handles).await
            }
            Action::PinAddon { addon } => self.pin_addon(&addon, handles).await,
            Action::ServerUpdate { verb } => self.server_update(verb).await,
            Action::CliUpdate { cli, verb } => self.cli_update(&cli, verb, handles).await,
            Action::Audit { parts } => self.audit(&parts, inventory, handles).await,
            Action::CancelWork { work } => self.cancel_work(&work, handles).await,
            Action::ReadRepo { project } => match handles.project(&project) {
                Ok(k) => self.read_repo(&k).await,
                Err(e) => Err(e),
            },
            other => return Err(Box::new(other)),
        })
    }

    /// Register a tailnet device the host listed as a machine. It must carry
    /// tag:sf-test and no production tag, now as well as when it was listed.
    async fn add_device(&mut self, handle: &str, handles: &Handles) -> Api<()> {
        let device = handles
            .devices
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, d)| d)
            .ok_or_else(|| bad("Choose a device from the current server picture."))?;
        if device.production {
            return Err(conflict("Production devices stay outside Subfloor."));
        }
        if device.registered {
            return Err(conflict(&format!(
                "{} is already a registered machine.",
                json!(device.name)
            )));
        }
        let status = crate::runner::boxes::status()
            .await
            .map_err(|_| conflict("Check Tailscale on the server."))?;
        crate::runner::boxes::tagged(&status, &device.address).map_err(conflict)?;
        let registration = super::super::Registration {
            name: device.name.clone(),
            kind: "tailscale".into(),
            address: device.address.clone(),
            platform: device.platform.clone(),
            runner: String::new(),
        };
        let mut tx = self.begin(None).await?;
        let taken = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM dev_machines WHERE lower(name)=lower($1) OR lower(address)=lower($2))",
        )
        .bind(&registration.name)
        .bind(&registration.address)
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Err(conflict(&format!(
                "A machine named {} or at that device is already registered.",
                json!(device.name)
            )));
        }
        registration.register(&mut tx).await?;
        self.commit(
            tx,
            &format!(
                "Registered {} as a {} machine. No project uses it yet.",
                json!(device.name),
                device.platform
            ),
        )
        .await
    }

    async fn rename(&mut self, choice: &Choice, name: &str) -> Api<()> {
        let m = choice.registration()?;
        if choice.handle == "local" {
            return Err(bad("Local belongs to this server."));
        }
        let name = crate::api::text(name, 120)?;
        if name.eq_ignore_ascii_case("local") || name.chars().any(char::is_control) {
            return Err(bad("Use a distinct machine name. Local is reserved."));
        }
        let mut tx = self.begin(Some(choice)).await?;
        let taken = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM dev_machines WHERE lower(name)=lower($1) AND id<>$2)",
        )
        .bind(name.trim())
        .bind(m.machine.id)
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Err(conflict("Another machine already has that name."));
        }
        // As the owner's edit: a changed machine is checked again before use.
        let changed = sqlx::query(
            "UPDATE dev_machines SET name=$2,revision=revision+1,observation=NULL,checked_at=NULL
             WHERE id=$1 AND name IS DISTINCT FROM $2",
        )
        .bind(m.machine.id)
        .bind(name.trim())
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() > 0 {
            sqlx::query("UPDATE projects SET dev=$2,environment_revision=environment_revision+1 WHERE machine_id=$1")
                .bind(m.machine.id).bind(name.trim()).execute(&mut *tx).await?;
        }
        self.commit(
            tx,
            &format!(
                "Renamed {} to {}. Check it before its next use.",
                json!(m.name),
                json!(name.trim())
            ),
        )
        .await
    }

    async fn forget(&mut self, choice: &Choice) -> Api<()> {
        let m = choice.registration()?;
        if choice.handle == "local" {
            return Err(bad("Local belongs to this server."));
        }
        let mut tx = self.begin(Some(choice)).await?;
        let (attached, working, testing) = sqlx::query_as::<_, (bool, bool, bool)>(
            "SELECT EXISTS(SELECT FROM project_environments WHERE machine_id=$1),
                    EXISTS(SELECT FROM machine_work WHERE machine_id=$1),
                    EXISTS(SELECT FROM pooled_machines WHERE id=$1)",
        )
        .bind(m.machine.id)
        .fetch_one(&mut *tx)
        .await?;
        if testing {
            return Err(conflict("A shared test box cannot be forgotten."));
        }
        if attached {
            return Err(conflict(
                "Detach every project before forgetting this machine.",
            ));
        }
        if working {
            return Err(conflict(
                "Wait for accepted work to finish before forgetting this machine.",
            ));
        }
        sqlx::query("DELETE FROM dev_machines WHERE id=$1")
            .bind(m.machine.id)
            .execute(&mut *tx)
            .await?;
        self.commit(
            tx,
            &format!(
                "Forgot the machine {}. The device itself is unchanged.",
                json!(m.name)
            ),
        )
        .await
    }

    /// A registered tailnet machine, never Local.
    fn tailnet<'c>(&self, choice: &'c Choice) -> Api<&'c Registered> {
        let m = choice.registration()?;
        if choice.handle == "local" || m.machine.kind != "tailscale" {
            return Err(bad("Only tagged Tailscale devices can be test boxes."));
        }
        Ok(m)
    }

    async fn register_box(&mut self, choice: &Choice, adopt: Option<(&str, &str)>) -> Api<()> {
        let m = self.tailnet(choice)?;
        let (reset, vm, snapshot) = match adopt {
            Some((vm, snapshot)) => {
                if vm.len() > 64 || snapshot.len() > 64 {
                    return Err(bad("Pick a VM from the list."));
                }
                ("snapshots", Some(vm.to_owned()), Some(snapshot.to_owned()))
            }
            None => ("rolling", None, None),
        };
        drop(self.begin(Some(choice)).await?);
        self.progress(&format!("Checking {}", json!(m.name))).await;
        let account = sqlx::query_scalar("SELECT account FROM test_boxes WHERE machine_id=$1")
            .bind(m.machine.id)
            .fetch_optional(&self.app.db)
            .await?
            .unwrap_or_else(|| "sf-test".into());
        manage::register(
            self.app,
            m.machine.id,
            m.machine.revision,
            manage::Registration {
                reset: reset.into(),
                account,
                vm: vm.clone(),
                snapshot: snapshot.clone(),
            },
        )
        .await?;
        let receipt = match (vm, snapshot) {
            (Some(vm), Some(snapshot)) => format!(
                "{} is now a snapshot test box on VM {vm}. It booted from {}, answered as its account with no saved credentials and room to work, and the server saved its own Fresh image. The VM is off and the box is idle.",
                json!(m.name),
                json!(snapshot)
            ),
            _ => format!(
                "{} is now a rolling test box. It answered as its account with no saved credentials.",
                json!(m.name)
            ),
        };
        self.note(&receipt).await
    }

    async fn list_vms(&mut self) -> Api<()> {
        drop(self.begin(None).await?);
        let vms = manage::listing(self.app).await?;
        let mut receipt = match vms.len() {
            0 => "This server has no VMs.".to_owned(),
            1 => "This server has 1 VM.".to_owned(),
            n => format!("This server has {n} VMs."),
        };
        for vm in vms {
            let line = if let Some(by) = vm["box"].as_str() {
                format!("used by test box {}", json!(by))
            } else {
                let snaps: Vec<_> = vm["snapshots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if snaps.is_empty() {
                    "no snapshot a box can adopt".into()
                } else {
                    format!("snapshots a box can adopt: {}", snaps.join(", "))
                }
            };
            receipt.push_str(&format!(
                "\n- {} ({}): {line}",
                vm["name"].as_str().unwrap_or_default(),
                vm["power"].as_str().unwrap_or("unknown")
            ));
        }
        self.note(&receipt).await
    }

    /// A machine that is a test box, and its revision as the model saw it.
    pub(super) fn test_box_of(&self, choice: &Choice, handles: &Handles) -> Api<(Uuid, i64)> {
        let m = self.tailnet(choice)?;
        let id = m.machine.id;
        let revision = handles
            .boxes
            .iter()
            .find(|(machine, _)| *machine == id)
            .map(|(_, r)| *r)
            .ok_or_else(|| bad(&format!("{} is not a shared test box.", json!(m.name))))?;
        Ok((id, revision))
    }

    pub(super) async fn test_box(
        &mut self,
        choice: &Choice,
        verb: BoxVerb,
        handles: &Handles,
    ) -> Api<()> {
        if matches!(self.who, Who::Adm { .. }) && verb == BoxVerb::Recheck {
            return self.recheck_shared_box(choice).await;
        }
        let (id, revision) = self.test_box_of(choice, handles)?;
        let m = self.tailnet(choice)?;
        drop(self.begin(Some(choice)).await?);
        // Old clients cannot retire a tagged guest. The check operation
        // handles its own live tag and reachability report.
        if verb != BoxVerb::Retire && verb != BoxVerb::Check {
            manage::qualifies(self.app, id).await?;
        }
        let name = json!(m.name);
        self.progress(&format!("Working on {name}")).await;
        let receipt = match verb {
            BoxVerb::Check => format!("{name}: {}", manage::census(self.app, id).await?),
            BoxVerb::Prepare | BoxVerb::Update | BoxVerb::Reboot | BoxVerb::CancelUpkeep => {
                let task = match verb {
                    BoxVerb::Prepare => upkeep::Task::Prepare,
                    BoxVerb::Update => upkeep::Task::Update,
                    BoxVerb::Reboot => upkeep::Task::Reboot,
                    _ => upkeep::Task::Cancel,
                };
                upkeep::schedule(self.app, id, revision, task).await?;
                if task == upkeep::Task::Cancel {
                    format!("Cancelled pending upkeep for {name}.")
                } else {
                    format!(
                        "Queued {verb:?} for {name} when idle. The host checks the result automatically. Do not poll."
                    )
                }
            }
            BoxVerb::Start | BoxVerb::Stop | BoxVerb::Restart => {
                let power = match verb {
                    BoxVerb::Start => manage::Power::Start,
                    BoxVerb::Stop => manage::Power::Stop,
                    _ => manage::Power::Restart,
                };
                let done = manage::power(self.app, id, revision, power).await?;
                format!("{name}'s VM {done}.")
            }
            BoxVerb::Reset => {
                manage::reset(self.app, id, revision, &["idle", "needs_look"]).await?;
                format!("Reset {name} to its Fresh image. The VM is off and the box is idle.")
            }
            BoxVerb::Recheck => match manage::recheck_for_ops(self.app, id, revision).await? {
                left if left.is_empty() => {
                    format!("Nothing is left on {name}. It is idle again.")
                }
                left => format!("Still on {name}:\n- {}", left.join("\n- ")),
            },
            BoxVerb::Accept => {
                manage::accept(self.app, id, revision).await?;
                format!(
                    "Accepted {name} as it is now. It answered with no saved credentials and is idle."
                )
            }
            BoxVerb::Release => {
                manage::release(self.app, id).await?;
                format!(
                    "Ended the lease on {name}. The host runs its cleanup check before the next take."
                )
            }
            BoxVerb::Retire => {
                manage::retire(self.app, id, m.machine.revision).await?;
                format!(
                    "{name} is no longer a test box. The machine, its VM and every snapshot stay as they are."
                )
            }
        };
        self.note(&receipt).await
    }

    async fn recheck_shared_box(&mut self, choice: &Choice) -> Api<()> {
        if !self.asked || (self.login != LOCAL && choice.settings.is_none()) {
            return Err(denied());
        }
        let unavailable =
            || conflict("Choose a test box marked for recheck in the current inventory.");
        let (id, revision) = choice.recheck_box.ok_or_else(unavailable)?;
        let machine = choice.registration()?.machine.id;
        let name = json!(choice.shown());
        self.progress(&format!("Rechecking {name}")).await;
        let mut tx = self.begin(Some(choice)).await?;
        // Check the alias and recorded baseline again under the current grant.
        // The host recheck claims the guest and checks its revision and live identity.
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM test_boxes b
                WHERE b.machine_id=$1 AND b.revision=$2 AND b.reference IS NOT NULL
                  AND b.machine_id=coalesce((SELECT a.box_id FROM box_aliases a WHERE a.machine_id=$3),$3))",
        )
        .bind(id)
        .bind(revision)
        .bind(machine)
        .fetch_one(&mut *tx)
        .await?;
        if !current {
            return Err(unavailable());
        }
        drop(tx);
        let receipt = match manage::recheck_for_admin(self.app, id, revision).await {
            Ok(left) if left.is_empty() => {
                format!("The host rechecked {name} and returned it to the pool.")
            }
            Ok(_) => {
                format!("The host rechecked {name}. It still needs a look from the server owner.")
            }
            Err(_) => {
                return Err(conflict(
                    "The host could not complete the recheck. Refresh the inventory for the current state.",
                ));
            }
        };
        self.note(&receipt).await
    }

    async fn pin_addon(&mut self, handle: &str, handles: &Handles) -> Api<()> {
        let addon = handles
            .addons
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, a)| a)
            .ok_or_else(|| bad("Choose an add-on from the current server picture."))?;
        let Some(newer) = &addon.newer else {
            return Err(conflict(&format!(
                "No newer release of {} is listed.",
                json!(addon.name)
            )));
        };
        drop(self.begin(None).await?);
        self.progress(&format!("Fetching {}", json!(addon.name)))
            .await;
        let pinned = crate::components::pin_listed(
            self.app,
            (&addon.id, &addon.platform),
            newer,
            addon.revision,
            LOCAL,
        )
        .await?;
        self.note(&format!(
            "Pinned {} {pinned} for {} after its download checked out. Machines install it at their next check.",
            json!(addon.name),
            addon.platform
        ))
        .await
    }

    async fn server_update(&mut self, verb: UpdateVerb) -> Api<()> {
        drop(self.begin(None).await?);
        let word = match verb {
            UpdateVerb::Check => "check",
            UpdateVerb::Schedule => "update-when-idle",
            UpdateVerb::Cancel => "cancel",
        };
        let state = crate::server_update::perform(self.app, word).await?.0;
        let receipt = super::upkeep::server_receipt(verb, &state);
        self.note(&receipt).await
    }

    async fn cli_update(&mut self, cli: &str, verb: CliVerb, handles: &Handles) -> Api<()> {
        let revision = handles
            .cli
            .iter()
            .find(|(name, _)| name == cli)
            .map(|(_, r)| r.clone())
            .ok_or_else(|| bad("Choose codex or claude from cli_updates."))?;
        drop(self.begin(None).await?);
        let word = match verb {
            CliVerb::Check => "check",
            CliVerb::Update => "update",
        };
        drop(crate::harness_updates::start(self.app, cli, &revision, word).await?);
        // The worker runs it when idle; the next picture shows the state.
        self.note(&super::upkeep::cli_receipt(cli, verb)).await
    }
}
