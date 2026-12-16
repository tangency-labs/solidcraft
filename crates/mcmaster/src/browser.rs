//! The browser window: mcmaster.com in the system's own web view (wry). The user browses and
//! signs in as in any browser; nothing is read from the pages and no request is made for them.
//! When they download a 3-D STEP, it is saved in the parts folder and the app is told
//! ([`Event::Saved`]); other downloads go to the Downloads folder as usual.
//!
//! Linux: a GTK window and GTK's main loop. Windows and macOS: a winit window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use wry::{NewWindowResponse, WebContext, WebViewBuilder};

use crate::launcher::Folders;
use crate::partinfo;
use crate::protocol::{self, Event, Request};

/// The page the window opens on.
pub const HOME: &str = "https://www.mcmaster.com/";

/// How often the window looks for the app's requests.
const POLL: Duration = Duration::from_millis(120);

/// What the window starts with.
#[derive(Clone, Debug)]
pub struct Options {
    pub folders: Folders,
    /// The first page (mcmaster.com; a local page in tests).
    pub start: String,
    /// The window's title.
    pub title: String,
}

impl Options {
    pub fn new(folders: Folders) -> Self {
        Self { folders, start: HOME.to_string(), title: "McMaster-Carr".to_string() }
    }

    /// From the arguments after [`crate::launcher::ARG`]: the parts folder, then the profile folder.
    pub fn from_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Self> {
        let parts = PathBuf::from(args.next()?);
        let profile = PathBuf::from(args.next()?);
        Some(Self::new(Folders { parts, profile }))
    }
}

/// A download from its start to its end.
struct Download {
    /// Where it is saved: WKWebView (macOS) reports the end without the path.
    path: PathBuf,
    /// The page it was clicked on, and that page's title, for naming the part.
    page: Option<String>,
    title: Option<String>,
}

/// What the page is, for naming what it downloads, and what the window has to do next.
#[derive(Default)]
struct State {
    page: Option<String>,
    /// The page before `page`: a download's own request passes the navigation handler too, so
    /// when it starts, `page` is the download and this is the page it was clicked on.
    previous: Option<String>,
    title: Option<String>,
    /// A download's file name and page, by its address, from its start to its end.
    downloads: HashMap<String, Download>,
    /// A mcmaster.com page that asked for a new window: shown in this one instead.
    load_here: Option<String>,
}

fn emit(event: &Event) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", protocol::line(event));
    let _ = out.flush();
}

/// The app's requests, read on a thread from standard input. The end of the input (the app has
/// gone) is a request to quit.
fn requests() -> Receiver<Request> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("mcmaster-requests".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Some(request) = protocol::parse::<Request>(&line)
                && tx.send(request).is_err()
            {
                return;
            }
        }
        let _ = tx.send(Request::Quit);
    });
    rx
}

/// Whether the main view may go to `url`: the web's own pages (`about:`, `blob:`, `data:`) and
/// any https page, so the site's sign-in and its embedded frames keep working. Plain http is
/// refused.
fn may_load(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("about:") || url.starts_with("blob:") || url.starts_with("data:")
}

/// The web view, with the handlers that turn a STEP download into a part.
fn builder<'a>(context: &'a mut WebContext, options: &Options, state: Rc<RefCell<State>>) -> WebViewBuilder<'a> {
    let parts = options.folders.parts.clone();
    let started = state.clone();
    let finished = state.clone();
    let titled = state.clone();
    let navigated = state.clone();
    let parts_done = parts.clone();
    // A local start page (tests) may load pages of its own origin as well as https.
    let local = local_origin(&options.start);
    WebViewBuilder::new_with_web_context(context)
        .with_url(&options.start)
        .with_navigation_handler(move |url| {
            let ok = may_load(&url) || local.as_deref().is_some_and(|o| url.starts_with(o));
            if ok {
                let mut s = navigated.borrow_mut();
                s.previous = s.page.replace(url);
            }
            ok
        })
        .with_new_window_req_handler(move |url, _features| {
            if partinfo::is_mcmaster_url(&url) {
                state.borrow_mut().load_here = Some(url);
            } else if url.starts_with("https://") || url.starts_with("http://") {
                emit(&Event::External { url });
            }
            NewWindowResponse::Deny
        })
        .with_document_title_changed_handler(move |title| titled.borrow_mut().title = Some(title))
        .with_download_started_handler(move |url, path: &mut PathBuf| {
            let suggested = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name = partinfo::safe_file_name(&suggested);
            if partinfo::is_step_file(&name) {
                if std::fs::create_dir_all(&parts).is_err() {
                    return true;
                }
                let target = parts.join(&name);
                // The same part saved again replaces the file it saved before.
                let _ = std::fs::remove_file(&target);
                *path = target;
            }
            let mut s = started.borrow_mut();
            let page = if s.page.as_deref() == Some(url.as_str()) { s.previous.clone() } else { s.page.clone() };
            let title = s.title.clone();
            s.downloads.insert(url, Download { path: path.clone(), page, title });
            true
        })
        .with_download_completed_handler(move |url, path, ok| {
            let known = finished.borrow_mut().downloads.remove(&url);
            // WebView2 and WebKitGTK say where the file went; WKWebView does not, so it is where
            // the start of the download put it.
            let Some(path) = path.or_else(|| known.as_ref().map(|k| k.path.clone())).filter(|_| ok) else {
                let file = known.and_then(|k| k.path.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or(url);
                emit(&Event::Failed { file });
                return;
            };
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let in_parts = path.parent().is_some_and(|p| p == parts_done);
            if !(partinfo::is_step_file(&file) && in_parts) {
                emit(&Event::Downloaded { path: path.to_string_lossy().into_owned() });
                return;
            }
            let (page, title) = known.map(|k| (k.page, k.title)).unwrap_or_default();
            let urls: Vec<&str> = page.as_deref().into_iter().chain([url.as_str()]).collect();
            let info = partinfo::resolve(&file, &urls, title.as_deref());
            emit(&Event::Saved {
                path: path.to_string_lossy().into_owned(),
                name: partinfo::component_name(&info, &file),
                part_number: info.part_number,
                description: info.description,
                page,
            });
        })
}

/// `http://127.0.0.1:PORT/` of a start page on this machine, else `None`.
fn local_origin(start: &str) -> Option<String> {
    let rest = start.strip_prefix("http://127.0.0.1:").or_else(|| start.strip_prefix("http://localhost:"))?;
    let port: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let host = if start.starts_with("http://localhost:") { "localhost" } else { "127.0.0.1" };
    (!port.is_empty()).then(|| format!("http://{host}:{port}/"))
}

/// Open the window and run it until it is closed or the app asks it to quit.
pub fn run(options: Options) -> Result<(), String> {
    let _ = std::fs::create_dir_all(&options.folders.profile);
    platform::run(options, requests())
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use gtk::glib;
    use gtk::prelude::*;
    use wry::WebViewBuilderExtUnix;

    pub fn run(options: Options, requests: Receiver<Request>) -> Result<(), String> {
        gtk::init().map_err(|e| format!("GTK could not start: {e}"))?;
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(&options.title);
        window.set_default_size(1280, 860);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        window.add(&column);
        let state = Rc::new(RefCell::new(State::default()));
        let mut context = WebContext::new(Some(options.folders.profile.clone()));
        let webview = builder(&mut context, &options, state.clone()).build_gtk(&column).map_err(|e| e.to_string())?;
        window.show_all();
        window.connect_delete_event(|_, _| {
            gtk::main_quit();
            glib::Propagation::Proceed
        });
        let shown = window.clone();
        glib::timeout_add_local(POLL, move || {
            if let Some(url) = state.borrow_mut().load_here.take() {
                let _ = webview.load_url(&url);
            }
            while let Ok(request) = requests.try_recv() {
                match request {
                    Request::Show => shown.present(),
                    Request::Quit => {
                        gtk::main_quit();
                        return glib::ControlFlow::Break;
                    }
                }
            }
            glib::ControlFlow::Continue
        });
        gtk::main();
        Ok(())
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod platform {
    use super::*;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::{Window, WindowId};

    struct App {
        options: Options,
        requests: Receiver<Request>,
        state: Rc<RefCell<State>>,
        context: WebContext,
        window: Option<Window>,
        webview: Option<wry::WebView>,
        error: Option<String>,
        /// macOS: the Edit menu, kept for as long as the window runs.
        #[cfg(target_os = "macos")]
        menu: Option<muda::Menu>,
    }

    /// macOS: an Edit menu (and Close Window), so the usual shortcuts reach the web view: AppKit
    /// finds Cmd+C, Cmd+V, Cmd+X, Cmd+A, Cmd+Z in the main menu, which an accessory app does not
    /// show but still uses. `None` if it could not be made (the shortcuts then do nothing).
    #[cfg(target_os = "macos")]
    fn edit_menu() -> Option<muda::Menu> {
        use muda::{Menu, PredefinedMenuItem as P, Submenu};
        let window = Submenu::with_items("McMaster-Carr", true, &[&P::close_window(None)]).ok()?;
        let edit = Submenu::with_items(
            "Edit",
            true,
            &[&P::undo(None), &P::redo(None), &P::separator(), &P::cut(None), &P::copy(None), &P::paste(None), &P::select_all(None)],
        )
        .ok()?;
        let menu = Menu::with_items(&[&window, &edit]).ok()?;
        menu.init_for_nsapp();
        Some(menu)
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.window.is_some() {
                return;
            }
            #[cfg(target_os = "macos")]
            {
                self.menu = edit_menu();
            }
            let attributes =
                Window::default_attributes().with_title(&self.options.title).with_inner_size(winit::dpi::LogicalSize::new(1280.0, 860.0));
            let window = match event_loop.create_window(attributes) {
                Ok(w) => w,
                Err(e) => {
                    self.error = Some(e.to_string());
                    return event_loop.exit();
                }
            };
            match builder(&mut self.context, &self.options, self.state.clone()).build(&window) {
                Ok(webview) => self.webview = Some(webview),
                Err(e) => {
                    self.error = Some(e.to_string());
                    return event_loop.exit();
                }
            }
            // Started from SolidCraft's button: in front of it, not behind.
            window.focus_window();
            self.window = Some(window);
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
            if let WindowEvent::CloseRequested = event {
                event_loop.exit();
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if let (Some(url), Some(webview)) = (self.state.borrow_mut().load_here.take(), self.webview.as_ref()) {
                let _ = webview.load_url(&url);
            }
            while let Ok(request) = self.requests.try_recv() {
                match request {
                    Request::Show => {
                        if let Some(w) = &self.window {
                            w.set_minimized(false);
                            w.focus_window();
                        }
                    }
                    Request::Quit => return event_loop.exit(),
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(std::time::Instant::now() + POLL));
        }
    }

    pub fn run(options: Options, requests: Receiver<Request>) -> Result<(), String> {
        let mut builder = EventLoop::builder();
        // macOS: a helper window of SolidCraft's, not a second app in the Dock and the app switcher.
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            builder.with_activation_policy(ActivationPolicy::Accessory);
            // Ours replaces it (`edit_menu`).
            builder.with_default_menu(false);
        }
        let event_loop = builder.build().map_err(|e| e.to_string())?;
        let context = WebContext::new(Some(options.folders.profile.clone()));
        let mut app = App {
            options,
            requests,
            state: Rc::default(),
            context,
            window: None,
            webview: None,
            error: None,
            #[cfg(target_os = "macos")]
            menu: None,
        };
        event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
        app.error.map_or(Ok(()), Err)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
mod platform {
    use super::*;

    pub fn run(_options: Options, _requests: Receiver<Request>) -> Result<(), String> {
        Err("not supported yet: the McMaster-Carr window needs Linux, Windows or macOS".into())
    }
}
