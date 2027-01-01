//! An explicitly paired Windows account uses the runner's file protocol.
//! Keep physical exclusion through cleanup without dispatching a POSIX
//! command or granting a test-box lease to the project.
use super::{Machine, Remote, boxes::exclusion::Check};
use crate::{App, environments::boxes::power, test_files};
use anyhow::{Result, ensure};

impl Machine {
    pub(super) async fn windows_runner(&self, app: &App, check: &Check) -> Result<()> {
        ensure!(
            !self.runner.is_empty() && check.windows_runner(app).await?,
            "Windows checks require a paired Windows dev runner."
        );
        let Some((machine, target)) = check.guest() else {
            return Ok(());
        };
        if power::ready(app, machine, &target).await? {
            // The tailnet comes up before the runner of the account that
            // signs in after it.
            for _ in 0..30 {
                if self.inspect(&app.cfg.state).await["runner"] == true {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
        }
        Ok(())
    }
}

pub(super) struct Reservation<'a> {
    remote: &'a Remote,
    check: Option<Check>,
}

impl<'a> Reservation<'a> {
    pub(super) async fn begin(remote: &'a Remote, check: Check) -> Result<Self> {
        remote.machine.windows_runner(&remote.app, &check).await?;
        // A previous interrupted transfer is recorded before its first byte.
        test_files::clear_windows(&remote.app, &remote.machine, None).await?;
        Ok(Self {
            remote,
            check: Some(check),
        })
    }

    pub(super) async fn finish(mut self) -> Result<()> {
        let result = test_files::clear_windows(&self.remote.app, &self.remote.machine, None).await;
        self.check.take();
        result
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        // Cancellation drops the verification future. Keep the reservation
        // until the host finishes its own cleanup. A failed cleanup stays
        // recorded and must succeed before the next check can start.
        if let Some(check) = self.check.take() {
            let app = self.remote.app.clone();
            let machine = self.remote.machine.clone();
            tokio::spawn(async move {
                let _check = check;
                if test_files::clear_windows(&app, &machine, None).await.is_err() {
                    eprintln!("Windows runner cleanup still needs verification.");
                }
            });
        }
    }
}
