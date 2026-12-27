//! The one way this app opens its database pool.
use sqlx::{Executor, postgres::PgPoolOptions};

/// A pool whose connections always come back without an open transaction.
///
/// axum drops a handler when its client goes away. In sqlx 0.8 a `begin`
/// dropped while it waits for the server leaves the transaction open and
/// queues nothing to end it: whoever borrowed the connection next would write
/// into it, and lose that with its end. sqlx cannot tell us, so every returned
/// connection ends whatever is open. `BEGIN` first, because `ROLLBACK` alone
/// puts a warning into the server's log when nothing is open. Should it fail,
/// as in a transaction that already failed, the pool closes the connection.
pub(crate) fn pool() -> PgPoolOptions {
    PgPoolOptions::new().after_release(|db, _| {
        Box::pin(async move {
            db.execute("BEGIN; ROLLBACK").await?;
            Ok(true)
        })
    })
}

#[cfg(test)]
mod tests {
    use crate::test_db::Cluster;
    use sqlx::PgPool;
    use std::{
        future::{Future, poll_fn},
        pin::pin,
        task::Poll,
    };

    #[tokio::test]
    async fn migration_numbers_are_unique() {
        // Read the directory on each run. A newly added file alone may not
        // cause Cargo to rebuild the migrations embedded in the daemon.
        let migrations = sqlx::migrate::Migrator::new(std::path::Path::new("migrations"))
            .await
            .unwrap();
        let mut versions = std::collections::HashMap::new();
        for migration in migrations
            .iter()
            .filter(|m| m.migration_type.is_up_migration())
        {
            if let Some(other) = versions.insert(migration.version, &migration.description) {
                panic!(
                    "Migration {:04} is used by both {other} and {}",
                    migration.version, migration.description
                );
            }
        }
    }

    /// Drops `work` where it waits for the `polls`-th time, as axum drops a
    /// handler whose client went away. False when it finished before that.
    async fn dropped_at(polls: usize, work: impl Future) -> bool {
        let mut work = pin!(work);
        let mut seen = 0;
        poll_fn(|cx| match work.as_mut().poll(cx) {
            Poll::Ready(_) => Poll::Ready(false),
            Poll::Pending => {
                seen += 1;
                if seen == polls {
                    Poll::Ready(true)
                } else {
                    Poll::Pending
                }
            }
        })
        .await
    }

    /// What the server says about the connection the pool hands out next.
    async fn next_state(pool: &PgPool, observer: &PgPool) -> String {
        let mut next = pool.acquire().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *next)
            .await
            .unwrap();
        sqlx::query_scalar("SELECT state FROM pg_stat_activity WHERE pid=$1")
            .bind(pid)
            .fetch_one(observer)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_dropped_begin_leaves_no_open_transaction() {
        let Some(cluster) = Cluster::start() else {
            eprintln!("skipped: no PostgreSQL server tools");
            return;
        };
        let observer = cluster.pool("postgres").await;
        // One connection, so the next borrower always gets the same one.
        let pool = super::pool()
            .max_connections(1)
            .connect_with(cluster.options("postgres"))
            .await
            .unwrap();
        sqlx::query("CREATE TABLE kept(n int)")
            .execute(&observer)
            .await
            .unwrap();
        let (mut dropped, mut open, mut lost) = (0, 0, 0);
        for n in 0..400 {
            if !dropped_at(1 + n % 4, pool.begin()).await {
                continue;
            }
            dropped += 1;
            if next_state(&pool, &observer).await != "idle" {
                open += 1;
            }
            // A plain write, reported as done to whoever asked for it.
            sqlx::query("INSERT INTO kept VALUES($1)")
                .bind(n as i32)
                .execute(&pool)
                .await
                .unwrap();
            let kept: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM kept WHERE n=$1)")
                .bind(n as i32)
                .fetch_one(&observer)
                .await
                .unwrap();
            if !kept {
                lost += 1;
            }
        }
        assert!(dropped >= 100, "only {dropped} dropped");
        assert_eq!((open, lost), (0, 0), "of {dropped} dropped");
    }

    #[tokio::test]
    async fn a_failed_open_transaction_is_not_handed_on() {
        let Some(cluster) = Cluster::start() else {
            eprintln!("skipped: no PostgreSQL server tools");
            return;
        };
        let observer = cluster.pool("postgres").await;
        let pool = super::pool()
            .max_connections(1)
            .connect_with(cluster.options("postgres"))
            .await
            .unwrap();
        let mut db = pool.acquire().await.unwrap();
        sqlx::query("BEGIN").execute(&mut *db).await.unwrap();
        sqlx::query("SELECT 1/0")
            .execute(&mut *db)
            .await
            .unwrap_err();
        drop(db);
        assert_eq!(next_state(&pool, &observer).await, "idle");
    }
}
