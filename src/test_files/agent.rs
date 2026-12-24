//! `sc test-files` in an agent's turn: list, add with a note, and, on the
//! person's instruction, replace or remove. A file is read only where the
//! agent could read it itself (`files::Reach`).
use super::{Incoming, Kept, Project, commit, listing, note, remove};
use crate::{Api, App, api::access, bad, files::Reach};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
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
        /// The folder it goes into; none for the top.
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        replace: bool,
    },
    #[serde(rename = "test_files_note")]
    Note { path: String, note: String },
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
                let mut all = listing(&self.app, self.project).await?;
                all["folder"] = self.folder(&project).await?;
                Ok(all)
            }
            Request::Add {
                source,
                to,
                note: text,
                replace,
            } => {
                access(&self.app, self.project, &self.login, replace).await?;
                let done = self.add(&project, &source, to, replace, text).await?;
                self.app.changed();
                Ok(done)
            }
            Request::Note { path, note: text } => {
                access(&self.app, self.project, &self.login, false).await?;
                note(&project, &path, &text).await?;
                self.app.changed();
                Ok(json!({"noted":path}))
            }
            Request::Remove { path } => {
                access(&self.app, self.project, &self.login, true).await?;
                let (count, bytes) = remove(&project, &path).await?;
                self.app.changed();
                Ok(json!({"removed":count,"bytes":bytes}))
            }
        }
    }

    async fn folder(&self, project: &Project) -> Api<Value> {
        let view = project.view().await.map_err(|e| {
            eprintln!("Test files: {e:#}");
            bad("The test files folder could not be prepared.")
        })?;
        Ok(json!(view))
    }

    async fn add(
        &self,
        project: &Project,
        source: &str,
        to: Option<String>,
        replace: bool,
        text: Option<String>,
    ) -> Api<Value> {
        let source = PathBuf::from(source);
        let name = source
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|_| source.is_absolute())
            .ok_or_else(|| bad("Name a file or folder to add."))?;
        let to = to.unwrap_or_default();
        let target = match to.trim_matches('/') {
            "" => name.to_owned(),
            folder => format!("{folder}/{name}"),
        };
        let via: Option<String> = sqlx::query_scalar("SELECT role FROM conversations WHERE id=$1")
            .bind(self.conversation)
            .fetch_optional(&self.app.db)
            .await?;
        let found = {
            let (source, target) = (source.clone(), target.clone());
            tokio::task::spawn_blocking(move || walk(&source, target))
                .await
                .map_err(|_| bad("The folder could not be read."))?
        };
        let (mut added, mut same, mut replaced) = (0, 0, 0);
        let mut refused = Vec::new();
        let reach = Arc::new(Reach::of(&self.app, &self.login).await?);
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
                Err(e) => refused.push(json!({"path":path,"reason":e.1})),
            }
        }
        if added + same + replaced > 0
            && let Some(text) = text.filter(|t| !t.trim().is_empty())
        {
            note(project, &target, &text).await?;
        }
        Ok(
            json!({"path":target,"added":added,"same":same,"replaced":replaced,
            "refused":refused,"folder":self.folder(project).await?}),
        )
    }
}

/// The files at `source` with the names they get, links left out.
fn walk(source: &Path, target: String) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut next = vec![(source.to_owned(), target)];
    while let Some((path, name)) = next.pop() {
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {
                for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
                    if let Some(part) = entry.file_name().to_str() {
                        next.push((entry.path(), format!("{name}/{part}")));
                    }
                }
            }
            // A link, or nothing there, is said so when it is taken.
            _ => found.push((path, name)),
        }
    }
    found.sort();
    found
}

/// A copy of the file at `from`, if the agent may read it and it is no link.
fn take(reach: &Reach, from: &Path, project: &Project) -> Api<Incoming> {
    let unreadable = || bad("Not a file you can read. Links are not added.");
    if !fs::symlink_metadata(from).is_ok_and(|m| m.is_file()) {
        return Err(unreadable());
    }
    let mut file = reach.file(from).ok_or_else(unreadable)?;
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
