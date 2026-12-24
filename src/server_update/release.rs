//! The server's own releases on GitHub, read and downloaded with the add-on
//! components' fetch code: the same host allow-list and redirect pairs, the
//! same size caps, and a download is kept only when the release's `.sha256`
//! file, GitHub's asset digest and the computed SHA-256 agree.
//!
//! A release for this platform is a tag `v<version>` (drafts never count,
//! pre-releases do: the alpha line is published as pre-releases) with two
//! assets: `subfloor-next-<version>-linux-<arch>.tar.gz` and the same name
//! with `.sha256` (one `<sha256>  <file>` line, as `sha256sum` writes it).
//!
//! `subfloord release check|fetch` is how `scripts/subfloor update` uses this
//! code, so there is one downloader.
use super::install::{CloneProblem, Target, clone_target};
use super::version::Release;
use crate::components::fetch::{
    Evidence, GITHUB, MAX_JSON, MAX_SUMS, Problem, Upstream, listed_sum, release_asset, verify,
};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};

/// A release archive is far smaller; anything larger is refused.
pub const MAX_ARCHIVE: u64 = 1 << 30;

/// `owner/name` of the project's repository, from Cargo.toml.
pub fn repository() -> Option<&'static str> {
    let slug = env!("CARGO_PKG_REPOSITORY").strip_prefix("https://github.com/")?;
    let (owner, name) = slug.split_once('/')?;
    let part = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    (part(owner) && part(name) && !name.contains('/')).then_some(slug)
}

/// This machine's archive name for a version.
pub fn archive(version: &Release, arch: &str) -> String {
    format!("subfloor-next-{version}-linux-{arch}.tar.gz")
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Named>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

/// Each published release and whether it has both files for `arch`.
/// Drafts and tags that are not plain versions are left out.
pub fn listed(body: &[u8], arch: &str) -> Result<Vec<(Release, bool)>, Problem> {
    let listed: Vec<Listed> = serde_json::from_slice(body).map_err(|_| Problem::Invalid)?;
    Ok(listed
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = Release::from_tag(&r.tag_name)?;
            let file = archive(&version, arch);
            let sums = format!("{file}.sha256");
            let has = |name: &str| r.assets.iter().any(|a| a.name == name);
            Some((version, has(&file) && has(&sums)))
        })
        .collect())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Pick {
    /// The version to install.
    Newer(Release),
    /// Nothing newer than what runs.
    Current,
    /// A newer release exists, but not for this platform.
    Platform(Release),
    /// The requested version is not published.
    Missing,
    /// The requested version is not newer than what runs.
    Older,
}

/// The newest release for this platform above `current`, or exactly `to`.
pub fn pick(releases: &[(Release, bool)], current: &Release, to: Option<&Release>) -> Pick {
    if let Some(to) = to {
        return match releases.iter().find(|(v, _)| v == to) {
            None => Pick::Missing,
            Some(_) if to <= current => Pick::Older,
            Some((v, false)) => Pick::Platform(v.clone()),
            Some((v, true)) => Pick::Newer(v.clone()),
        };
    }
    let newer = releases.iter().filter(|(v, _)| v > current);
    if let Some((v, _)) = newer
        .clone()
        .filter(|(_, ok)| *ok)
        .max_by(|a, b| a.0.cmp(&b.0))
    {
        return Pick::Newer(v.clone());
    }
    match newer.max_by(|a, b| a.0.cmp(&b.0)) {
        Some((v, _)) => Pick::Platform(v.clone()),
        None => Pick::Current,
    }
}

/// The release a clone is compared with: the one asked for, or the newest
/// that is at least the version it was built from. A clone builds from
/// source, so a release without a download for this platform counts. The
/// same version counts too: the checkout can be older than its tag.
pub fn for_clone(releases: &[(Release, bool)], current: &Release, to: Option<&Release>) -> Pick {
    let all: Vec<_> = releases.iter().map(|(v, _)| (v.clone(), true)).collect();
    if to.is_some() {
        return pick(&all, current, to);
    }
    match all.into_iter().map(|(v, _)| v).max() {
        Some(v) if v >= *current => Pick::Newer(v),
        _ => Pick::Current,
    }
}

/// The live release list (the 30 newest), read for `arch`.
pub async fn releases(upstream: &Upstream, arch: &str) -> Result<Vec<(Release, bool)>, Problem> {
    let repo = repository().ok_or(Problem::Invalid)?;
    let url = upstream.url(
        "api.github.com",
        &format!("/repos/{repo}/releases?per_page=30"),
    );
    listed(&upstream.bytes(url, MAX_JSON, GITHUB).await?, arch)
}

/// Download one release archive into `folder` and verify it three ways.
/// A partial or refused download is removed.
pub async fn download(
    upstream: &Upstream,
    version: &Release,
    arch: &str,
    folder: &Path,
) -> Result<PathBuf, Problem> {
    let repo = repository().ok_or(Problem::Invalid)?;
    let tag = version.tag();
    let file = archive(version, arch);
    let record = upstream
        .bytes(
            upstream.url(
                "api.github.com",
                &format!("/repos/{repo}/releases/tags/{tag}"),
            ),
            MAX_JSON,
            GITHUB,
        )
        .await?;
    let (asset_size, digest) = release_asset(&record, &tag, true, &file)?;
    if asset_size > MAX_ARCHIVE {
        return Err(Problem::Invalid);
    }
    let sums = upstream
        .bytes(
            upstream.url(
                "github.com",
                &format!("/{repo}/releases/download/{tag}/{file}.sha256"),
            ),
            MAX_SUMS,
            GITHUB,
        )
        .await?;
    let listed = listed_sum(&sums, &file)?;
    let partial = folder.join(format!(".partial-{}", uuid::Uuid::new_v4()));
    let url = upstream.url(
        "github.com",
        &format!("/{repo}/releases/download/{tag}/{file}"),
    );
    let checked = upstream
        .save(url, MAX_ARCHIVE, &partial, GITHUB)
        .await
        .and_then(|(computed, size)| {
            verify(
                &Evidence {
                    listed: &listed,
                    digest: &digest,
                    asset_size,
                    computed: &computed,
                    size,
                    pinned: None,
                },
                MAX_ARCHIVE,
            )
        });
    let target = folder.join(&file);
    if let Err(p) = checked {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(p);
    }
    if tokio::fs::rename(&partial, &target).await.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(Problem::Unreachable);
    }
    Ok(target)
}

pub fn arch() -> &'static str {
    std::env::consts::ARCH
}

/// `subfloord release check [--to VERSION]`,
/// `subfloord release clone FOLDER [--to VERSION]` and
/// `subfloord release fetch VERSION FOLDER`, for scripts/update. One JSON
/// line on stdout; exit 0 with an answer, 1 with `{"problem": CODE}`, 2 on
/// wrong arguments. Nothing fetched is printed.
pub fn main(args: &[String]) -> i32 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return 1,
    };
    let current = super::install::archive_version();
    let answer = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check"] => runtime.block_on(check(&current, None)),
        ["check", "--to", to] => match Release::parse(to) {
            Some(to) => runtime.block_on(check(&current, Some(&to))),
            None => return usage(),
        },
        ["clone", folder] => runtime.block_on(clone(Path::new(folder), &current, None)),
        ["clone", folder, "--to", to] => match Release::parse(to) {
            Some(to) => runtime.block_on(clone(Path::new(folder), &current, Some(&to))),
            None => return usage(),
        },
        ["fetch", version, folder] => {
            let (Some(version), true) = (Release::parse(version), private_folder(folder)) else {
                return usage();
            };
            runtime.block_on(fetch(&version, Path::new(folder)))
        }
        _ => return usage(),
    };
    match answer {
        Ok(value) => {
            println!("{value}");
            0
        }
        Err(p) => {
            println!("{}", json!({"problem": p.code()}));
            1
        }
    }
}

fn usage() -> i32 {
    eprintln!(
        "Usage: subfloord release check [--to VERSION] | clone FOLDER [--to VERSION] | fetch VERSION FOLDER"
    );
    2
}

/// An absolute, existing directory of this user's that nobody else can read.
fn private_folder(folder: &str) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let path = Path::new(folder);
    path.is_absolute()
        && std::fs::symlink_metadata(path).is_ok_and(|m| {
            m.is_dir()
                && m.uid() == unsafe { libc::getuid() }
                && m.permissions().mode() & 0o077 == 0
        })
}

async fn check(current: &Release, to: Option<&Release>) -> Result<serde_json::Value, Problem> {
    let upstream = Upstream::for_updates().map_err(|_| Problem::Unreachable)?;
    let list = releases(&upstream, arch()).await?;
    let (state, newest) = match pick(&list, current, to) {
        Pick::Newer(v) => ("newer", Some(v)),
        Pick::Current => ("current", None),
        Pick::Platform(v) => ("platform", Some(v)),
        Pick::Missing => ("missing", None),
        Pick::Older => ("older", None),
    };
    Ok(json!({
        "current": current.to_string(),
        "state": state,
        "newest": newest.map(|v| v.to_string()),
    }))
}

/// What a clone can go to, for the app and for scripts/update.
pub async fn clone_update(
    root: &Path,
    current: &Release,
    to: Option<&Release>,
) -> Result<(Pick, Option<Target>), CloneUpdate> {
    let upstream = Upstream::for_updates().map_err(|_| CloneUpdate::List(Problem::Unreachable))?;
    let list = releases(&upstream, arch())
        .await
        .map_err(CloneUpdate::List)?;
    let picked = for_clone(&list, current, to);
    let Pick::Newer(version) = &picked else {
        return Ok((picked, None));
    };
    Ok(match clone_target(root, version, current).await {
        Ok(Some(target)) => (picked, Some(target)),
        Ok(None) => (Pick::Current, None),
        Err(p) => return Err(CloneUpdate::Clone(p)),
    })
}

/// Why a clone cannot say what it can go to.
#[derive(Debug, PartialEq, Eq)]
pub enum CloneUpdate {
    List(Problem),
    Clone(CloneProblem),
}

impl CloneUpdate {
    pub fn code(&self) -> &'static str {
        match self {
            CloneUpdate::List(p) => p.code(),
            CloneUpdate::Clone(CloneProblem::Remote) => "branch",
            CloneUpdate::Clone(CloneProblem::Diverged) => "diverged",
            CloneUpdate::Clone(CloneProblem::Unreachable) => "unreachable",
        }
    }
}

async fn clone(
    root: &Path,
    current: &Release,
    to: Option<&Release>,
) -> Result<serde_json::Value, Problem> {
    let (state, target) = match clone_update(root, current, to).await {
        Ok((Pick::Newer(_), target)) => ("newer", target),
        Ok((Pick::Missing, _)) => ("missing", None),
        Ok((Pick::Older, _)) => ("older", None),
        Ok(_) => ("current", None),
        Err(CloneUpdate::List(p)) => return Err(p),
        Err(e) => (e.code(), None),
    };
    Ok(json!({
        "current": current.to_string(),
        "state": state,
        "newest": target.as_ref().map(|t| t.version.to_string()),
        "commit": target.map(|t| t.commit),
    }))
}

async fn fetch(version: &Release, folder: &Path) -> Result<serde_json::Value, Problem> {
    let upstream = Upstream::for_updates().map_err(|_| Problem::Unreachable)?;
    let path = download(&upstream, version, arch(), folder).await?;
    Ok(json!({"file": path}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Release {
        Release::parse(s).unwrap()
    }

    #[test]
    fn the_repository_comes_from_cargo() {
        let slug = repository().unwrap();
        assert_eq!(slug.matches('/').count(), 1);
        assert!(env!("CARGO_PKG_REPOSITORY").ends_with(slug));
    }

    #[test]
    fn the_list_keeps_pre_releases_and_this_platform() {
        let x = "x86_64";
        let both = |ver: &str| {
            format!(
                r#"[{{"name":"subfloor-next-{ver}-linux-x86_64.tar.gz"}},{{"name":"subfloor-next-{ver}-linux-x86_64.tar.gz.sha256"}}]"#
            )
        };
        let body = format!(
            r#"[{{"tag_name":"v0.4.0-alpha.2","prerelease":true,"assets":{}}},
               {{"tag_name":"v0.5.0","draft":true,"assets":{}}},
               {{"tag_name":"v0.4.1","assets":[{{"name":"subfloor-next-0.4.1-linux-x86_64.tar.gz"}}]}},
               {{"tag_name":"v0.4.2","assets":[{{"name":"subfloor-next-0.4.2-linux-aarch64.tar.gz"}},
                    {{"name":"subfloor-next-0.4.2-linux-aarch64.tar.gz.sha256"}}]}},
               {{"tag_name":"nightly","assets":[]}},{{"tag_name":"v0.3.3"}}]"#,
            both("0.4.0-alpha.2"),
            both("0.5.0")
        );
        let list = listed(body.as_bytes(), x).unwrap();
        assert_eq!(
            list,
            vec![
                (v("0.4.0-alpha.2"), true),
                (v("0.4.1"), false),
                (v("0.4.2"), false),
                (v("0.3.3"), false)
            ]
        );
        assert_eq!(
            listed(body.as_bytes(), "aarch64").unwrap()[2],
            (v("0.4.2"), true)
        );
        for bad in [
            &b"{\"message\":\"rate limited\"}"[..],
            b"",
            b"[{\"draft\":false}]",
        ] {
            assert_eq!(listed(bad, x), Err(Problem::Invalid));
        }
    }

    #[test]
    fn picking_prefers_the_newest_for_this_platform() {
        let list = vec![
            (v("0.4.0-alpha.1"), true),
            (v("0.4.0-alpha.2"), true),
            (v("0.4.1"), false),
            (v("0.3.3"), true),
        ];
        let now = v("0.3.3");
        assert_eq!(pick(&list, &now, None), Pick::Newer(v("0.4.0-alpha.2")));
        assert_eq!(
            pick(&list, &v("0.4.0-alpha.2"), None),
            Pick::Platform(v("0.4.1"))
        );
        assert_eq!(pick(&list, &v("0.4.1"), None), Pick::Current);
        assert_eq!(pick(&[], &now, None), Pick::Current);
        let to = |s: &str| pick(&list, &now, Some(&v(s)));
        assert_eq!(to("0.4.0-alpha.1"), Pick::Newer(v("0.4.0-alpha.1")));
        assert_eq!(to("0.4.1"), Pick::Platform(v("0.4.1")));
        assert_eq!(to("0.9.0"), Pick::Missing);
        assert_eq!(to("0.3.3"), Pick::Older);
        assert_eq!(
            pick(&list, &v("0.4.0-alpha.2"), Some(&v("0.4.0-alpha.1"))),
            Pick::Older
        );
    }

    #[test]
    fn a_clone_follows_the_newest_release_whatever_its_downloads() {
        let list = vec![
            (v("0.4.0-alpha.1"), true),
            (v("0.4.0-alpha.3"), false),
            (v("0.4.0-alpha.2"), true),
        ];
        let now = |s: &str| for_clone(&list, &v(s), None);
        assert_eq!(now("0.4.0-alpha.1"), Pick::Newer(v("0.4.0-alpha.3")));
        // Its checkout may be older than the tag: Git tells them apart.
        assert_eq!(now("0.4.0-alpha.3"), Pick::Newer(v("0.4.0-alpha.3")));
        assert_eq!(now("0.4.0-alpha.4"), Pick::Current);
        assert_eq!(for_clone(&[], &v("0.4.0"), None), Pick::Current);
        let to = |s: &str| for_clone(&list, &v("0.4.0-alpha.2"), Some(&v(s)));
        assert_eq!(to("0.4.0-alpha.3"), Pick::Newer(v("0.4.0-alpha.3")));
        assert_eq!(to("0.4.0-alpha.1"), Pick::Older);
        assert_eq!(to("0.5.0"), Pick::Missing);
    }

    #[test]
    fn archive_names_follow_the_package_script() {
        assert_eq!(
            archive(&v("0.4.0-alpha.1"), "x86_64"),
            "subfloor-next-0.4.0-alpha.1-linux-x86_64.tar.gz"
        );
    }

    #[test]
    fn release_records_accept_pre_releases_only_here() {
        let sum = "6ff7243e5783287a36205c832dff1117313e001dae58a4d98f6d7bb2d5d125e2";
        let body = format!(
            r#"{{"tag_name":"v0.4.0-alpha.1","prerelease":true,"assets":[{{"name":"a.tar.gz","size":9,"digest":"sha256:{sum}"}}]}}"#
        );
        assert_eq!(
            release_asset(body.as_bytes(), "v0.4.0-alpha.1", true, "a.tar.gz").unwrap(),
            (9, sum.into())
        );
        assert_eq!(
            release_asset(body.as_bytes(), "v0.4.0-alpha.1", false, "a.tar.gz"),
            Err(Problem::Invalid)
        );
        assert_eq!(
            release_asset(body.as_bytes(), "v0.4.0-alpha.2", true, "a.tar.gz"),
            Err(Problem::Invalid)
        );
        let draft = body.replace("\"prerelease\"", "\"draft\":true,\"prerelease\"");
        assert_eq!(
            release_asset(draft.as_bytes(), "v0.4.0-alpha.1", true, "a.tar.gz"),
            Err(Problem::Invalid)
        );
    }
}
