//! A disposable PostgreSQL cluster for tests that need the database:
//! initdb into a temporary directory, Unix socket only, no TCP listener.
//! None when the server tools are not installed.
use sqlx::{PgPool, postgres::PgConnectOptions};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

pub(crate) struct Cluster {
    dir: tempfile::TempDir,
    child: Child,
}

impl Drop for Cluster {
    fn drop(&mut self) {
        // SAFETY: signals only the postgres child this test started.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        let _ = self.child.wait();
    }
}

fn tool(name: &str) -> Option<PathBuf> {
    let found = Command::new(name)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if found {
        return Some(PathBuf::from(name));
    }
    let out = Command::new("pg_config").arg("--bindir").output().ok()?;
    let bin = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()).join(name);
    bin.exists().then_some(bin)
}

impl Cluster {
    pub(crate) fn start() -> Option<Self> {
        Self::start_with(&[])
    }

    pub(crate) fn start_with(args: &[&str]) -> Option<Self> {
        let cluster = Self::try_start(args);
        assert!(
            cluster.is_some() || std::env::var_os("SF_REQUIRE_TEST_DB").is_none(),
            "Release tests need a disposable PostgreSQL cluster. Check initdb, postgres and TMPDIR."
        );
        cluster
    }

    fn try_start(args: &[&str]) -> Option<Self> {
        let (initdb, postgres) = (tool("initdb")?, tool("postgres")?);
        let dir = tempfile::Builder::new().prefix("sfv").tempdir().ok()?;
        let (data, socket) = (dir.path().join("d"), dir.path().join("s"));
        std::fs::create_dir(&socket).ok()?;
        let made = Command::new(initdb)
            .arg("-D")
            .arg(&data)
            .args(["--encoding=UTF8", "--locale=C", "--auth=trust", "-U", "sf"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        assert!(made.success(), "initdb failed");
        let child = Command::new(postgres)
            .arg("-D")
            .arg(&data)
            .arg("-k")
            .arg(&socket)
            .args([
                "-c",
                "listen_addresses=",
                "-c",
                "fsync=off",
                "-c",
                "shared_buffers=16MB",
            ])
            .args(["-c", "max_connections=30"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self { dir, child })
    }

    pub(crate) fn options(&self, db: &str) -> PgConnectOptions {
        PgConnectOptions::new()
            .socket(self.dir.path().join("s"))
            .username("sf")
            .database(db)
    }

    pub(crate) async fn pool(&self, db: &str) -> PgPool {
        for _ in 0..200 {
            if let Ok(pool) = crate::database::pool()
                .max_connections(4)
                .connect_with(self.options(db))
                .await
            {
                return pool;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("PostgreSQL did not start");
    }
}

/// An App on this database, with nothing else behind it.
pub(crate) fn app(db: PgPool) -> crate::App {
    use clap::Parser;
    crate::App {
        cfg: std::sync::Arc::new(crate::Config::parse_from([
            "subfloord",
            "--state",
            "/nonexistent",
        ])),
        db,
        events: tokio::sync::broadcast::channel(4).0,
        input: Default::default(),
        permissions: tokio::sync::watch::channel(()).0,
        markdown: Default::default(),
        access: std::sync::Arc::new(std::sync::RwLock::new(crate::connections::Access {
            owner: "local".into(),
            host: None,
            port: None,
            operators: false,
        })),
        harness: Default::default(),
    }
}
