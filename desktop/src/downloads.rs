//! Saves from the desktop app's webview: WebKitGTK on Linux, WKWebView on
//! macOS. A trusted click supplies a URL and display name, never a
//! destination. The normal navigation and popup policies stay in force.
use super::{browser_url, Connections, Url, WebviewWindow};
use rustix::{
    fs::{open, renameat_with, Mode, OFlags, RenameFlags, CWD},
    process::geteuid,
};
use std::{
    env, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};
use tauri::Manager;

#[cfg(target_os = "linux")]
mod webkit;
#[cfg(target_os = "linux")]
pub use webkit::install;
#[cfg(target_os = "macos")]
mod wkwebview;
#[cfg(target_os = "macos")]
pub use wkwebview::install;

const WORLD: &str = "subfloor-downloads";
const MESSAGE: &str = "subfloorDownload";
const SCRIPT: &str = include_str!("downloads.js");

struct Attachment {
    name: String,
    /// The one content type the answer may have. Empty: any, for a file
    /// someone sent with a message.
    mime: &'static str,
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(n, b)| match n {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn attachment(server: &Url, url: &Url, name: &str) -> Option<Attachment> {
    if url.fragment().is_some() {
        return None;
    }
    if url.scheme() == "blob" {
        let id = url.path().strip_prefix(server.as_str())?;
        if url.query().is_some() || !uuid(id) {
            return None;
        }
        let mime = match name {
            "subfloor-timing.csv" => "text/csv",
            _ if name.ends_with(".md") => "text/markdown",
            _ => return None,
        };
        return Some(Attachment {
            name: safe_name(name)?,
            mime,
        });
    }
    if !browser_url(url) || url.origin() != server.origin() {
        return None;
    }
    let path = url.path().strip_prefix("/api/")?;
    // Files sent with a message. The Mac app saves them too.
    if let Some(id) = path
        .strip_prefix("files/")
        .filter(|_| cfg!(target_os = "macos"))
    {
        if url.query().is_some() || !uuid(id) {
            return None;
        }
        return Some(Attachment {
            name: sent_name(name)?,
            mime: "",
        });
    }
    if let Some(id) = path.strip_prefix("outputs/") {
        if url.query().is_some() || !uuid(id) {
            return None;
        }
        let mime = match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "md" | "markdown" => "text/plain",
            "html" | "htm" => "text/html",
            _ => return None,
        };
        return Some(Attachment {
            name: safe_name(name)?,
            mime,
        });
    }
    let (id, kind) = path.strip_prefix("runs/")?.split_once('/')?;
    if !uuid(id) {
        return None;
    }
    // Derive run filenames from the route. Ignore Content-Disposition paths.
    let (name, mime) = match (kind, url.query()) {
        ("report", Some("download=true")) => (format!("subfloor-sprint-{id}.html"), "text/html"),
        ("bundle", None) => (format!("subfloor-{id}.bundle"), "application/octet-stream"),
        ("patch", None) => (format!("subfloor-{id}.patch"), "text/plain"),
        ("patch", Some(query)) => {
            let round = query.strip_prefix("round=")?;
            if round.starts_with('0') || !round.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let round = round.parse::<u32>().ok()?;
            (format!("subfloor-{id}-round-{round}.patch"), "text/plain")
        }
        _ => return None,
    };
    Some(Attachment { name, mime })
}

fn safe_name(name: &str) -> Option<String> {
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty()
        || stem.starts_with(['.', '-'])
        || name.trim() != name
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return None;
    }
    let mut result = String::new();
    for c in stem.chars() {
        if result.len() >= 190 {
            break;
        }
        result.push(if c.is_alphanumeric() || " .-_()".contains(c) {
            c
        } else {
            '_'
        });
    }
    Some(format!("{result}.{extension}"))
}

/// A sent file keeps whatever name it had, made safe to see and to write.
fn sent_name(name: &str) -> Option<String> {
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return None;
    }
    let name = name.trim().trim_start_matches(['.', '-']).trim();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, Some(extension)),
        None => (name, None),
    };
    let clean = |part: &str, limit: usize| {
        let mut result = String::new();
        for c in part.chars() {
            if result.len() >= limit {
                break;
            }
            result.push(if c.is_alphanumeric() || " .-_()".contains(c) {
                c
            } else {
                '_'
            });
        }
        result
    };
    let stem = clean(stem, 190);
    if stem.is_empty() {
        return None;
    }
    Some(match extension {
        Some(extension) => format!("{stem}.{}", clean(extension, 20)),
        None => stem,
    })
}

fn directory(window: &WebviewWindow) -> Option<PathBuf> {
    let paths = window.path();
    let home = paths.home_dir().ok()?;
    let downloads = paths
        .download_dir()
        .ok()
        .filter(|dir| dir != &home)
        .unwrap_or_else(|| home.join("Downloads"));
    let folder = downloads.join("Subfloor");
    for root in [
        env::current_dir().ok(),
        paths.runtime_dir().ok(),
        paths.config_dir().ok(),
        paths.cache_dir().ok(),
        paths.data_dir().ok(),
        env::var_os("SF_STATE").map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    {
        if downloads == root
            || folder == root
            || (!home.starts_with(&root) && folder.starts_with(root))
        {
            return None;
        }
    }
    Some(folder)
}

// Never follow directory symlinks, including dangling links or ancestors.
// WebKit opens by pathname, so each ancestor must also be protected against
// replacement by other users (sticky shared ancestors such as /tmp are OK).
fn prepare(directory: &Path) -> io::Result<()> {
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    if !directory.is_absolute()
        || directory.to_str().is_none()
        || directory.components().any(|c| c == Component::ParentDir)
    {
        return Err(denied());
    }
    let mut path = PathBuf::from("/");
    let system = path.metadata()?.uid();
    let uid = geteuid().as_raw();
    for part in directory.components().skip(1) {
        path.push(part);
        let info = match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new().mode(0o700).create(&path)?;
                path.symlink_metadata()?
            }
            result => result?,
        };
        if !info.is_dir()
            || (info.uid() != uid && info.uid() != system)
            || (info.mode() & 0o022 != 0 && info.mode() & 0o1000 == 0)
            || (path == directory && (info.uid() != uid || info.mode() & 0o777 != 0o700))
        {
            return Err(denied());
        }
    }
    Ok(())
}

// Publish only complete private files. An atomic no-replace rename treats
// concurrent saves and existing symlinks just like any other name collision.
fn publish(temp: &Path, name: &str) -> io::Result<()> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem, format!(".{ext}")),
        None => (name, String::new()),
    };
    let file = fs::File::from(open(
        temp,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != geteuid().as_raw() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    for n in 0..1000 {
        let target = if n == 0 {
            temp.with_file_name(name)
        } else {
            temp.with_file_name(format!("{stem} ({n}){ext}"))
        };
        match renameat_with(CWD, temp, CWD, target, RenameFlags::NOREPLACE) {
            Err(rustix::io::Errno::EXIST) => continue,
            result => return result.map_err(Into::into),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// One save the page asked for, checked against the selected server.
struct Save {
    connections: Connections,
    folder: PathBuf,
    server: Url,
    url: Url,
    attachment: Attachment,
    temp: PathBuf,
}

impl Save {
    /// `message` is what downloads.js sends; `unique` names the partial file.
    fn request(
        connections: &Connections,
        folder: Option<&Path>,
        message: &str,
        unique: &str,
    ) -> Option<Self> {
        let (page, href, name): (String, String, String) = serde_json::from_str(message).ok()?;
        let server = connections.active();
        let page = Url::parse(&page).ok()?;
        if !browser_url(&page)
            || page.origin() != server.origin()
            || !matches!(page.path(), "/" | "/index.html")
        {
            return None;
        }
        let url = Url::parse(&href).ok()?;
        let attachment = attachment(&server, &url, &name)?;
        let folder = folder?;
        Some(Self {
            connections: connections.clone(),
            folder: folder.to_owned(),
            temp: folder.join(format!(".{unique}.partial")),
            server,
            url,
            attachment,
        })
    }

    /// The server it came from is still the selected one.
    fn current(&self) -> bool {
        self.connections.active() == self.server
    }

    /// Whether this answer may be written: the same address, a success and the
    /// expected content type, with a private folder ready for it.
    fn accepts(&self, url: Option<&str>, status: u32, mime: Option<&str>) -> bool {
        url.and_then(|url| Url::parse(url).ok()).as_ref() == Some(&self.url)
            && status == 200
            && (self.attachment.mime.is_empty()
                || mime == Some(self.attachment.mime)
                || (self.url.path().ends_with("/patch")
                    && mime == Some("application/octet-stream")))
            && self.current()
            && prepare(&self.folder).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "5817d3b3-bb75-4021-91ee-0c39aef01b30";

    #[test]
    fn exact_origin_and_attachment_routes_only() {
        let server = Url::parse("https://team.example:444/").unwrap();
        let route = |path: &str| attachment(&server, &server.join(path).unwrap(), "ignored.exe");
        let run = format!("api/runs/{ID}");
        assert_eq!(
            route(&format!("{run}/patch?round=3")).unwrap().name,
            format!("subfloor-{ID}-round-3.patch")
        );
        assert_eq!(
            route(&format!("{run}/report?download=true")).unwrap().mime,
            "text/html"
        );
        for bad in [
            format!("https://team.example/{run}/bundle"),
            format!("https://team.example.evil:444/{run}/bundle"),
            format!("https://user@team.example:444/{run}/bundle"),
            format!("http://127.0.0.1:39170/{run}/bundle"),
            format!("file:///{run}/bundle"),
            format!("{run}/bundle#x"),
            format!("{run}/report"),
            format!("{run}/patch?round=0"),
            format!("{run}/patch?round=3&round=4"),
            "api/runs/unknown/patch".to_owned(),
        ] {
            assert!(route(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_workspace_text_exports_can_use_blob_urls() {
        let server = Url::parse("http://127.0.0.1:39170/").unwrap();
        let blob = |origin: &str, name: &str| {
            let url = Url::parse(&format!("blob:{origin}/{ID}")).unwrap();
            attachment(&server, &url, name)
        };
        let active = "http://127.0.0.1:39170";
        assert_eq!(
            blob(active, "subfloor-timing.csv").unwrap().mime,
            "text/csv"
        );
        assert_eq!(blob(active, "Plan.md").unwrap().mime, "text/markdown");
        for origin in [
            "null",
            "file://",
            "https://example.org",
            "http://127.0.0.1:39171",
        ] {
            assert!(blob(origin, "subfloor-timing.csv").is_none());
        }
        for name in [
            "other.csv",
            "notes.html",
            "subfloor-timing.csv.js",
            ".env.md",
        ] {
            assert!(blob(active, name).is_none());
        }
    }

    #[test]
    fn sent_files_are_saved_on_the_mac() {
        let server = Url::parse("https://team.example/").unwrap();
        let url = server.join(&format!("api/files/{ID}")).unwrap();
        let file = |name| attachment(&server, &url, name);
        if !cfg!(target_os = "macos") {
            assert!(file("notes.txt").is_none());
            return;
        }
        for (name, saved) in [
            ("notes.txt", "notes.txt"),
            ("Makefile", "Makefile"),
            (".env", "env"),
            ("..-a b.TAR.gz", "a b.TAR.gz"),
            ("a\u{202e}.p|g", "a_.p_g"),
        ] {
            assert_eq!(file(name).unwrap().name, saved);
        }
        for bad in ["", "...", "../a", "a/b", "line\nbreak"] {
            assert_eq!(file(bad).map(|a| a.name), None, "{bad}");
        }
        let elsewhere = Url::parse(&format!("https://other.example/api/files/{ID}")).unwrap();
        assert!(attachment(&server, &elsewhere, "notes.txt").is_none());
        assert!(attachment(&server, &server.join("api/files/x").unwrap(), "a.md").is_none());
    }

    #[test]
    fn saving_again_keeps_both_files() {
        let folder = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sf-downloads-{}", std::process::id()));
        prepare(&folder).unwrap();
        for (name, kept) in [("a.md", "a (1).md"), ("Makefile", "Makefile (1)")] {
            for _ in 0..2 {
                let temp = folder.join(".x.partial");
                fs::write(&temp, name).unwrap();
                publish(&temp, name).unwrap();
            }
            for file in [name, kept] {
                let path = folder.join(file);
                assert_eq!(fs::read_to_string(&path).unwrap(), name);
                assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
            }
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keeps_private_output_names_flat_and_safe() {
        let server = Url::parse("http://localhost:39170/").unwrap();
        let url = server.join(&format!("api/outputs/{ID}")).unwrap();
        let file = |name| attachment(&server, &url, name);
        for bad in [
            "../a.png",
            "a/b.png",
            "a\\b.png",
            ".hidden.md",
            " leading.md",
            "-option.md",
            "line\nbreak.md",
            "proof.png.desktop",
            "image.svg",
        ] {
            assert!(file(bad).is_none(), "{bad}");
        }
        assert_eq!(file("Présent 2.PNG").unwrap().name, "Présent 2.PNG");
        assert_eq!(file("receipt\u{202e}.mp4").unwrap().name, "receipt_.mp4");
        let long = file(&format!("{}.webm", "ø".repeat(256))).unwrap();
        assert!(long.name.len() <= 200 && long.name.ends_with(".webm"));
    }
}
