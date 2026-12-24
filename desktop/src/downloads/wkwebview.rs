//! macOS: WKWebView. The same script in its own content world, then WKDownload.
use super::{directory, publish, Connections, Save, WebviewWindow, MESSAGE, SCRIPT, WORLD};
use block2::{DynBlock, RcBlock};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, DefinedClass, MainThreadMarker,
    MainThreadOnly, Message,
};
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSTimer,
    NSURLRequest, NSURLResponse, NSURL, NSUUID,
};
use objc2_web_kit::{
    WKContentWorld, WKDownload, WKDownloadDelegate, WKScriptMessage, WKScriptMessageHandler,
    WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use std::{cell::RefCell, collections::HashMap, fs, path::PathBuf, ptr::NonNull, rc::Rc};

struct Request {
    save: Save,
    view: Retained<WKWebView>,
}

struct Pending {
    request: Rc<Request>,
    // Keeps the address it is filed under its own until it ends.
    _download: Retained<WKDownload>,
    tries: u8,
    answered: bool,
}

struct State {
    connections: Connections,
    folder: Option<PathBuf>,
    world: Retained<WKContentWorld>,
    pending: RefCell<HashMap<usize, Pending>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SubfloorDownloads"]
    #[ivars = State]
    struct Downloads;

    unsafe impl NSObjectProtocol for Downloads {}

    unsafe impl WKScriptMessageHandler for Downloads {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            self.save(message);
        }
    }

    unsafe impl WKDownloadDelegate for Downloads {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            _suggested: &NSString,
            answer: &DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            self.decide(download, response, answer);
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            self.finish(download);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, download: &WKDownload, _: &NSError, _: Option<&NSData>) {
            self.fail(download);
        }
    }
);

fn key(download: &WKDownload) -> usize {
    std::ptr::from_ref(download) as usize
}

impl Downloads {
    fn feedback(&self, view: &WKWebView, saved: bool) {
        let script = NSString::from_str(if saved {
            "saveStatus(true)"
        } else {
            "saveStatus(false)"
        });
        unsafe {
            view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &script,
                None,
                &self.ivars().world,
                None,
            )
        };
    }

    fn save(&self, message: &WKScriptMessage) {
        let Some(view) = (unsafe { message.webView() }) else {
            return;
        };
        let state = self.ivars();
        let save = unsafe { message.body() }
            .downcast::<NSString>()
            .ok()
            .and_then(|body| {
                Save::request(
                    &state.connections,
                    state.folder.as_deref(),
                    &body.to_string(),
                    &NSUUID::UUID().UUIDString().to_string(),
                )
            });
        match save {
            Some(save) => self.start(Rc::new(Request { save, view }), 20),
            None => self.feedback(&view, false),
        }
    }

    /// Follow one download to its end. As on Linux, our request for a blob can
    /// reach WebKit's network process before the page's blob does: ask again,
    /// `tries` times at most.
    fn start(&self, request: Rc<Request>, tries: u8) {
        let address = NSString::from_str(request.save.url.as_str());
        let Some(url) = NSURL::URLWithString(&address) else {
            return self.feedback(&request.view, false);
        };
        let view = request.view.clone();
        let this = self.retain();
        let started = RcBlock::new(move |download: NonNull<WKDownload>| {
            // SAFETY: WebKit passes a live download.
            let download = unsafe { download.as_ref() }.retain();
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
            this.ivars().pending.borrow_mut().insert(
                key(&download),
                Pending {
                    request: request.clone(),
                    _download: download,
                    tries,
                    answered: false,
                },
            );
        });
        unsafe {
            view.startDownloadUsingRequest_completionHandler(
                &NSURLRequest::requestWithURL(&url),
                &started,
            )
        };
    }

    fn decide(
        &self,
        download: &WKDownload,
        response: &NSURLResponse,
        answer: &DynBlock<dyn Fn(*mut NSURL)>,
    ) {
        let request = self
            .ivars()
            .pending
            .borrow_mut()
            .get_mut(&key(download))
            .map(|pending| {
                pending.answered = true;
                pending.request.clone()
            });
        let destination = request.as_ref().and_then(|request| {
            let url = response.URL().and_then(|url| url.absoluteString());
            // WebKit answers a blob without HTTP, so with no status to check.
            let status = response.downcast_ref::<NSHTTPURLResponse>().map_or_else(
                || 200 * isize::from(request.save.url.scheme() == "blob"),
                |response| response.statusCode(),
            );
            let mime = response.MIMEType();
            request
                .save
                .accepts(
                    url.map(|url| url.to_string()).as_deref(),
                    u32::try_from(status).unwrap_or_default(),
                    mime.map(|mime| mime.to_string()).as_deref(),
                )
                .then(|| request.save.temp.to_str())
                .flatten()
        });
        match destination {
            Some(path) => {
                let url = NSURL::fileURLWithPath(&NSString::from_str(path));
                answer.call((Retained::as_ptr(&url).cast_mut(),));
            }
            None => {
                // A refused download may end without another word from WebKit.
                self.ivars().pending.borrow_mut().remove(&key(download));
                answer.call((std::ptr::null_mut(),));
                if let Some(request) = request.filter(|r| r.save.current()) {
                    self.feedback(&request.view, false);
                }
            }
        }
    }

    fn finish(&self, download: &WKDownload) {
        let Some(pending) = self.ivars().pending.borrow_mut().remove(&key(download)) else {
            return;
        };
        let save = &pending.request.save;
        let current = save.current();
        let saved = current && publish(&save.temp, &save.attachment.name).is_ok();
        if !saved {
            let _ = fs::remove_file(&save.temp);
        }
        if current {
            self.feedback(&pending.request.view, saved);
        }
    }

    fn fail(&self, download: &WKDownload) {
        let Some(pending) = self.ivars().pending.borrow_mut().remove(&key(download)) else {
            return;
        };
        let (request, tries) = (pending.request, pending.tries);
        if !request.save.current() {
            let _ = fs::remove_file(&request.save.temp);
        } else if !pending.answered && tries > 0 && request.save.url.scheme() == "blob" {
            let this = self.retain();
            let again = RcBlock::new(move |_: NonNull<NSTimer>| {
                this.start(request.clone(), tries - 1);
            });
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.1, false, &again) };
        } else {
            let _ = fs::remove_file(&request.save.temp);
            self.feedback(&request.view, false);
        }
    }
}

pub fn install(window: &WebviewWindow, connections: Connections) -> tauri::Result<()> {
    let folder = directory(window);
    window.with_webview(move |webview| {
        let mtm = MainThreadMarker::new().expect("Webview callbacks run on the main thread");
        // SAFETY: Tauri hands over its live WKUserContentController.
        let content: &WKUserContentController = unsafe { &*webview.controller().cast() };
        unsafe {
            let world = WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm);
            let handler = Downloads::alloc(mtm).set_ivars(State {
                connections,
                folder,
                world: world.clone(),
                pending: RefCell::default(),
            });
            let handler: Retained<Downloads> = msg_send![super(handler), init];
            content.addScriptMessageHandler_contentWorld_name(
                ProtocolObject::from_ref(&*handler),
                &world,
                &NSString::from_str(MESSAGE),
            );
            content.addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(SCRIPT),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    true,
                    &world,
                ),
            );
        }
    })
}
