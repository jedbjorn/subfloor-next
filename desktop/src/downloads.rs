//! Linux WebKit saves. A trusted click supplies a URL and display name, never
//! a destination. The normal navigation and popup policies stay in force.
use super::{browser_url, Connections, Url, WebviewWindow};
use rustix::{
    fs::{open, renameat_with, Mode, OFlags, RenameFlags, CWD},
    process::geteuid,
};
use std::{
    cell::Cell,
    env, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use tauri::Manager;
use webkit2gtk::{
    gio,
    glib::{self, prelude::*},
    DownloadExt, URIResponseExt, UserContentInjectedFrames, UserContentManagerExt, UserScript,
    UserScriptInjectionTime, WebView, WebViewExt,
};

const WORLD: &str = "subfloor-downloads";
const MESSAGE: &str = "subfloorDownload";

struct Attachment {
    name: String,
    mime: &'static str,
}

fn attachment(server: &Url, url: &Url, name: &str) -> Option<Attachment> {
    if url.fragment().is_some() {
        return None;
    }
    if url.scheme() == "blob" {
        let id = url.path().strip_prefix(server.as_str())?;
        if url.query().is_some() || !glib::uuid_string_is_valid(id) {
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
    if let Some(id) = path.strip_prefix("outputs/") {
        if url.query().is_some() || !glib::uuid_string_is_valid(id) {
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
    if !glib::uuid_string_is_valid(id) {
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
    let (stem, ext) = name.rsplit_once('.').ok_or(io::ErrorKind::InvalidInput)?;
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
            temp.with_file_name(format!("{stem} ({n}).{ext}"))
        };
        match renameat_with(CWD, temp, CWD, target, RenameFlags::NOREPLACE) {
            Err(rustix::io::Errno::EXIST) => continue,
            result => return result.map_err(Into::into),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn feedback(view: &WebView, saved: bool) {
    let script = if saved {
        "saveStatus(true)"
    } else {
        "saveStatus(false)"
    };
    view.evaluate_javascript(script, Some(WORLD), None, gio::Cancellable::NONE, |_| {});
}

fn save(
    view: &WebView,
    connections: &Connections,
    folder: Option<&Path>,
    message: &str,
) -> Option<()> {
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
    let temp = folder.join(format!(".{}.partial", glib::uuid_string_random()));
    let save = Save {
        connections: connections.clone(),
        folder: folder.to_owned(),
        destination: temp.to_str()?.to_owned(),
        server,
        url,
        attachment,
        temp,
    };
    start(view, Rc::new(save), 20)
}

struct Save {
    connections: Connections,
    folder: PathBuf,
    destination: String,
    server: Url,
    url: Url,
    attachment: Attachment,
    temp: PathBuf,
}

/// Follow one download to its end. The page hands a blob to WebKit's network
/// process and its URL to us, and on a busy computer our request can get there
/// first. It then fails without a response: ask again, `tries` times at most.
fn start(view: &WebView, save: Rc<Save>, tries: u8) -> Option<()> {
    let download = view.download_uri(save.url.as_str())?;
    download.set_allow_overwrite(false);
    let failed = Rc::new(Cell::new(false));
    download.connect_failed({
        let failed = failed.clone();
        move |_, _| failed.set(true)
    });
    let answered = Rc::new(Cell::new(false));
    // Hook this specific download before WebKit's download-started signal.
    // All unrecognized downloads are cancelled by the window's default policy.
    download.connect_decide_destination({
        let (save, answered) = (save.clone(), answered.clone());
        move |download, _| {
            answered.set(true);
            let valid = download.response().is_some_and(|response| {
                let mime = response.mime_type();
                response.uri().as_deref() == Some(save.url.as_str())
                    && response.status_code() == 200
                    && (mime.as_deref() == Some(save.attachment.mime)
                        || (save.url.path().ends_with("/patch")
                            && mime.as_deref() == Some("application/octet-stream")))
            });
            if valid && save.connections.active() == save.server && prepare(&save.folder).is_ok() {
                download.set_destination(&save.destination);
            } else {
                download.cancel();
            }
            true
        }
    });
    let view = view.downgrade();
    download.connect_finished(move |download| {
        let current = save.connections.active() == save.server;
        if current && failed.get() && !answered.get() && tries > 0 && save.url.scheme() == "blob" {
            let (view, save) = (view.clone(), save.clone());
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                if let Some(view) = view.upgrade() {
                    if start(&view, save, tries - 1).is_none() {
                        feedback(&view, false);
                    }
                }
            });
            return;
        }
        let saved = !failed.get() && current && publish(&save.temp, &save.attachment.name).is_ok();
        if !saved && download.destination().is_some() {
            let _ = fs::remove_file(&save.temp);
        }
        if let Some(view) = view.upgrade().filter(|_| current) {
            feedback(&view, saved);
        }
    });
    Some(())
}

pub fn install(window: &WebviewWindow, connections: Connections) -> tauri::Result<()> {
    let folder = directory(window);
    window.with_webview(move |webview| {
        let view = webview.inner();
        let content = view
            .user_content_manager()
            .expect("WebKit user content manager");
        let weak = view.downgrade();
        content.connect_script_message_received(Some(MESSAGE), move |_, result| {
            if let (Some(view), Some(value)) = (weak.upgrade(), result.js_value()) {
                if save(&view, &connections, folder.as_deref(), &value.to_string()).is_none() {
                    feedback(&view, false);
                }
            }
        });
        assert!(content.register_script_message_handler_in_world(MESSAGE, WORLD));
        content.add_script(&UserScript::for_world(
            include_str!("downloads.js"),
            UserContentInjectedFrames::TopFrame,
            UserScriptInjectionTime::Start,
            WORLD,
            &["http://*/*", "https://*/*"],
            &[],
        ));
    })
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
