//! Linux: WebKitGTK.
use super::{directory, publish, Connections, Save, WebviewWindow, MESSAGE, SCRIPT, WORLD};
use std::{cell::Cell, fs, path::Path, rc::Rc, time::Duration};
use webkit2gtk::{
    gio,
    glib::{self, prelude::*},
    DownloadExt, URIResponseExt, UserContentInjectedFrames, UserContentManagerExt, UserScript,
    UserScriptInjectionTime, WebView, WebViewExt,
};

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
    let save = Save::request(connections, folder, message, &glib::uuid_string_random())?;
    let destination = save.temp.to_str()?.to_owned();
    start(view, Rc::new((save, destination)), 20)
}

/// Follow one download to its end. The page hands a blob to WebKit's network
/// process and its URL to us, and on a busy computer our request can get there
/// first. It then fails without a response: ask again, `tries` times at most.
fn start(view: &WebView, request: Rc<(Save, String)>, tries: u8) -> Option<()> {
    let save = &request.0;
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
        let (request, answered) = (request.clone(), answered.clone());
        move |download, _| {
            answered.set(true);
            let valid = download.response().is_some_and(|response| {
                request.0.accepts(
                    response.uri().as_deref(),
                    response.status_code(),
                    response.mime_type().as_deref(),
                )
            });
            if valid {
                download.set_destination(&request.1);
            } else {
                download.cancel();
            }
            true
        }
    });
    let view = view.downgrade();
    download.connect_finished(move |download| {
        let save = &request.0;
        let current = save.current();
        if current && failed.get() && !answered.get() && tries > 0 && save.url.scheme() == "blob" {
            let (view, request) = (view.clone(), request.clone());
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                if let Some(view) = view.upgrade() {
                    if start(&view, request, tries - 1).is_none() {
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
            SCRIPT,
            UserContentInjectedFrames::TopFrame,
            UserScriptInjectionTime::Start,
            WORLD,
            &["http://*/*", "https://*/*"],
            &[],
        ));
    })
}
