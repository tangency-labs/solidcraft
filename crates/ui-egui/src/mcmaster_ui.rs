//! Insert > McMaster-Carr: the UI side of `file.insert_mcmaster`. The host opens mcmaster.com in
//! a window of the system's web view (`Services::mcmaster`, `solidcraft_mcmaster`) and sends what
//! the user downloads there on a channel; each 3-D STEP goes into the open design through the
//! window's own STEP insert, named `<part number> <description>`. The last parts are listed in a
//! small window so one can go in again without downloading it again.
//!
//! The browser build has no such window: the button opens mcmaster.com in a new tab, and the
//! STEP goes in with Insert STEP.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::json;
use solidcraft_mcmaster::library::{Library, Part};
use solidcraft_mcmaster::protocol::Event;

use crate::SolveApp;
use crate::ui_kit;

/// The command the Insert tab's button runs.
pub const COMMAND: &str = "file.insert_mcmaster";

/// Opens the window (or brings it to the front); its events go to the sender. `Err`: it can't.
pub type Open = Arc<dyn Fn(Sender<Event>) -> Result<(), String> + Send + Sync>;

/// The events from the window, and the recent parts.
pub struct State {
    tx: Sender<Event>,
    rx: Mutex<Receiver<Event>>,
    /// The parts folder (the host's), whose recent list is shown.
    library: Option<Library>,
    /// The recent-parts window is open.
    recent_open: bool,
    /// The recent parts, read when the window opens and after each download.
    recent: Vec<Part>,
    /// The browser build: open the site in a new tab at the next frame.
    open_site: bool,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx: Mutex::new(rx), library: None, recent_open: false, recent: Vec::new(), open_site: false }
    }
}

/// Give the session the host's way to open the window (call after the services are set).
pub fn install(app: &mut SolveApp) {
    let Some(open) = app.services.mcmaster.clone() else { return };
    app.mcmaster.library = app.services.mcmaster_parts.clone().map(Library::new);
    let tx = app.mcmaster.tx.clone();
    app.session.mcmaster_open = Some(Arc::new(move || open(tx.clone())));
}

/// The Insert tab's button: open the window here, or the site in a new tab in the browser build.
pub fn start(app: &mut SolveApp) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    if app.session.mcmaster_open.is_none() {
        app.mcmaster.open_site = true;
        app.set_status(tr!("ui.mcmaster_web"), false);
        return;
    }
    if app.run(COMMAND, json!({})).is_ok() {
        app.set_status(tr!("ui.mcmaster_opened"), false);
        if let Some(library) = &app.mcmaster.library {
            app.mcmaster.recent = library.recent();
        }
        app.mcmaster.recent_open = !app.mcmaster.recent.is_empty();
    }
}

/// Insert a saved part, named after it, as Insert STEP does from the window (in the background,
/// with no import questions: McMaster's STEP files are parts in millimetres or inches the reader
/// takes from the file).
fn insert(app: &mut SolveApp, path: &str, name: &str) {
    let mut request = crate::file_load::Request::new(path, crate::file_load::Kind::Insert);
    request.options.insert("name".into(), json!(name));
    // A copy in the design: the parts folder is SolidCraft's own, not a file the user manages.
    request.options.insert("link".into(), json!(false));
    match crate::file_load::begin_request(app, request) {
        Ok(()) => app.set_status(tr!("ui.mcmaster_inserting", name = name), false),
        Err(e) => app.set_status(tr!("ui.mcmaster_failed", name = name, error = &e), true),
    }
}

/// Per frame: insert what the window saved, open links that leave the site.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if std::mem::take(&mut app.mcmaster.open_site) {
        ctx.open_url(egui::OpenUrl::new_tab(solidcraft_mcmaster::SITE));
    }
    if app.session.mcmaster_open.is_none() {
        return;
    }
    let events: Vec<Event> = app.mcmaster.rx.lock().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    // The window runs on its own; look again soon while it may send something.
    ctx.request_repaint_after(std::time::Duration::from_millis(300));
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    for event in events {
        match event {
            Event::Saved { path, name, part_number, description, .. } => {
                if let Some(library) = &app.mcmaster.library {
                    let file = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Ok(recent) = library.remember(Part { file, name: name.clone(), part_number, description }) {
                        app.mcmaster.recent = recent;
                    }
                }
                insert(app, &path, &name);
            }
            Event::Downloaded { path } => app.set_status(tr!("ui.mcmaster_downloaded", path = &path), false),
            Event::Failed { file } => app.set_status(tr!("ui.mcmaster_download_failed", file = &file), true),
            Event::External { url } => ctx.open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

/// The recent parts: each goes in again with one click.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.mcmaster.recent_open {
        return;
    }
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let mut chosen = None;
    let parts = app.mcmaster.recent.clone();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_mcmaster_recent"), "import", tr!("ui.mcmaster_recent_title"))
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            for (index, part) in parts.iter().enumerate() {
                if ui_kit::icon_label_button(ui, &part.name, "import", true, false).clicked() {
                    chosen = Some(index);
                }
            }
        });
    if closed || action != ui_kit::Action::None {
        app.mcmaster.recent_open = false;
    }
    let Some(part) = chosen.and_then(|i| parts.get(i)) else { return };
    match app.mcmaster.library.as_ref().and_then(|l| l.path_of(part)) {
        Some(path) => insert(app, &path.to_string_lossy(), &part.name),
        None => app.set_status(tr!("ui.mcmaster_gone", name = &part.name), true),
    }
}
