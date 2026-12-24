//! What a release does on GitHub, each step safe to do again: a draft nobody
//! sees, its files, then the tag and the publishing, then the comparison.
use super::{
    plan::{SIGNATURE, SIGNERS, SUMS},
    worker::{Halt, Outcome, Work, stop},
};
use crate::{
    github::broker::{Read, Reply, Repository, Write},
    vault::signing::{NAMESPACE, Public},
};
use serde_json::Value;

/// What GitHub said to a write, as one sentence a person can act on.
fn refusal(doing: &str, reply: &Reply) -> Halt {
    let said = reply.body["message"].as_str().unwrap_or_default();
    match reply.status {
        403 | 429 if said.contains("rate limit") => {
            stop("GitHub takes no more requests from this server for a while. Try again later.")
        }
        401 => stop("GitHub does not accept this project's sign-in. Sign in again."),
        403 | 404 => stop(format!(
            "GitHub did not let the server {doing}. The project's GitHub connection needs the right to write \
             Contents, and Workflows when the release changes files in .github/workflows. For a sign-in \
             with gh, the server owner can run: gh auth refresh -h github.com -s repo,workflow"
        )),
        status => {
            let said: String = said.chars().filter(|c| !c.is_control()).take(200).collect();
            stop(format!(
                "GitHub did not {doing} ({status}{}{said}).",
                if said.is_empty() { "" } else { ": " }
            ))
        }
    }
}

/// What GitHub has under this release's tag, when no draft is recorded here.
enum Late {
    Ours(i64),
    Other,
    Nothing,
}

impl Work {
    pub(super) fn repo(&self) -> Repository<'_> {
        Repository {
            db: &self.app.db,
            project: self.row.project_id,
            revision: self.row.revision,
            name: &self.row.repository,
        }
    }

    fn tag(&self) -> Outcome<&str> {
        self.row
            .tag
            .as_deref()
            .ok_or_else(|| stop("The release has no tag yet."))
    }

    fn commit(&self) -> Outcome<&str> {
        self.row
            .commit_id
            .as_deref()
            .ok_or_else(|| stop("The release has no commit yet."))
    }

    /// The commit a tag points at on GitHub. None: there is no such tag.
    async fn tagged(&self, tag: &str) -> Outcome<Option<String>> {
        let reply = self.repo().look(Read::Tag(tag)).await?;
        match reply.status {
            200 => Ok(Some(
                reply.body["object"]["sha"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )),
            404 => Ok(None),
            _ => Err(refusal("read its tags", &reply)),
        }
    }

    /// Nothing on GitHub has this release's name yet.
    pub(super) async fn unused(&self, tag: &str) -> Outcome {
        if self.tagged(tag).await?.is_some() {
            return Err(stop(format!(
                "The tag {tag} is on GitHub already, and a tag never moves. Choose the next version."
            )));
        }
        let releases = self.repo().get(Read::Releases).await?;
        if releases
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["tag_name"] == tag)
        {
            return Err(stop(format!(
                "GitHub already has a release or a draft for {tag}. Delete the draft there or choose the next version."
            )));
        }
        Ok(())
    }

    fn body(&self, key: &Public) -> String {
        format!(
            "{}\n\n---\n`{SUMS}` lists the checksums, signed with the key `{}`. To check a download:\n\n\
             ```\nssh-keygen -Y verify -f {SIGNERS} -I {} -n {NAMESPACE} -s {SIGNATURE} < {SUMS}\n\
             sha256sum --ignore-missing -c {SUMS}\n```\n",
            self.row.notes.trim_end(),
            key.fingerprint(),
            self.row.repository,
        )
    }

    /// The release on GitHub if it is still there.
    async fn mine(&self) -> Outcome<Option<Value>> {
        let Some(id) = self.row.release_id else {
            return Ok(None);
        };
        let reply = self.repo().look(Read::Release(id)).await?;
        match reply.status {
            200 => Ok(Some(reply.body)),
            404 => Ok(None),
            _ => Err(refusal("read the release", &reply)),
        }
    }

    async fn remember(&mut self, id: Option<i64>) -> Outcome {
        sqlx::query("UPDATE releases SET release_id=$2 WHERE id=$1")
            .bind(self.row.id)
            .bind(id)
            .execute(&self.app.db)
            .await?;
        self.row.release_id = id;
        Ok(())
    }

    /// The draft an answer that got lost left on GitHub.
    async fn answered_late(&self, key: &Public) -> Outcome<Late> {
        let (tag, commit) = (self.tag()?, self.commit()?);
        let releases = self.repo().get(Read::Releases).await?;
        let mut late = Late::Nothing;
        for found in releases.as_array().into_iter().flatten() {
            if found["tag_name"] != tag {
                continue;
            }
            let ours = found["draft"] == true
                && found["target_commitish"] == commit
                && found["body"]
                    .as_str()
                    .is_some_and(|b| b.contains(&key.fingerprint()));
            match found["id"].as_i64() {
                Some(id) if ours => return Ok(Late::Ours(id)),
                _ => late = Late::Other,
            }
        }
        Ok(late)
    }

    async fn draft(&mut self, key: &Public) -> Outcome<i64> {
        if let Some(id) = self.row.release_id
            && self.mine().await?.is_some()
        {
            return Ok(id);
        }
        let (tag, commit) = (self.tag()?.to_owned(), self.commit()?.to_owned());
        match self.answered_late(key).await? {
            Late::Ours(id) => {
                self.remember(Some(id)).await?;
                return Ok(id);
            }
            Late::Other => {
                return Err(stop(format!(
                    "GitHub has another release or draft for {tag} now."
                )));
            }
            Late::Nothing => {}
        }
        let body = self.body(key);
        let reply = self
            .repo()
            .attempt(Write::DraftRelease {
                tag: &tag,
                commit: &commit,
                title: &tag,
                notes: &body,
                prerelease: self.row.prerelease,
            })
            .await?;
        let id = reply.body["id"]
            .as_i64()
            .filter(|_| reply.status == 201)
            .ok_or_else(|| refusal("make the release", &reply))?;
        self.remember(Some(id)).await?;
        Ok(id)
    }

    /// Whether GitHub holds this file as the server made it.
    fn same(asset: &Value, size: u64, sha256: &str) -> bool {
        asset["state"] == "uploaded"
            && asset["size"].as_u64() == Some(size)
            && asset["digest"]
                .as_str()
                .is_none_or(|d| d == format!("sha256:{sha256}"))
    }

    async fn assets(&self, id: i64) -> Outcome<Vec<Value>> {
        let assets = self.repo().get(Read::Assets(id)).await?;
        Ok(assets.as_array().cloned().unwrap_or_default())
    }

    /// Every file is on the draft, whole, and nothing else is.
    async fn complete(&self, id: i64) -> Outcome<bool> {
        let assets = self.assets(id).await?;
        Ok(assets.len() == self.row.files.len()
            && self.row.files.iter().all(|f| {
                assets
                    .iter()
                    .any(|a| a["name"] == f.name.as_str() && Self::same(a, f.size, &f.sha256))
            }))
    }

    pub(super) async fn upload(&mut self, key: &Public) -> Outcome {
        let id = self.draft(key).await?;
        let there = self.assets(id).await?;
        for file in self.row.files.clone() {
            let old = there.iter().find(|a| a["name"] == file.name.as_str());
            if let Some(old) = old {
                if Self::same(old, file.size, &file.sha256) {
                    continue;
                }
                // Half of one, from an upload that broke off.
                let asset = old["id"].as_i64().unwrap_or_default();
                let reply = self
                    .repo()
                    .attempt(Write::DeleteAsset { id: asset })
                    .await?;
                if !matches!(reply.status, 204 | 404) {
                    return Err(refusal("replace a file", &reply));
                }
            }
            self.now(Some(&file.name)).await?;
            let path = self.files().join(&file.name);
            let reply = self.repo().upload(id, &file.name, &path).await?;
            if reply.status != 201 {
                return Err(refusal("take the files", &reply));
            }
            if reply.body["name"] != file.name.as_str()
                || !Self::same(&reply.body, file.size, &file.sha256)
            {
                return Err(stop(format!(
                    "GitHub holds another {} than was sent.",
                    file.name
                )));
            }
        }
        if !self.complete(id).await? {
            return Err(stop("The files on GitHub are not the ones that were sent."));
        }
        Ok(())
    }

    /// The tag, then the release. From here on people can see it.
    pub(super) async fn publish(&mut self) -> Outcome {
        let (tag, commit) = (self.tag()?.to_owned(), self.commit()?.to_owned());
        let id = self
            .row
            .release_id
            .ok_or_else(|| stop("The draft is gone."))?;
        let Some(draft) = self.mine().await? else {
            self.remember(None).await?;
            return Err(Halt::Back("upload"));
        };
        if draft["draft"] == true {
            if !self.complete(id).await? {
                return Err(Halt::Back("upload"));
            }
            self.make_tag(&tag, &commit).await?;
            let sent = self.repo().attempt(Write::PublishRelease { id }).await;
            // A lost answer: GitHub says whether it happened.
            let shown = match self.mine().await? {
                Some(release) => release["draft"] == false,
                None => false,
            };
            if !shown {
                return Err(refusal("publish the release", &sent?));
            }
        } else if self.tagged(&tag).await?.as_deref() != Some(commit.as_str()) {
            return Err(stop(format!(
                "The tag {tag} is at another commit on GitHub."
            )));
        }
        Ok(())
    }

    async fn make_tag(&mut self, tag: &str, commit: &str) -> Outcome {
        let taken = || {
            stop(format!(
                "Someone made the tag {tag} meanwhile, and a tag never moves. Choose the next version."
            ))
        };
        match self.tagged(tag).await? {
            // Made by this release before it was interrupted.
            Some(at) if self.row.tag_made && at == commit => return Ok(()),
            Some(_) => return Err(taken()),
            None => {}
        }
        // Said first: an answer that gets lost must not leave a tag behind.
        self.tag_made(true).await?;
        let reply = self
            .repo()
            .attempt(Write::CreateTag { tag, commit })
            .await?;
        if reply.status != 201 {
            // A failure on GitHub's side can come after the tag was made.
            if reply.status < 500 {
                self.tag_made(false).await?;
            }
            // The name can be taken since the look above.
            return Err(match reply.status {
                409 | 422 if self.tagged(tag).await?.is_some() => taken(),
                _ => refusal("make the tag", &reply),
            });
        }
        Ok(())
    }

    async fn tag_made(&mut self, made: bool) -> Outcome {
        sqlx::query("UPDATE releases SET tag_made=$2 WHERE id=$1")
            .bind(self.row.id)
            .bind(made)
            .execute(&self.app.db)
            .await?;
        self.row.tag_made = made;
        Ok(())
    }

    /// Download everything again, as anyone would. Returns the release's page.
    pub(super) async fn compare(&self) -> Outcome<String> {
        let (tag, commit) = (self.tag()?, self.commit()?);
        let release = self
            .mine()
            .await?
            .ok_or_else(|| stop("The release is gone from GitHub."))?;
        if release["draft"] != false || release["tag_name"] != tag {
            return Err(stop("GitHub does not show the release as published."));
        }
        if self.tagged(tag).await?.as_deref() != Some(commit) {
            return Err(stop(format!(
                "The tag {tag} is at another commit on GitHub."
            )));
        }
        let id = self.row.release_id.unwrap_or_default();
        let assets = self.assets(id).await?;
        for file in &self.row.files {
            self.now(Some(&file.name)).await?;
            let asset = assets
                .iter()
                .find(|a| a["name"] == file.name.as_str())
                .and_then(|a| a["id"].as_i64())
                .ok_or_else(|| stop(format!("{} is missing on GitHub.", file.name)))?;
            let (sum, size) = self.repo().fetch_asset(asset, file.size).await?;
            if sum != file.sha256 || size != file.size {
                return Err(stop(format!(
                    "Published, but {} downloads as another file than was sent.",
                    file.name
                )));
            }
        }
        let page = format!("https://github.com/{}/releases/", self.row.repository);
        Ok(release["html_url"]
            .as_str()
            .filter(|u| u.starts_with("https://github.com/"))
            .map_or_else(|| format!("{page}tag/{tag}"), str::to_owned))
    }

    /// Take back what this release left on GitHub, unless people can see it.
    /// False when it is published after all.
    pub(super) async fn take_back(&mut self) -> Outcome<bool> {
        if self.row.release_id.is_none()
            && let Late::Ours(id) = self.answered_late(&self.key().await?).await?
        {
            self.remember(Some(id)).await?;
        }
        if let Some(id) = self.row.release_id {
            if let Some(release) = self.mine().await? {
                if release["draft"] != true {
                    return Ok(false);
                }
                let reply = self.repo().attempt(Write::DeleteRelease { id }).await?;
                if !matches!(reply.status, 204 | 404) {
                    return Err(refusal("delete the draft", &reply));
                }
            }
            self.remember(None).await?;
        }
        if self.row.tag_made {
            let (tag, commit) = (self.tag()?.to_owned(), self.commit()?.to_owned());
            if self.tagged(&tag).await?.as_deref() == Some(commit.as_str()) {
                let reply = self.repo().attempt(Write::DeleteTag { tag: &tag }).await?;
                if !matches!(reply.status, 204 | 404 | 422) {
                    return Err(refusal("delete the tag", &reply));
                }
            }
            self.tag_made(false).await?;
        }
        Ok(true)
    }
}
