//! Import Weld Points (the Welds folder's menu, or the command search): a small window for the file
//! `weld.import_points` reads. It asks for the file and what the file cannot say of itself, and shows
//! what became of every row, or why nothing was imported. It places nothing itself, and a program that
//! runs the command never opens it. Off the window thread a long file is built on a copy of the design,
//! which is taken only if the design is still the one it was built for; Cancel or Esc drops it. The
//! window belongs to the design it was opened on: on another design it waits, hidden.

use std::sync::mpsc;

use serde_json::{Value, json};
use solidcraft_engine::ComputedCommands;
use solidcraft_ui_text::tr_by_id;

use crate::{SolveApp, tr, ui_kit};

pub(crate) const COMMAND: &str = "weld.import_points";
/// The most lines the list holds; the rest are counted.
const LISTED: usize = 1000;

/// Where the points lie, as the command takes it, with the text for it.
static COORDINATES: [(&str, &str); 2] = [("top_face", "weld_import.on_top"), ("interface", "weld_import.between")];
/// What becomes of a row whose spot is there already.
static DUPLICATES: [(&str, &str); 3] =
    [("refuse", "weld_import.there_refuse"), ("skip", "weld_import.there_skip"), ("update", "weld_import.there_update")];
/// The lists of the reply, what needs a look first.
static LISTS: [(&str, &str); 5] = [
    ("failed", "weld_import.failed"),
    ("skipped", "weld_import.skipped"),
    ("missing", "weld_import.missing"),
    ("updated", "weld_import.updated"),
    ("imported", "weld_import.imported"),
];

/// The window's fields while it is open, and the list once the file is in.
#[derive(Default)]
pub(crate) struct ImportWeldPoints {
    path: Option<String>,
    /// 0 until one is chosen, then its place in [`COORDINATES`] from 1: a file does not say where its
    /// points lie, and the wrong answer can still find a face.
    coordinates: usize,
    duplicates: usize,
    system: String,
    group: String,
    partial: bool,
    error: Option<String>,
    /// The import being worked out beside the window.
    working: Option<mpsc::Receiver<Result<ComputedCommands, String>>>,
    done: Option<Done>,
    /// The design session (its `uid`) it was opened on.
    owner: u64,
}

/// What an import did, as the window lists it.
struct Done {
    summary: String,
    lines: Vec<Line>,
    /// Lines past [`LISTED`].
    more: usize,
}

struct Line {
    row: String,
    id: String,
    weld: String,
    what: &'static str,
    note: String,
}

impl Done {
    fn of(reply: &Value) -> Self {
        let list = |key: &str| reply.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let count = |key: &str| reply.get(key).and_then(Value::as_array).map_or(0, Vec::len);
        let summary = tr!(
            "weld_import.summary",
            imported = &count("imported").to_string(),
            updated = &count("updated").to_string(),
            skipped = &count("skipped").to_string(),
            failed = &count("failed").to_string(),
            missing = &count("missing").to_string()
        );
        let all = LISTS.iter().flat_map(|(key, what)| list(key).into_iter().map(move |item| Line::of(&item, what)));
        let lines: Vec<Line> = all.take(LISTED).collect();
        let total: usize = LISTS.iter().map(|(key, _)| count(key)).sum();
        Self { summary, more: total.saturating_sub(lines.len()), lines }
    }
}

impl Line {
    fn of(item: &Value, what: &'static str) -> Self {
        let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let reason = text("reason");
        let reason = crate::dialogs_weld::by_command(&reason, solidcraft_ui_text::locale()).unwrap_or_else(|| crate::i18n::tr_diagnostic(&reason));
        let note = match (item.get("moved").and_then(Value::as_f64), item.get("field").and_then(Value::as_str)) {
            (Some(by), _) => tr!("weld_import.moved", distance = &format!("{by:.2}")),
            (None, Some(field)) => format!("{field}: {reason}"),
            (None, None) => reason,
        };
        let row = item.get("row").and_then(Value::as_u64).map(|row| row.to_string()).unwrap_or_default();
        // (called as everywhere: by its label, where it has one)
        let weld = Some(text("label")).filter(|label| !label.is_empty()).unwrap_or_else(|| text("number"));
        Self { row, id: text("external_id"), weld, what, note }
    }
}

impl ImportWeldPoints {
    /// The command's parameters, once the file and where its points lie are chosen.
    fn params(&self) -> Option<Value> {
        let (coordinates, _) = COORDINATES.get(self.coordinates.checked_sub(1)?)?;
        let (duplicates, _) = DUPLICATES.get(self.duplicates)?;
        let typed = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        Some(json!({
            "path": self.path.as_ref()?,
            "coordinates": coordinates,
            "duplicates": duplicates,
            "system": typed(&self.system),
            "group": typed(&self.group),
            "partial": self.partial,
        }))
    }

    fn finish(&mut self, reply: Result<Value, String>) {
        match reply {
            Ok(reply) => self.done = Some(Done::of(&reply)),
            Err(why) => self.error = Some(crate::i18n::tr_diagnostic(&why)),
        }
    }
}

/// Open the window for the design shown. One that is still being filled in, or is working, stays.
pub(crate) fn open(app: &mut SolveApp) {
    if app.weld_import.as_ref().is_none_or(|window| window.done.is_some() || window.owner != app.session.uid) {
        app.weld_import = Some(ImportWeldPoints { owner: app.session.uid, ..ImportWeldPoints::default() });
    }
}

/// Whether `window` belongs to the design shown now.
fn shown(app: &SolveApp, window: &ImportWeldPoints) -> bool {
    !app.home.open && window.owner == app.session.uid
}

/// Esc closes the window before anything else takes the key, when it is shown and none of its lists
/// is open. True when it did.
pub(crate) fn cancel_on_escape(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let open = app.weld_import.as_ref().is_some_and(|window| shown(app, window));
    if !open || egui::Popup::is_any_open(ctx) || ui_kit::Menu::any_open(ctx) || !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return false;
    }
    app.weld_import = None;
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    true
}

/// Import the file: beside the window where the app computes there (each row is built once, so a
/// long file takes a while), else here.
#[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
fn begin(app: &mut SolveApp, ctx: &egui::Context, window: &mut ImportWeldPoints) {
    let Some(params) = window.params() else { return };
    window.error = None;
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let (scratch, ctx) = (app.session.scratch(), ctx.clone());
        let (tx, rx) = mpsc::channel();
        let work = move || {
            let _ = tx.send(scratch.compute_commands(&[(COMMAND.into(), params)], None).map_err(|e| e.to_string()));
            ctx.request_repaint();
        };
        match crate::worker::spawn_with_main_stack("weld-import", work) {
            Ok(()) => window.working = Some(rx),
            Err(e) => window.error = Some(e.to_string()),
        }
        return;
    }
    let reply = app.run(COMMAND, params);
    window.finish(reply);
}

/// Take the import worked out beside the window into the design, once it is ready and no file
/// operation holds the design.
fn poll(app: &mut SolveApp, window: &mut ImportWeldPoints) {
    let Some(working) = window.working.as_ref().filter(|_| !app.file_load_holds() && !app.file_picker_busy()) else { return };
    let result = match working.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return,
        Err(mpsc::TryRecvError::Disconnected) => Err(tr!("weld_import.ended").to_string()),
    };
    window.working = None;
    let reply = result.and_then(|prepared| {
        let replies = app.session.accept_commands(prepared).map_err(|e| e.to_string())?;
        app.big_operation = true;
        let mut reply = Value::Null;
        for (id, made) in replies {
            reply = app.command_completed(&id, Ok(made))?;
        }
        Ok(reply)
    });
    window.finish(reply);
}

pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut window) = app.weld_import.take() else { return };
    if !shown(app, &window) {
        app.weld_import = Some(window);
        return;
    }
    poll(app, &mut window);
    let listed = window.done.is_some();
    let ready = window.working.is_none() && window.params().is_some();
    let (ok, cancel) = if listed { ("", tr!("ui.close")) } else { (tr!("weld_import.run"), tr!("ui.cancel")) };
    let mut browse = false;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique(("sc_weld_import", window.owner)), "import", tr!("cmd.weld.import_points"))
        .actions(ok, cancel, None)
        .fields()
        .cards(if listed { 3.0 } else { 2.0 })
        .show(ctx, ready, |ui| {
            if let Some(done) = &window.done {
                list(ui, done);
            } else {
                browse = fields(ui, &mut window);
            }
        });
    if action == ui_kit::Action::Ok && ready {
        begin(app, ctx, &mut window);
    }
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    app.weld_import = Some(window);
    if browse {
        app.pick_file(tr!("weld_import.file_kind"), &["csv"], |app, path| {
            if let (Some(path), Some(window)) = (path, app.weld_import.as_mut()) {
                (window.path, window.error) = (Some(path), None);
            }
        });
    }
}

/// The fields, held while an import runs, and what is wrong. True when the file button was clicked.
fn fields(ui: &mut egui::Ui, window: &mut ImportWeldPoints) -> bool {
    let working = window.working.is_some();
    let browse = ui.add_enabled_ui(!working, |ui| {
        let file = window.path.as_deref().map_or_else(|| tr!("weld_import.choose_file").to_string(), file_name);
        let button = ui_kit::row(ui, tr!("ui.file"), |ui| ui_kit::button(ui, file, ui_kit::Button::Normal));
        crate::scenario::publish_handle("weld_import:file", button.rect.center());
        ui_kit::text(ui, tr!("weld_import.columns"), ui_kit::Text::Hint("weld_import_columns"));
        let mut points = vec![tr!("weld_import.choose")];
        points.extend(COORDINATES.iter().map(|(_, text)| tr_by_id(text)));
        ui_kit::choice_row(ui, tr!("weld_import.points"), "weld_import_points", &mut window.coordinates, &points);
        if window.coordinates == 2 {
            ui_kit::text(ui, tr!("weld_import.between_hint"), ui_kit::Text::Hint("weld_import_between"));
        }
        let there: Vec<&str> = DUPLICATES.iter().map(|(_, text)| tr_by_id(text)).collect();
        ui_kit::choice_row(ui, tr!("weld_import.there"), "weld_import_there", &mut window.duplicates, &there);
        ui_kit::text_row(ui, tr!("weld_import.system"), &mut window.system, tr!("weld_import.system_hint"));
        ui_kit::text_row(ui, tr!("weld_import.group"), &mut window.group, tr!("weld_import.group_hint"));
        ui_kit::checkbox(ui, tr!("weld_import.partial"), &mut window.partial);
        button.clicked()
    });
    if working {
        ui_kit::text(ui, tr!("weld_import.working"), ui_kit::Text::Hint("weld_import_working"));
    }
    if let Some(error) = &window.error {
        ui_kit::text(ui, error, ui_kit::Text::Error("weld_import_error"));
    }
    browse.inner
}

/// What became of every row, one line each.
fn list(ui: &mut egui::Ui, done: &Done) {
    ui_kit::text(ui, &done.summary, ui_kit::Text::Report("weld_import_summary", false));
    let columns = [
        ui_kit::Column::new(tr!("weld_import.row"), 1.0).flex(),
        ui_kit::Column::new(tr!("weld_import.id"), 2.0).flex(),
        ui_kit::Column::new(tr!("weld_import.weld"), 1.0).flex(),
        ui_kit::Column::new(tr!("weld_import.result"), 2.0).flex(),
        ui_kit::Column::new(tr!("weld_import.note"), 6.0).flex(),
    ];
    ui_kit::report_list(ui, "weld_import_rows", ui_kit::table_row_height() * 12.0, &columns, "", |ui, table| {
        for (i, line) in done.lines.iter().enumerate() {
            table.row_visible(ui, &i.to_string(), false, false, |row| {
                for text in [line.row.as_str(), line.id.as_str(), line.weld.as_str(), tr_by_id(line.what), line.note.as_str()] {
                    row.cell(|ui| ui_kit::text(ui, text, ui_kit::Text::Cell));
                }
            });
        }
    });
    if done.more > 0 {
        ui_kit::text(ui, &tr!("import_report.more", count = &done.more.to_string()), ui_kit::Text::Hint("weld_import_more"));
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().to_string())
}

#[cfg(test)]
#[path = "weld_import_tests.rs"]
mod tests;
