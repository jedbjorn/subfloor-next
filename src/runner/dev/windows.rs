//! An explicitly paired Windows account uses the runner's file protocol.
//! Keep physical exclusion through best-effort cleanup.
use super::{
    Machine, Remote,
    boxes::exclusion::Check,
    tagged::Ready,
};
use crate::{App, environments::boxes::power, test_files};
use anyhow::{Result, ensure};
use std::time::Duration;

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
                let probe = self.inspect(&app.cfg.state).await;
                if probe["runner"] == true || probe["busy"] == true {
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
    ready: Option<Ready>,
}

impl<'a> Reservation<'a> {
    pub(super) async fn begin(remote: &'a Remote, ready: Ready) -> Self {
        // A previous interrupted transfer is recorded before its first byte.
        if !ready.own_checkout() {
            let _ = tokio::time::timeout(Duration::from_secs(8),
                test_files::clear_native(&remote.app, &remote.machine, Some(remote.project), None)).await;
        }
        Self { remote, ready: Some(ready) }
    }

    pub(super) fn probe(&self) -> &serde_json::Value {
        &self.ready.as_ref().expect("active checkout").probe
    }

    pub(super) async fn finish(mut self) -> Result<()> {
        if let Some(ready) = self.ready.take() {
            if !ready.own_checkout() {
                let _ = tokio::time::timeout(Duration::from_secs(8),
                    test_files::clear_native(&self.remote.app, &self.remote.machine, None, None)).await;
            }
            ready.finish(&self.remote.app).await?;
        }
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        // Cancellation drops the verification future. Keep the reservation
        // while it attempts bounded cleanup. A later checkout can retry it.
        if let Some(ready) = self.ready.take() {
            let app = self.remote.app.clone();
            let machine = self.remote.machine.clone();
            tokio::spawn(async move {
                if !ready.own_checkout() {
                    let _ = tokio::time::timeout(Duration::from_secs(8),
                        test_files::clear_native(&app, &machine, None, None)).await;
                }
                let _ = ready.finish(&app).await;
            });
        }
    }
}
