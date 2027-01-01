//! All subagent launches go through this one pool. This process owns the
//! server (instance.rs). A permit lives with the task, even across a
//! cancellation. There are no persisted reservations to recover on restart.
//! A lead waiting for a subagent never occupies a permit itself.
use super::{RESERVE_MB, Wait, available, memory, ready, starting};
use crate::{App, changes::What};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::Notify;
use uuid::Uuid;

const PER_SHELL: usize = 4;
const PER_PROJECT: usize = 10;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Origin {
    pub project: Option<Uuid>,
    pub shell: String,
}

#[derive(Default)]
struct Pool {
    active: HashMap<Uuid, Origin>,
}

impl Pool {
    fn admit(&mut self, origin: &Origin, ceiling: usize) -> Result<Uuid, Wait> {
        let project = || self.active.values().filter(|o| o.project == origin.project);
        if self.active.len() >= ceiling
            || (origin.project.is_some() && project().count() >= PER_PROJECT)
            || project().filter(|o| *o == origin).count() >= PER_SHELL
        {
            return Err(Wait::Subagents);
        }
        let key = Uuid::new_v4();
        self.active.insert(key, origin.clone());
        Ok(key)
    }
}

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Mutex::default);
static RELEASED: Notify = Notify::const_new();

pub(crate) struct Permit(Uuid, Origin);

impl Drop for Permit {
    fn drop(&mut self) {
        POOL.lock().expect("subagents").active.remove(&self.0);
        RELEASED.notify_waiters();
        super::wake();
        crate::research::wake();
    }
}

impl Origin {
    /// Capacity and live readings are checked within the same critical
    /// section as admission. A new task leaves a memory reservation until
    /// its process can show in the readings, like an ordinary turn.
    pub(crate) fn claim(&self) -> Result<Permit, Wait> {
        let mut pool = POOL.lock().expect("subagents");
        ready(available(), memory::pressure(), memory::load(), true)?;
        let key = pool.admit(self, super::sub_agents())?;
        starting(RESERVE_MB);
        Ok(Permit(key, self.clone()))
    }

    /// A tool call waits without a turn slot, database lock or CLI lock.
    /// The timer also picks up changes in host pressure with no completions.
    pub(crate) async fn wait(&self) -> Permit {
        loop {
            let wake = RELEASED.notified();
            if let Ok(permit) = self.claim() {
                return permit;
            }
            tokio::select! {
                _ = wake => {},
                _ = tokio::time::sleep(Duration::from_secs(1)) => {},
            }
        }
    }
}

struct Temporary {
    app: App,
    step: Uuid,
    origin: Origin,
    permit: RefCell<Option<Permit>>,
}

tokio::task_local! {
    static TEMPORARY: Temporary;
}

/// A temporary DEV or REV's admitted step. Host checks and PLN's
/// conclusion do not enter this scope.
pub(crate) async fn step(app: &App, step: Uuid, permit: Permit, run: impl Future<Output = ()>) {
    let active = Temporary {
        app: app.clone(),
        step,
        origin: permit.1.clone(),
        permit: RefCell::new(Some(permit)),
    };
    TEMPORARY.scope(active, run).await;
}

pub(crate) fn temporary() -> bool {
    TEMPORARY.try_with(|_| ()).is_ok()
}

/// Show actual temporary model execution separately from host preparation,
/// validation, waits for input and recording the outcome. A stop or restart
/// clears the marker with the step's status (migration 0160).
pub(crate) async fn executing(live: bool) -> sqlx::Result<()> {
    let Ok((app, step, next)) = TEMPORARY.try_with(|t| {
        (
            t.app.clone(),
            t.step,
            (live && t.permit.borrow().is_none()).then(|| t.origin.clone()),
        )
    }) else {
        return Ok(());
    };
    // A worker can ask a question between two invocations. Give back its
    // place while the person considers it and compete again on return.
    if let Some(origin) = next {
        let permit = origin.wait().await;
        TEMPORARY.with(|t| t.permit.replace(Some(permit)));
    }
    let updated = sqlx::query(
        "UPDATE runs SET subagent_live=$2 WHERE id=$1 AND status='running'
            AND (NOT $2 OR NOT cancel_requested)",
    )
    .bind(step)
    .bind(live)
    .execute(&app.db)
    .await?;
    if live && updated.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    if !live {
        TEMPORARY.with(|t| t.permit.take());
    }
    app.changed_in(What::of(step));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_project_and_server_limits_overlap() {
        let mut pool = Pool::default();
        let origin = |project, shell: &str| Origin {
            project: Some(Uuid::from_u128(project)),
            shell: shell.into(),
        };
        let one = origin(1, "PLN:1");
        let two = origin(1, "PLN:2");
        let three = origin(1, "DEV:1");
        let other = origin(2, "PLN:1");
        for shell in [&one, &two] {
            for _ in 0..4 {
                pool.admit(shell, 12).unwrap();
            }
            assert_eq!(pool.admit(shell, 12), Err(Wait::Subagents));
        }
        let first = pool.admit(&three, 12).unwrap();
        pool.admit(&three, 12).unwrap();
        assert_eq!(pool.admit(&three, 12), Err(Wait::Subagents));
        pool.admit(&other, 12).unwrap();
        assert_eq!(pool.admit(&other, 8), Err(Wait::Subagents));
        assert_eq!(pool.active.len(), 11);
        pool.active.remove(&first);
        pool.admit(&three, 11).unwrap();
        assert_eq!(pool.admit(&other, 11), Err(Wait::Subagents));
    }
}
