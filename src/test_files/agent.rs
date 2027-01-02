//! `sc test-files` in an agent's turn: list, add with a note, and, on the
//! person's instruction, replace or remove. A file is read only where the
//! agent could read it itself (`files::Reach`).
use super::{Incoming, Kept, Project, commit, listing, note, remove, walk::walk};
use crate::{Api, App, api::access, bad, files::Reach};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
pub(crate) enum Request {
    #[serde(rename = "test_files_list")]
    List,
    #[serde(rename = "test_files_add")]
    Add {
        /// An absolute path to a file or folder.
        source: String,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        replace: bool,
    },
    #[serde(rename = "test_files_remove")]
    Remove { path: String },
}

pub(crate) struct Caller {
    pub app: App,
    pub conversation: Uuid,
    pub project: Uuid,
    pub login: String,
}

impl Caller {
    pub(crate) async fn handle(self, request: Request) -> Api<Value> {
        let project = Project::of(&self.app, self.project);
        match request {
            Request::List => {
                access(&self.app, self.project, &self.login, false).await?;
                self.link(&project).await?;
                listing(&self.app, self.project, true).await
            }
            Request::Add {
                source,
                note: text,
                replace,
            } => {
                access(&self.app, self.project, &self.login, replace).await?;
                let done = self.add(&project, &source, replace, text).await?;
                self.app.changed();
                Ok(done)
            }
            Request::Remove { path } => {
                access(&self.app, self.project, &self.login, true).await?;
                let (count, bytes) = remove(&project, &path).await?;
                self.app.changed();
                Ok(json!({"removed":count,"bytes":bytes}))
            }
        }
    }

    /// The folder a running turn reads shows what was added meanwhile.
    async fn link(&self, project: &Project) -> Api<()> {
        project.view().await.map(drop).map_err(|e| {
            eprintln!("Test files: {e:#}");
            bad("The test files folder could not be prepared.")
        })
    }

    async fn add(
        &self,
        project: &Project,
        source: &str,
        replace: bool,
        text: Option<String>,
    ) -> Api<Value> {
        let source = PathBuf::from(source);
        let name = source
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|_| source.is_absolute())
            .ok_or_else(|| bad("Name a file or folder to add."))?;
        let target = name.to_owned();
        let via: Option<String> = sqlx::query_scalar("SELECT role FROM conversations WHERE id=$1")
            .bind(self.conversation)
            .fetch_optional(&self.app.db)
            .await?;
        let reach = Arc::new(Reach::of(&self.app, &self.login).await?);
        let (found, left) = {
            let (reach, source, target) = (reach.clone(), source.clone(), target.clone());
            tokio::task::spawn_blocking(move || walk(&source, target, |f| reach.folder(f)))
                .await
                .map_err(|_| bad("The folder could not be read."))?
        };
        let (mut added, mut same, mut replaced) = (0, 0, 0);
        let mut refused: Vec<Value> = left
            .into_iter()
            .map(|(path, reason)| json!({"path":path,"reason":reason}))
            .collect();
        for (from, path) in found {
            let taken = {
                let (reach, project) = (reach.clone(), project.clone());
                tokio::task::spawn_blocking(move || take(&reach, &from, &project))
                    .await
                    .map_err(|_| bad("The file could not be read."))?
            };
            let kept = match taken {
                Ok(incoming) => {
                    commit(
                        project,
                        &path,
                        incoming,
                        replace,
                        &self.login,
                        via.as_deref(),
                    )
                    .await
                }
                Err(e) => Err(e),
            };
            match kept {
                Ok(Kept::Added) => added += 1,
                Ok(Kept::Same) => same += 1,
                Ok(Kept::Replaced) => replaced += 1,
                Err(e) => {
                    let reason = e.1.strip_prefix(&format!("{path} ")).unwrap_or(&e.1);
                    refused.push(json!({"path":path,"reason":reason}));
                }
            }
        }
        if added + same + replaced > 0
            && let Some(text) = text.filter(|t| !t.trim().is_empty())
        {
            note(project, &target, &text).await?;
        }
        self.link(project).await?;
        Ok(json!({"path":target,"added":added,"same":same,"replaced":replaced,"refused":refused}))
    }
}

/// A copy of the file at `from`, if the agent may read it.
fn take(reach: &Reach, from: &Path, project: &Project) -> Api<Incoming> {
    let unreadable = || bad("cannot be read by you here");
    let mut file = reach.file(from).ok_or_else(|| {
        let opened = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(from);
        opened.map_or_else(|e| bad(&format!("cannot be read: {e}")), |_| unreadable())
    })?;
    let size = file.metadata().map_or(0, |m| m.len());
    let mut incoming = Incoming::new(project, size)?;
    let mut part = vec![0; 1 << 20];
    loop {
        match file.read(&mut part) {
            Ok(0) => return Ok(incoming),
            Ok(n) => incoming.push(&part[..n])?,
            Err(_) => return Err(unreadable()),
        }
    }
}
