//! Copy Design with Links: the window that picks and renames what `file.copy_with_links` copies.
//!
//! Opened from the File menu, it lists the saved design, every file it links all the way down and
//! the designs beside them whose drawings draw one (`file.copy_with_links.list`), each keeping its
//! own file name. A file in the design's folder or below it starts ticked; one outside it (a library
//! part) starts unticked, and an unticked file stays where it is: the copies keep linking it there.
//! Rename a file in its row, find and replace over every ticked name at once, or put a prefix or
//! suffix on each; choose the folder, then Copy runs `file.copy_with_links` with what is ticked. A script, the
//! control channel or MCP calls the command with its own picks and never meets this window.
//!
//! Listing reads every design it finds and copying writes every file picked, so both run beside the
//! window ([`Job`]) and the window says what it is doing until the reply comes.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};

use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, ui_kit};

const LIST: &str = "file.copy_with_links.list";
const COPY: &str = "file.copy_with_links";

/// One file of the list, as its row edits it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: String,
    /// `design`, `drawing` or `file`.
    pub kind: String,
    /// Why it can't be copied; it is then left where it is, unticked.
    pub problem: Option<String>,
    pub copy: bool,
    /// The copy's file name.
    pub name: String,
}

/// The window's state while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CopyLinks {
    /// The design copied.
    pub design: String,
    pub rows: Vec<Row>,
    /// Design files the list couldn't read while looking for drawings: it may be missing some.
    pub skipped: Vec<String>,
    pub find: String,
    pub replace: String,
    /// Put in front of every ticked name.
    pub prefix: String,
    /// Put after every ticked name, before its extension.
    pub suffix: String,
    /// The folder the copies go in.
    pub folder: String,
    pub error: Option<String>,
    /// The list is being made beside the window.
    pub listing: bool,
    /// The copies are being written beside the window.
    pub copying: bool,
}

/// A command running beside the window for it: the list, or the copy.
pub struct Job {
    copying: bool,
    reply: Receiver<Result<Value, String>>,
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

fn folder_of(path: &str) -> String {
    Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Whether `path` is in `folder` or a folder below it.
fn inside(path: &str, folder: &str) -> bool {
    Path::new(path).parent().is_some_and(|p| p.starts_with(folder))
}

/// `name` with `prefix` in front and `suffix` before its extension (after the whole name when it
/// has none, or starts with its only dot).
fn affixed(name: &str, prefix: &str, suffix: &str) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    format!("{prefix}{stem}{suffix}{extension}")
}

impl CopyLinks {
    /// The window's rows from `file.copy_with_links.list`'s reply.
    pub fn from_list(listed: &Value) -> Option<Self> {
        let design = listed.get("design")?.as_str()?.to_string();
        let home = folder_of(&design);
        let rows = listed
            .get("items")?
            .as_array()?
            .iter()
            .filter_map(|item| {
                let path = item.get("path")?.as_str()?.to_string();
                let problem = item.get("problem").and_then(Value::as_str).map(str::to_string);
                Some(Row {
                    name: file_name(&path),
                    kind: item.get("kind").and_then(Value::as_str).unwrap_or("design").to_string(),
                    // Outside the design's folder is a library's: left linked where it is.
                    copy: problem.is_none() && (path == design || inside(&path, &home)),
                    problem,
                    path,
                })
            })
            .collect();
        let skipped = listed
            .get("skipped")
            .and_then(Value::as_array)
            .map(|s| s.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        Some(Self { design, rows, skipped, ..Self::default() })
    }

    /// Find and replace over the names of the ticked files; how many changed.
    pub fn replace_all(&mut self) -> usize {
        if self.find.is_empty() {
            return 0;
        }
        let mut changed = 0;
        for row in self.rows.iter_mut().filter(|r| r.copy) {
            let renamed = row.name.replace(&self.find, &self.replace);
            if renamed != row.name {
                row.name = renamed;
                changed += 1;
            }
        }
        changed
    }

    /// The prefix and suffix put on the names of the ticked files, then cleared so a second click
    /// adds nothing; how many changed.
    pub fn add_prefix_suffix(&mut self) -> usize {
        if self.prefix.is_empty() && self.suffix.is_empty() {
            return 0;
        }
        let (prefix, suffix) = (std::mem::take(&mut self.prefix), std::mem::take(&mut self.suffix));
        let mut changed = 0;
        for row in self.rows.iter_mut().filter(|r| r.copy) {
            row.name = affixed(&row.name, &prefix, &suffix);
            changed += 1;
        }
        changed
    }

    /// How many files are left where they are, the copies linking them there.
    pub fn staying(&self) -> usize {
        self.rows.iter().filter(|r| !r.copy).count()
    }

    /// `file.copy_with_links`'s parameters for what is ticked.
    pub fn params(&self) -> Value {
        let copy: Vec<Value> = self.rows.iter().filter(|r| r.copy).map(|r| json!({"path": r.path, "name": r.name.trim()})).collect();
        json!({"path": self.design, "folder": self.folder, "copy": copy})
    }
}

/// Run `command` beside the window on a session of its own: both commands work from files only.
/// `None` without threads (the web, where they refuse anyway).
fn beside(command: &'static str, params: Value) -> Option<Receiver<Result<Value, String>>> {
    crate::control_job::spawn(None, Default::default(), move || {
        let mut session = solidcraft_engine::Session::default();
        session.execute(command, &params).map_err(|e| e.to_string())
    })
}

/// Open the window for the open design, or say why it can't open. A design with no file, or with
/// changes not saved, is refused at once with the command's own words; a saved one is listed
/// beside the window.
pub fn open(app: &mut SolveApp) {
    let saved = app.session.path.clone().filter(|_| !app.session.is_dirty());
    let Some(design) = saved else {
        if let Err(e) = app.run(LIST, json!({})) {
            app.set_status(e, true);
        }
        return;
    };
    match beside(LIST, json!({"path": design})) {
        Some(reply) => {
            app.copy_links_job = Some(Job { copying: false, reply });
            app.copy_links = Some(CopyLinks { design, listing: true, ..CopyLinks::default() });
        }
        None => {
            let reply = app.run(LIST, json!({"path": design}));
            listed(app, reply);
        }
    }
}

/// The list's reply: the window's rows, or why there are none.
fn listed(app: &mut SolveApp, reply: Result<Value, String>) {
    match reply.map(|v| CopyLinks::from_list(&v)) {
        Ok(Some(window)) => app.copy_links = Some(window),
        Ok(None) => {
            app.copy_links = None;
            app.set_status(solidcraft_ui_text::tr("copy_links.unreadable").to_string(), true);
        }
        Err(e) => {
            app.copy_links = None;
            app.set_status(e, true);
        }
    }
}

/// The copy's reply: say where the copies went and close, or show why not. A copy that finishes
/// after its window was closed still says so in the status line.
fn copied(app: &mut SolveApp, reply: Result<Value, String>) {
    let folder = app.copy_links.as_ref().map(|w| w.folder.clone()).unwrap_or_default();
    match reply {
        Ok(made) => {
            let count = made.get("copied").and_then(Value::as_array).map_or(0, Vec::len).to_string();
            let design = made.get("design").and_then(Value::as_str).unwrap_or_default();
            let folder = if folder.is_empty() { folder_of(design) } else { folder };
            // Each copied design opens with the views its original has, its drawing's sheets too.
            for pair in made.get("copied").and_then(Value::as_array).into_iter().flatten() {
                let (Some(from), Some(to)) = (pair.get("from").and_then(Value::as_str), pair.get("to").and_then(Value::as_str)) else { continue };
                if solidcraft_engine::io::is_design_path(to) {
                    crate::documents::remember_views_of_copy(app, from, to);
                }
            }
            app.set_status(solidcraft_ui_text::format("copy_links.done", &[("count", &count), ("folder", &folder)]), false);
            app.copy_links = None;
        }
        Err(e) => match app.copy_links.as_mut() {
            Some(window) => {
                window.copying = false;
                window.error = Some(e);
            }
            None => app.set_status(e, true),
        },
    }
}

/// The reply of the job running beside the window, once it has come.
fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(job) = app.copy_links_job.as_ref() else { return };
    let reply = match job.reply.try_recv() {
        Ok(reply) => reply,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => Err(solidcraft_ui_text::tr("copy_links.unreadable").to_string()),
    };
    let copying = job.copying;
    app.copy_links_job = None;
    if copying {
        copied(app, reply);
    } else if app.copy_links.is_some() {
        listed(app, reply);
    }
}

/// Copy what is ticked, beside the window.
fn start_copy(app: &mut SolveApp, mut window: CopyLinks) {
    let params = window.params();
    match beside(COPY, params.clone()) {
        Some(reply) => {
            window.copying = true;
            window.error = None;
            app.copy_links_job = Some(Job { copying: true, reply });
            app.copy_links = Some(window);
        }
        None => {
            app.copy_links = Some(window);
            let reply = app.run(COPY, params);
            copied(app, reply);
        }
    }
}

/// Esc while the window is open closes it and does nothing else: the sketch's own Esc (cancel the
/// tool, finish the sketch) waits. Called before the shortcuts are read.
pub(crate) fn cancel_on_escape(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    if app.copy_links.is_none() || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    app.copy_links = None;
    ctx.input_mut(|i| i.raw.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Escape, .. })));
    app.esc_handled = true;
    true
}

/// Ask for the folder with the host's dialog.
fn choose_folder(app: &mut SolveApp) {
    let current = app.copy_links.as_ref().map(|w| if w.folder.is_empty() { folder_of(&w.design) } else { w.folder.clone() }).unwrap_or_default();
    app.pick_folder(&current, |app, path| {
        if let (Some(p), Some(window)) = (path, app.copy_links.as_mut()) {
            window.folder = p;
        }
    });
}

/// The window, while it is open. Copy writes the copies; Cancel, Esc or the close button writes
/// nothing (a copy already under way finishes, and says so in the status line).
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    poll(app, ctx);
    let Some(mut window) = app.copy_links.take() else { return };
    let t = solidcraft_theme::Tokens::get();
    let title = solidcraft_ui_text::tr("cmd.file_copy_with_links");
    let ok = solidcraft_ui_text::tr("copy_links.copy");
    let cancel = solidcraft_ui_text::tr("ui.cancel");
    let width = (t.form_card_width * 3.0).min((ctx.content_rect().width() - t.space_24 * 2.0).max(t.form_card_width));
    let mut pick_folder = false;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_copy_links"), "copy", title)
        .actions(ok, cancel, None)
        .cards(width / t.form_card_width)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, true, |ui| {
            if window.listing {
                ui_kit::text(ui, solidcraft_ui_text::tr("copy_links.listing"), ui_kit::Text::Note("copy_links.listing"));
                return;
            }
            ui_kit::text(ui, solidcraft_ui_text::tr("copy_links.intro"), ui_kit::Text::Note("copy_links.intro"));
            ui.add_space(t.space_6);
            ui_kit::text_row(ui, solidcraft_ui_text::tr("copy_links.find"), &mut window.find, "");
            ui_kit::text_row(ui, solidcraft_ui_text::tr("copy_links.replace_with"), &mut window.replace, "");
            if ui_kit::button(ui, solidcraft_ui_text::tr("copy_links.replace_all"), ui_kit::Button::Normal).clicked() {
                window.replace_all();
            }
            ui_kit::text_row(ui, solidcraft_ui_text::tr("copy_links.prefix"), &mut window.prefix, "");
            ui_kit::text_row(ui, solidcraft_ui_text::tr("copy_links.suffix"), &mut window.suffix, "");
            if ui_kit::button(ui, solidcraft_ui_text::tr("copy_links.add_to_names"), ui_kit::Button::Normal).clicked() {
                window.add_prefix_suffix();
            }
            ui.add_space(t.space_6);
            rows(ui, &mut window);
            let staying = window.staying();
            if staying > 0 {
                let note = solidcraft_ui_text::format("copy_links.staying", &[("count", &staying.to_string())]);
                ui_kit::text(ui, &note, ui_kit::Text::Note("copy_links.staying"));
            }
            if !window.skipped.is_empty() {
                let files: Vec<String> = window.skipped.iter().map(|p| file_name(p)).collect();
                let warning = solidcraft_ui_text::format("copy_links.skipped", &[("files", &files.join(", "))]);
                ui_kit::text(ui, &warning, ui_kit::Text::Error("copy_links_skipped"));
            }
            ui.add_space(t.space_6);
            ui.horizontal(|ui| {
                ui_kit::text(ui, solidcraft_ui_text::tr("copy_links.folder"), ui_kit::Text::Inline);
                if !window.folder.is_empty() {
                    ui_kit::text(ui, &window.folder, ui_kit::Text::Report("folder", false));
                }
                if ui_kit::button(ui, solidcraft_ui_text::tr("copy_links.choose_folder"), ui_kit::Button::Normal).clicked() {
                    pick_folder = true;
                }
            });
            if window.copying {
                ui_kit::text(ui, solidcraft_ui_text::tr("copy_links.copying"), ui_kit::Text::Note("copy_links.copying"));
            }
            if let Some(error) = &window.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("copy_links_error"));
            }
        });
    match action {
        // Copy waits for the list, and for a copy already under way.
        ui_kit::Action::Ok if window.listing || window.copying => app.copy_links = Some(window),
        ui_kit::Action::Ok => {
            if window.folder.trim().is_empty() {
                window.error = Some(solidcraft_ui_text::tr("copy_links.no_folder").to_string());
                app.copy_links = Some(window);
                return;
            }
            start_copy(app, window);
        }
        ui_kit::Action::None if !closed => {
            app.copy_links = Some(window);
            if pick_folder {
                choose_folder(app);
            }
        }
        // Esc closes this window only.
        _ => {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
    }
}

/// The list: a tick, the file, where it is, what it is, and the copy's name.
fn rows(ui: &mut egui::Ui, window: &mut CopyLinks) {
    let t = solidcraft_theme::Tokens::get();
    let columns = [
        ui_kit::Column::new("", 0.25).icon_only(),
        ui_kit::Column::new(solidcraft_ui_text::tr("copy_links.file"), 1.6).flex(),
        ui_kit::Column::new(solidcraft_ui_text::tr("copy_links.kind"), 0.7),
        ui_kit::Column::new(solidcraft_ui_text::tr("copy_links.new_name"), 1.8).flex(),
        ui_kit::Column::new(solidcraft_ui_text::tr("copy_links.location"), 1.0).flex(),
    ];
    let design = window.design.clone();
    egui::ScrollArea::vertical().max_height(t.form_card_width * 1.2).show(ui, |ui| {
        ui_kit::table_custom(ui, "copy_links_rows", &columns, "", |ui, table| {
            table.headers(ui, |_, _| false);
            for row in &mut window.rows {
                let top = row.path == design;
                table.row(ui, &row.path.clone(), false, |cells| {
                    cells.cell(|ui| {
                        // The design itself is always copied; a file that can't be read stays.
                        ui.add_enabled_ui(!top && row.problem.is_none(), |ui| ui_kit::checkbox(ui, "", &mut row.copy));
                    });
                    cells.cell(|ui| ui_kit::text(ui, &file_name(&row.path), ui_kit::Text::Inline));
                    cells.cell(|ui| {
                        let kind = match row.kind.as_str() {
                            "drawing" => "copy_links.kind_drawing",
                            "file" => "copy_links.kind_file",
                            _ => "copy_links.kind_design",
                        };
                        ui_kit::text(ui, solidcraft_ui_text::tr(kind), ui_kit::Text::Cell)
                    });
                    cells.cell(|ui| match &row.problem {
                        Some(why) => ui_kit::text(ui, why, ui_kit::Text::Error("copy_links_problem")),
                        None if row.copy => {
                            ui_kit::text_field(ui, &mut row.name, "");
                            ui.label("")
                        }
                        None => ui_kit::text(ui, solidcraft_ui_text::tr("copy_links.left_in_place"), ui_kit::Text::Cell),
                    });
                    cells.cell(|ui| {
                        // The folder's own name: a library part's stands out from the design's.
                        // The whole path shows on hover.
                        let folder = folder_of(&row.path);
                        let name = Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.clone());
                        ui_kit::text(ui, &name, ui_kit::Text::Cell).backing_on_hover_text(folder)
                    });
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed() -> Value {
        json!({"design": "/w/skid.sc", "items": [
            {"path": "/w/skid.sc", "kind": "design", "used_by": []},
            {"path": "/w/plate.sc", "kind": "design", "used_by": ["/w/skid.sc"]},
            {"path": "/lib/bolt.sc", "kind": "design", "used_by": ["/w/skid.sc"]},
            {"path": "/w/plate drawing.sc", "kind": "drawing", "used_by": ["/w/plate.sc"]},
            {"path": "/w/gone.sc", "kind": "design", "used_by": ["/w/skid.sc"], "problem": "missing"},
        ]})
    }

    #[test]
    fn files_in_the_designs_folder_start_ticked_and_a_library_part_or_unreadable_one_unticked() {
        let w = CopyLinks::from_list(&listed()).unwrap();
        assert_eq!(w.design, "/w/skid.sc");
        assert_eq!(
            w.rows.iter().map(|r| (r.name.as_str(), r.copy)).collect::<Vec<_>>(),
            [("skid.sc", true), ("plate.sc", true), ("bolt.sc", false), ("plate drawing.sc", true), ("gone.sc", false)]
        );
        assert_eq!(w.staying(), 2, "the library's bolt and the unreadable file stay where they are");
        assert_eq!(w.rows[4].problem.as_deref(), Some("missing"));
        assert!(CopyLinks::from_list(&json!({})).is_none());
    }

    #[test]
    fn find_and_replace_renames_only_the_ticked_files_and_the_call_carries_them() {
        let mut w = CopyLinks::from_list(&listed()).unwrap();
        w.find = "plate".into();
        w.replace = "base".into();
        assert_eq!(w.replace_all(), 2);
        w.find = "skid".into();
        w.replace = "skid-2".into();
        assert_eq!(w.replace_all(), 1);
        w.folder = "/w2".into();
        assert_eq!(
            w.params(),
            json!({"path": "/w/skid.sc", "folder": "/w2", "copy": [
                {"path": "/w/skid.sc", "name": "skid-2.sc"},
                {"path": "/w/plate.sc", "name": "base.sc"},
                {"path": "/w/plate drawing.sc", "name": "base drawing.sc"},
            ]})
        );
        w.find.clear();
        assert_eq!(w.replace_all(), 0, "nothing to find changes nothing");
    }

    /// A prefix goes in front of every ticked name and a suffix before its extension; the boxes
    /// empty so a second click adds nothing, and a file left where it is keeps its name.
    #[test]
    fn a_prefix_and_suffix_go_on_every_ticked_name_before_its_extension() {
        let mut w = CopyLinks::from_list(&listed()).unwrap();
        w.prefix = "1772-".into();
        w.suffix = "_1".into();
        assert_eq!(w.add_prefix_suffix(), 3);
        assert_eq!(
            w.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["1772-skid_1.sc", "1772-plate_1.sc", "bolt.sc", "1772-plate drawing_1.sc", "gone.sc"]
        );
        assert!(w.prefix.is_empty() && w.suffix.is_empty());
        assert_eq!(w.add_prefix_suffix(), 0, "empty boxes add nothing");
        assert_eq!(affixed("README", "", "-2"), "README-2", "a name with no extension takes it at the end");
        assert_eq!(affixed(".hidden", "a", "b"), "a.hiddenb");
        assert_eq!(affixed("part.v2.sc", "", "_1"), "part.v2_1.sc", "only the last dot starts the extension");
    }

    /// A design in a subfolder of the design's folder is the job's, ticked; one in a folder beside
    /// it, or whose name only starts the same, is not.
    #[test]
    fn a_subfolder_is_inside_the_designs_folder_and_a_neighbour_is_not() {
        assert!(inside("/w/parts/plate.sc", "/w"));
        assert!(inside("/w/plate.sc", "/w"));
        assert!(!inside("/w-lib/bolt.sc", "/w"));
        assert!(!inside("/lib/bolt.sc", "/w"));
    }

    /// A copied design opens with its original's views, so the Sheet tab of the drawing it holds
    /// comes back with it; a copied file that isn't a design takes none.
    #[test]
    fn a_copied_design_keeps_the_sheet_tab_of_its_original() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_reopen_views = true;
        let memory = h.dir.join("view-memory");
        h.app.docs.view_memory = crate::view_memory::Store::Folder(memory.clone());
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 5})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let drawing = h.app.session.drawing("test").unwrap();
        let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
        h.app.run("drawing.close", json!({})).unwrap();
        let (from, to) = (h.dir.join("Bracket-0001.sc"), h.dir.join("Bracket-0002.sc"));
        h.app.run("file.save", json!({"path": from})).unwrap();
        h.app.run("tab.view.open", json!({"kind": "sheet", "subject": subject})).unwrap();
        let (from, to) = (from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
        let step = h.dir.join("bracket.step").to_string_lossy().into_owned();
        copied(
            &mut h.app,
            Ok(json!({"design": to, "copied": [{"from": from, "to": to}, {"from": step, "to": step.replace("bracket", "bracket-2")}]})),
        );
        crate::view_memory::wait_for_pending().unwrap();
        let views = solidcraft_views::ViewSet::from_json(&crate::view_memory::recall(&memory, &to).unwrap()).unwrap();
        let sheets: Vec<Option<String>> =
            views.views().iter().filter(|v| v.kind == solidcraft_views::ViewKind::Sheet).map(|v| v.subject.clone()).collect();
        assert_eq!(sheets, vec![Some(subject)]);
        assert!(crate::view_memory::recall(&memory, &step.replace("bracket", "bracket-2")).is_none());
    }

    /// Frames until the job beside the window has answered (a few seconds at most).
    fn settle(h: &mut crate::scenario::Harness) {
        for _ in 0..500 {
            h.frames(1);
            if h.app.copy_links_job.is_none() {
                h.frames(1);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the copy window's job never answered");
    }

    /// A saved skid of two parts in one folder and a bolt in another.
    fn skid(h: &mut crate::scenario::Harness, root: &Path) -> std::path::PathBuf {
        let (work, lib) = (root.join("Skid-100"), root.join("Library"));
        for dir in [&work, &lib] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let (plate, bolt, skid) = (work.join("Skid-100 Plate.sc"), lib.join("Bolt.sc"), work.join("Skid-100.sc"));
        for (path, height) in [(&plate, 5), (&bolt, 40)] {
            h.call("ui.documents", json!({"action": "new"}));
            h.app.run("solid.box", json!({"length": 10, "width": 20, "height": height, "corner": [0, 0, 0]})).unwrap();
            h.app.run("file.save", json!({"path": path})).unwrap();
        }
        h.call("ui.documents", json!({"action": "new"}));
        h.app.run("file.save", json!({"path": skid})).unwrap();
        for part in [&plate, &bolt] {
            h.app.run("component.insert_design", json!({"path": part})).unwrap();
        }
        h.app.run("file.save", json!({"path": skid})).unwrap();
        skid
    }

    /// The whole flow through the window: open it, the library's bolt starting unticked, find and replace
    /// over the names, and Copy writes the ticked files under their new names, the bolt left out.
    #[test]
    fn the_window_copies_the_ticked_files_under_the_names_found_and_replaced() {
        let root = std::env::temp_dir().join(format!("solidcraft-copy-links-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut h = crate::scenario::Harness::new();
        skid(&mut h, &root);
        let out = root.join("Skid-200");
        std::fs::create_dir_all(&out).unwrap();
        // Started from anywhere (the command search, `ui.start`), the command opens the window.
        h.app.start("file.copy_with_links");
        h.frames(2);
        assert!(h.app.copy_links.take().is_some(), "starting the command opens the window");
        h.app.copy_links_job = None;
        // File > Copy Design with Links… opens it too.
        h.call("ui.resize", json!({"width": 1600, "height": 1300}));
        h.frames(2);
        h.step(&json!({"click": {"handle": "appbar:file"}})).unwrap();
        h.step(&json!({"widget": "Copy Design with Links…"})).unwrap();
        settle(&mut h);
        let w = h.app.copy_links.as_mut().expect("the File menu's row opens the window");
        assert!(!w.listing, "the list came back from beside the window");
        assert_eq!(w.rows.len(), 3, "{:?}", w.rows);
        let bolt = w.rows.iter().find(|r| r.name == "Bolt.sc").unwrap();
        assert!(!bolt.copy, "the library's bolt, outside the design's folder, starts unticked");
        w.find = "Skid-100".into();
        w.replace = "Skid-200".into();
        w.folder = out.to_string_lossy().into_owned();
        h.step(&json!({"widget": "Replace All"})).unwrap();
        h.frames(2);
        let names: Vec<String> = h.app.copy_links.as_ref().unwrap().rows.iter().map(|r| r.name.clone()).collect();
        assert_eq!(names, ["Skid-200.sc", "Skid-200 Plate.sc", "Bolt.sc"]);
        h.step(&json!({"widget": "Copy"})).unwrap();
        settle(&mut h);
        assert!(h.app.copy_links.is_none(), "Copy closes the window: {:?}", h.app.copy_links.as_ref().and_then(|w| w.error.clone()));
        let mut made: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        made.sort();
        assert_eq!(made, ["Skid-200 Plate.sc", "Skid-200.sc"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
