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
    } else {
        // No window here (a Linux system without WebKitGTK): the site in the system's browser.
        app.mcmaster.open_site = true;
        app.set_status(tr!("ui.mcmaster_web"), false);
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
            Event::NoWindow => {
                ctx.open_url(egui::OpenUrl::new_tab(solidcraft_mcmaster::SITE));
                app.set_status(tr!("ui.mcmaster_web"), false);
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("solidcraft-mcmaster-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A host whose "window" saves one STEP the moment it opens, as the real one does when the
    /// user downloads a part: (the harness, how many times the window was opened).
    fn harness(parts: &std::path::Path) -> (Harness, Arc<Mutex<usize>>) {
        let cylinder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder.step");
        let saved = parts.join("91251A540_Black-Oxide Alloy Steel Socket Head Screw.STEP");
        std::fs::copy(&cylinder, &saved).unwrap();
        let mut h = Harness::new();
        h.app.home.open = false;
        let opens = Arc::new(Mutex::new(0));
        let count = opens.clone();
        h.app.services.mcmaster_parts = Some(parts.to_path_buf());
        h.app.services.mcmaster = Some(Arc::new(move |events: Sender<Event>| {
            *count.lock().unwrap() += 1;
            let file = saved.file_name().unwrap().to_string_lossy().into_owned();
            let info = solidcraft_mcmaster::partinfo::resolve(&file, &[], None);
            events
                .send(Event::Saved {
                    path: saved.to_string_lossy().into_owned(),
                    name: solidcraft_mcmaster::partinfo::component_name(&info, &file),
                    part_number: info.part_number,
                    description: info.description,
                    page: Some("https://www.mcmaster.com/91251A540/".into()),
                })
                .unwrap();
            Ok(())
        }));
        install(&mut h.app);
        (h, opens)
    }

    fn components(h: &Harness) -> Vec<String> {
        h.app.session.doc.components.iter().map(|c| c.name.clone()).collect()
    }

    /// The button opens the window, and the STEP downloaded there goes into the design as a part
    /// named with its part number and description, and joins the recent list, from which it goes
    /// in again without the window.
    #[test]
    fn a_downloaded_step_goes_in_named_and_comes_back_from_the_recent_list() {
        let parts = scratch("insert");
        let (mut h, opens) = harness(&parts);
        h.app.start(COMMAND);
        h.settle();
        assert_eq!(*opens.lock().unwrap(), 1);
        let name = "91251A540 Black-Oxide Alloy Steel Socket Head Screw";
        assert_eq!(components(&h).iter().filter(|c| c.as_str() == name).count(), 1, "{:?}", components(&h));
        let recent = Library::new(&parts).recent();
        assert_eq!(recent.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), [name]);
        // Insert again from the list: a second copy, no window opened.
        h.app.mcmaster.recent_open = true;
        h.frames(2);
        h.step(&json!({"widget": name})).unwrap();
        h.settle();
        assert_eq!(components(&h).iter().filter(|c| c.as_str() == name).count(), 2, "{:?}", components(&h));
        assert_eq!(*opens.lock().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&parts);
    }

    /// A window that could not open (a Linux system without WebKitGTK) leaves the user on the
    /// site in the system's browser, with the status bar saying how to insert.
    #[test]
    fn a_window_that_cannot_open_falls_back_to_the_browser() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.services.mcmaster = Some(Arc::new(|events: Sender<Event>| {
            events.send(Event::NoWindow).unwrap();
            Ok(())
        }));
        install(&mut h.app);
        h.app.start(COMMAND);
        h.frames(3);
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("new tab"), "{status}");
        // A host that refuses at once does the same.
        h.app.services.mcmaster = Some(Arc::new(|_: Sender<Event>| Err("no window".into())));
        install(&mut h.app);
        h.app.start(COMMAND);
        assert!(h.app.mcmaster.open_site);
    }

    /// The browser build has no window: the site opens in a new tab, the status bar says how to
    /// insert, and a script's call is refused.
    #[test]
    fn without_a_window_the_site_opens_in_a_tab() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.start(COMMAND);
        assert!(h.app.mcmaster.open_site);
        h.frames(2);
        assert!(!h.app.mcmaster.open_site, "opened once");
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("mcmaster.com"), "{status}");
        assert!(h.app.run(COMMAND, json!({})).is_err());
    }
}
