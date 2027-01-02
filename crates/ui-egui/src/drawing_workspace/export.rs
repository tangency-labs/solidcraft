//! The drawing's Export panel (Drawing Review › Output › Export). The file worker writes the sheet
//! shown, a PDF of every sheet, or separate SVG or PNG files for the sheets selected here. A PDF or
//! SVG has every line black, or each kind of line in its colour; the selected sheets get the same
//! choice as one file does.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Value, json};
use solidcraft_engine::doc::ids;
use solidcraft_engine::schema::drawing_export::LineColours;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::active_sheet;
use crate::ui_kit::{self, BackingTooltipExt, Button};

/// The formats offered, first the default: (label id, `format`, extension).
const FORMATS: [(&str, &str, &str); 4] = [
    ("ui.drawing_export.pdf", "pdf", "pdf"),
    ("ui.drawing_export.svg", "svg", "svg"),
    ("ui.drawing_export.png", "png", "png"),
    ("ui.drawing_export.dxf", "dxf", "dxf"),
];
pub(super) const DXF_FORMAT: usize = 3;

/// The panel's choices, kept while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExportForm {
    /// Index into [`FORMATS`].
    pub(crate) format: usize,
    /// A PDF of every sheet rather than the sheet shown.
    pub(crate) all_sheets: bool,
    /// A PDF or SVG with each kind of line in its colour (yours where you chose one), not all black.
    pub(crate) line_kinds: bool,
    /// A PDF whose text is glyph outlines, not real text.
    pub(crate) text_outlines: bool,
    /// The provenance stamp, when chosen; none uses the format's default.
    pub(crate) stamp: Option<bool>,
    /// Explicit SVG or PNG selection, or the sheet shown when absent.
    selected: Option<HashSet<u64>>,
}

impl ExportForm {
    /// Whether the export is stamped: the choice, or the format's default. Never for DXF.
    pub(crate) fn stamped(&self) -> bool {
        let (_, format, _) = FORMATS[self.format.min(FORMATS.len() - 1)];
        format != "dxf" && self.stamp.unwrap_or(format == "pdf")
    }
}

/// Whether the format's file shows the lines' colours: a PDF or SVG does; the panel's PNG is grey
/// and a DXF colours its lines by layer.
fn shows_line_colours(format: &str) -> bool {
    matches!(format, "pdf" | "svg")
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The `drawing.export` parameters for `form` on the sheet `sheet`, without the path.
fn params(form: &ExportForm, sheet: Option<u64>) -> Value {
    let (_, format, _) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let mut params = match (format, form.all_sheets, sheet) {
        // A PDF naming no sheet holds every sheet, in the drawing's order.
        ("pdf", true, _) | (_, _, None) => json!({"format": format}),
        (_, _, Some(sheet)) => json!({"format": format, "sheet": ids::encode(sheet)}),
    };
    if form.line_kinds && shows_line_colours(format) {
        params["lines"] = json!("kinds");
    }
    if format == "pdf" && form.text_outlines {
        params["text"] = json!("outlines");
    }
    // Leave the format's own default to the command unless the user chose one.
    if format != "dxf" && form.stamp.is_some() {
        params["stamp"] = json!(form.stamped());
    }
    params
}

/// `params` for `drawing.export` with the line colours you chose, when the file draws each kind of
/// line in its colour and you chose any: yours, and SolidCraft's for the rest. A black file has none.
pub(crate) fn add_line_colours(app: &SolveApp, params: &mut Value) {
    let chosen = crate::drawing_sheet_page::chosen_line_colours(&app.preferences);
    if params["lines"] == "kinds" && chosen != LineColours::default() {
        params["line_colours"] = json!(chosen);
    }
}

/// The name an export starts from. A saved design with one drawing gives its file's name, so a
/// design saved as a copy of another offers its own name, not the drawing name it was copied with.
/// Otherwise the drawing's name, or the design's when the drawing has none.
fn export_name(app: &SolveApp, drawing: Option<&solidcraft_engine::doc::drawing::Drawing>) -> String {
    let file = app.session.path.as_deref().and_then(|path| Path::new(path).file_stem()).map(|stem| stem.to_string_lossy().into_owned());
    match file.filter(|stem| !stem.is_empty() && app.session.doc.drawings.len() == 1) {
        Some(stem) => stem,
        None => drawing.map(|d| d.name.clone()).filter(|name| !name.is_empty()).unwrap_or_else(|| app.session.doc.name.clone()),
    }
}

/// The choices the panel opens with: what was last exported in this session, on any sheet, or the
/// defaults. The sheets chosen for SVG or PNG belong to one drawing, so they start again.
pub(super) fn opening_form(app: &SolveApp) -> ExportForm {
    app.drawing_workspace.export_last.clone().map(|last| ExportForm { selected: None, ..last }).unwrap_or_default()
}

/// The file name offered: the design's ([`export_name`]), and the sheet's when only one sheet is written.
fn file_name(app: &SolveApp, form: &ExportForm, sheet: Option<u64>) -> String {
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let drawing = app.session.drawing("drawing.inspect").ok();
    let name = export_name(app, drawing.map(|d| d.as_ref()));
    let one = !(FORMATS[form.format.min(FORMATS.len() - 1)].1 == "pdf" && form.all_sheets);
    let sheet_name = drawing.zip(sheet).and_then(|(d, id)| d.sheets.iter().find(|s| s.id == id).map(|s| s.name.clone()));
    match sheet_name {
        Some(sheet) if one && drawing.is_some_and(|d| d.sheets.len() > 1) => {
            format!("{name} - {sheet}.{extension}")
        }
        _ => format!("{name}.{extension}"),
    }
}

/// How many different objects `objects` holds: the one counting rule for what lies outside a sheet.
/// A view listed twice (outside its drawing space, and its centre marks off the paper) is one object.
pub(crate) fn distinct<T: std::hash::Hash + Eq>(objects: impl Iterator<Item = T>) -> usize {
    objects.collect::<std::collections::HashSet<_>>().len()
}

/// How many objects `outside` names, each once ([`distinct`]): the `outside_sheet` of a
/// `drawing.export` or `drawing.print` reply. None for a reply without the list, as another export's.
pub(crate) fn outside_count(outside: &Value) -> usize {
    distinct(outside.as_array().into_iter().flatten().map(|finding| finding["object"].to_string()))
}

/// Whether `reply`, a `drawing.export` or `drawing.print` reply, lists a title block or parts list
/// with the mass, material or quantity of a configuration its sheet doesn't show
/// (`other_configuration`). Not for a reply without the list, as another export's.
pub(crate) fn shows_other_configuration(reply: &Value) -> bool {
    reply["other_configuration"].as_array().is_some_and(|found| !found.is_empty())
}

/// `text` of `status`: a sentence after what `status` says. A status can end in the reason of a refused
/// command or of the system, which often has no full stop. It gets the one `text` ends with, so that of
/// its language. Blanks and line ends after the reason are dropped.
pub(crate) fn said_after(status: &str, text: impl Fn(&str) -> String) -> String {
    const ENDS: [char; 8] = ['.', '!', '?', '…', '。', '！', '？', '؟'];
    let status = status.trim_end();
    let said = text(status);
    match said.chars().next_back() {
        Some(stop) if ENDS.contains(&stop) && !status.ends_with(ENDS) => text(&format!("{status}{stop}")),
        _ => said,
    }
}

/// `status` and after it ([`said_after`]), when `other`, that a title block or parts list isn't of the
/// configuration its sheet shows.
pub(crate) fn with_other_configuration(status: String, other: bool) -> String {
    if other { said_after(&status, |status| tr!("drawing_export.status_other_configuration", status = status)) } else { status }
}

/// The status once an export is written to `path`, with `reply` what the command answered: where it
/// is, how many objects lie outside the sheet when any do, and whether a title block or parts list
/// isn't of the configuration its sheet shows. The file is written either way.
pub(crate) fn saved_status(path: &str, reply: &Value) -> String {
    let other = shows_other_configuration(reply);
    let status = match outside_count(&reply["outside_sheet"]) {
        0 if other => return tr!("ui.drawing_export.saved_other_configuration", path = path),
        0 => return tr!("ui.saved_to", path = path),
        1 => tr!("ui.drawing_export.saved_outside_one", path = path),
        count => tr!("ui.drawing_export.saved_outside_other", path = path, count = &count.to_string()),
    };
    with_other_configuration(status, other)
}

/// Ask where to write it, then write it in the background.
pub(crate) fn export(app: &mut SolveApp, form: ExportForm) {
    let sheet = active_sheet(app);
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let name = file_name(app, &form, sheet);
    let mut params = params(&form, sheet);
    add_line_colours(app, &mut params);
    app.pick_save(&name, &[extension], move |app, path| {
        let Some(path) = path else { return };
        let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ExportSheet);
        request.options = params.as_object().cloned().unwrap_or_default();
        request.options.insert("path".into(), json!(path));
        if let Err(error) = crate::file_load::begin_request(app, request) {
            app.set_status(error, true);
        }
    });
}

/// A readable, bounded part of a filename. The sheet number makes the names distinct even when
/// two names become the same on a case-insensitive filesystem or after replacing characters.
fn batch_name_part(name: &str) -> String {
    let mut part = String::new();
    for ch in name.chars() {
        let ch = if ch.is_control() || "<>:\"/\\|?*".contains(ch) { '_' } else { ch };
        if part.len() + ch.len_utf8() > 72 {
            break;
        }
        part.push(ch);
    }
    part.trim_matches(|ch: char| ch == '.' || ch.is_whitespace()).to_owned()
}

fn batch_file_name(drawing: &str, sheet: &str, number: usize, extension: &str) -> String {
    let mut name = format!("{number:02}");
    for part in [batch_name_part(drawing), batch_name_part(sheet)] {
        if !part.is_empty() {
            name.push_str(" - ");
            name.push_str(&part);
        }
    }
    name.push('.');
    name.push_str(extension);
    name
}

/// The selected sheets, one file each, with lines the line choices one file's export would take (lines and
/// line_colours, from [params] and [dd_line_colours]).
fn export_selected(
    app: &mut SolveApp,
    selected: &HashSet<u64>,
    format: &'static str,
    extension: &'static str,
    stamp: Option<bool>,
    lines: serde_json::Map<String, Value>,
) {
    let Ok(drawing) = app.session.drawing("drawing.export") else {
        return;
    };
    let (drawing_id, session) = (drawing.id, app.session.uid);
    let name = &export_name(app, Some(drawing.as_ref()));
    let files: Vec<_> = drawing
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, sheet)| selected.contains(&sheet.id))
        .map(|(index, sheet)| (sheet.id, batch_file_name(name, &sheet.name, index + 1, extension)))
        .collect();
    if files.is_empty() {
        return;
    }
    app.pick_folder("", move |app, folder| {
        let Some(folder) = folder else { return };
        if app.session.uid != session || !app.session.drawing("drawing.export").is_ok_and(|drawing| drawing.id == drawing_id) {
            app.set_status(tr!("drawing_export.batch_changed"), true);
            return;
        }
        let files = files.into_iter().map(|(id, name)| (id, Path::new(&folder).join(name).to_string_lossy().into_owned())).collect();
        let request = crate::file_load::Request::sheet_batch(&folder, drawing_id, format, files, stamp, lines);
        if let Err(error) = crate::file_load::begin_request(app, request) {
            app.set_status(error, true);
        } else if app.drawing_workspace.options == Some(super::Tool::Export) {
            super::close_panel(app);
        }
    });
}

fn sheet_choices(app: &SolveApp, ui: &mut egui::Ui, form: &mut ExportForm) -> bool {
    let options = [tr!("ui.drawing_export.this_sheet"), tr!("ui.drawing_export.selected_sheets")];
    let mut scope = usize::from(form.selected.is_some());
    let response = ui_kit::choice_row(ui, tr!("ui.drawing_export.sheets"), "drawing:export:sheets", &mut scope, &options);
    crate::scenario::publish_handle("drawing:export:sheets", response.rect.center());
    if scope == 0 {
        form.selected = None;
        return true;
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect") else {
        return false;
    };
    let selected = form.selected.get_or_insert_with(|| active_sheet(app).into_iter().collect());
    // Only the checkboxes scroll, so the footer stays within view on a long drawing.
    let tokens = Tokens::get();
    let font = egui::FontId::proportional(tokens.font_label);
    let row_height = ui.spacing().interact_size.y.max(tokens.space_14).max(ui.fonts_mut(|fonts| fonts.row_height(&font)));
    egui::ScrollArea::vertical().id_salt("drawing:export:sheet-list").max_height(5.0 * tokens.space_24).show_rows(
        ui,
        row_height,
        drawing.sheets.len(),
        |ui, rows| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for index in rows {
                let sheet = &drawing.sheets[index];
                let label = format!("{:02} - {}", index + 1, crate::i18n::tr_sheet_name(&sheet.name));
                let mut checked = selected.contains(&sheet.id);
                let available = ui.available_width();
                let response = ui.push_id(sheet.id, |ui| ui_kit::checkbox(ui, &label, &mut checked)).inner;
                if ui.is_rect_visible(response.rect) {
                    crate::scenario::publish_handle(&format!("drawing:export:sheet:{}", ids::encode(sheet.id)), response.rect.center());
                }
                if response.changed() {
                    if checked {
                        selected.insert(sheet.id);
                    } else {
                        selected.remove(&sheet.id);
                    }
                }
                if response.rect.width() >= available {
                    response.backing_on_hover_text(label);
                }
            }
        },
    );
    let note = "ui.drawing_export.selected_note";
    ui_kit::text(ui, tr!("ui.drawing_export.selected_note"), ui_kit::Text::Note(note));
    drawing.sheets.iter().any(|sheet| selected.contains(&sheet.id))
}

/// The panel: its rows, then Cancel and Export. True when it closes.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let mut form = app.drawing_workspace.export.take().unwrap_or_else(|| opening_form(app));
    let sheets = app.session.drawing("drawing.inspect").map(|d| d.sheets.len()).unwrap_or_default();
    let has_folder = !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some();
    let (cancel, go, batch) = super::inset(ui, |ui| {
        let labels = FORMATS.map(|(label, _, _)| tr(label));
        let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.format"), "drawing:export:format", &mut form.format, &labels);
        crate::scenario::publish_handle("drawing:export:format", r.rect.center());
        let format = FORMATS[form.format.min(FORMATS.len() - 1)].1;
        let batch = has_folder && sheets > 1 && matches!(format, "svg" | "png");
        let mut enabled = true;
        if format == "pdf" {
            let mut pages = usize::from(form.all_sheets);
            let options = [tr!("ui.drawing_export.this_sheet"), tr!("ui.drawing_export.all_sheets")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.sheets"), "drawing:export:sheets", &mut pages, &options);
            crate::scenario::publish_handle("drawing:export:sheets", r.rect.center());
            form.all_sheets = pages == 1;
            let mut text = usize::from(form.text_outlines);
            let options = [tr!("ui.drawing_export.text_real"), tr!("ui.drawing_export.text_outlines")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.text"), "drawing:export:text", &mut text, &options);
            crate::scenario::publish_handle("drawing:export:text", r.rect.center());
            form.text_outlines = text == 1;
            let note = if form.all_sheets && sheets > 1 { "ui.drawing_export.pdf_pages" } else { "ui.drawing_export.pdf_note" };
            ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
        } else {
            if batch {
                enabled = sheet_choices(app, ui, &mut form);
            }
            if !batch || form.selected.is_none() {
                let note = if format == "dxf" { "ui.drawing_export.dxf_note" } else { "ui.drawing_export.one_sheet" };
                ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
            }
        }
        if shows_line_colours(FORMATS[form.format.min(FORMATS.len() - 1)].1) {
            let mut lines = usize::from(form.line_kinds);
            let options = [tr!("ui.drawing_export.lines_black"), tr!("ui.drawing_export.lines_kinds")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.lines"), "drawing:export:lines", &mut lines, &options);
            crate::scenario::publish_handle("drawing:export:lines", r.rect.center());
            form.line_kinds = lines == 1;
        }
        if FORMATS[form.format.min(FORMATS.len() - 1)].1 != "dxf" {
            let shown = usize::from(form.stamped());
            let mut stamp = shown;
            let options = [tr!("ui.drawing_export.stamp_off"), tr!("ui.drawing_export.stamp_on")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.stamp"), "drawing:export:stamp", &mut stamp, &options);
            crate::scenario::publish_handle("drawing:export:stamp", r.rect.center());
            if stamp != shown {
                form.stamp = Some(stamp == 1);
            }
            ui_kit::text(ui, tr!("ui.drawing_export.stamp_note"), ui_kit::Text::Note("ui.drawing_export.stamp_note"));
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let go = ui_kit::button(ui, tr!("ui.drawing_export.export"), ui_kit::Button::Enabled(enabled));
                crate::scenario::publish_handle("drawing:export:go", go.rect.center());
                let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal);
                crate::scenario::publish_handle("drawing:export:cancel", cancel.rect.center());
                (cancel.clicked(), go.clicked(), batch)
            })
            .inner
        })
        .inner
    });
    if go {
        if let Some(selected) = form.selected.as_ref().filter(|_| batch) {
            let (_, format, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
            // The same line choices as one file: the rule is params and dd_line_colours, not a copy.
            let mut one = params(&form, None);
            add_line_colours(app, &mut one);
            let lines = one
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(key, _)| matches!(key.as_str(), "lines" | "line_colours"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            export_selected(app, selected, format, extension, form.stamp, lines);
            app.drawing_workspace.export_last = Some(form.clone());
            // Keep the choice while the folder picker is open. Cancel returns to it.
            app.drawing_workspace.export = Some(form);
            return false;
        } else {
            app.drawing_workspace.export_last = Some(form.clone());
            export(app, form);
        }
    } else if !cancel {
        app.drawing_workspace.export = Some(form);
    }
    cancel || go
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// Commands that make the block of #43638: of aluminium, 40 mm high in `Thick`, which is active, and
    /// 8 mm in `Thin`.
    pub(crate) fn thick_and_thin() -> Vec<(&'static str, Value)> {
        vec![
            ("parameters.add", json!({"name": "h", "expression": "40 mm"})),
            ("solid.box", json!({"length": 120, "width": 80, "height": "h", "body_name": "Block"})),
            ("material.assign", json!({"bodies": ["Block"], "material": "Aluminum"})),
            ("config.column", json!({"param": "h"})),
            ("config.row", json!({"name": "Thick", "values": {"h": "40 mm"}})),
            ("config.row", json!({"name": "Thin", "values": {"h": "8 mm"}})),
            ("config.activate", json!({"row": "Thick"})),
        ]
    }

    /// [`thick_and_thin`] in the window, with a drawing open whose one view shows `Thin`: its title
    /// block's mass is that of `Thick`, and `drawing.check` lists it.
    pub(crate) fn a_sheet_of_thin(h: &mut Harness) {
        h.app.home.open = false;
        for (command, params) in thick_and_thin() {
            h.app.run(command, params).unwrap();
        }
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);
        let sheet = ids::encode(h.app.session.drawing("test").unwrap().sheets[0].id);
        h.app.run("drawing.view.base", json!({"view": "front", "sheet": sheet, "scale": "1:2", "configuration": "Thin"})).unwrap();
        let checked = h.app.run("drawing.check", json!({})).unwrap();
        let other = checked["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "other_configuration");
        assert_eq!(other.count(), 1, "{checked}");
    }

    /// Puts a table of each of `kinds` off the paper of the sheet shown: how many objects
    /// `drawing.check` then lists as outside their sheet, each once.
    pub(crate) fn tables_put_off_the_paper(app: &mut SolveApp, kinds: &[&str]) -> usize {
        let sheet = app.session.drawing("test").unwrap().sheets[0].id;
        for kind in kinds {
            app.run("drawing.table.add", json!({"sheet": ids::encode(sheet), "kind": kind, "set": {"place": {"at": [-500, 100]}}})).unwrap();
        }
        let checked = app.run("drawing.check", json!({})).unwrap();
        let outside = checked["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "outside_sheet");
        let objects: std::collections::HashSet<String> = outside.map(|f| f["object"].to_string()).collect();
        assert_eq!(objects.len(), kinds.len(), "{checked}");
        objects.len()
    }

    fn wait_for_export(h: &mut Harness) {
        let began = std::time::Instant::now();
        loop {
            h.frames(1);
            if h.app.file_load.idle() && !h.app.file_picker_busy() {
                break;
            }
            assert!(began.elapsed().as_secs() < 30, "export did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn file_and_start_page_export_the_open_drawing() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);

        for (from_start, format, extension) in [(false, 0, "pdf"), (true, 1, "svg")] {
            if from_start {
                h.app.home.show(0);
            } else {
                h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
            }
            h.frames(3);
            let handle = if from_start {
                h.step(&json!({"click":{"handle":"home:export"}})).unwrap();
                h.frames(3);
                assert!(crate::scenario::rect_of("home:export:json").is_some());
                "home:export:drawing"
            } else {
                assert!(h.widget("Export").is_some());
                "menu:Export Drawing…"
            };
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            h.frames(3);
            assert!(!h.app.home.open);
            assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export));
            h.app.drawing_workspace.export = Some(ExportForm { format, ..Default::default() });
            h.frames(2);
            let path = h.dir.join(format!("sheet.{extension}"));
            let chosen = path.to_string_lossy().into_owned();
            h.app.services.pick_save = Some(Box::new(move |name, extensions| {
                assert!(name.ends_with(extension), "{name}");
                assert_eq!(extensions, &[extension]);
                Box::pin(std::future::ready(Some(chosen.clone())))
            }));
            h.step(&json!({"click":{"handle":"drawing:export:go"}})).unwrap();
            wait_for_export(&mut h);
            let bytes = std::fs::read(path).unwrap();
            if from_start {
                assert!(String::from_utf8_lossy(&bytes).contains("<svg"));
            } else {
                assert!(bytes.starts_with(b"%PDF-"));
            }
        }

        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:CAD & 2D"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Current View as DXF…"}})).unwrap();
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export));
        assert_eq!(params(h.app.drawing_workspace.export.as_ref().unwrap(), active_sheet(&h.app))["format"], "dxf");
    }

    /// Drawing Review › Output › Export opens its panel; PDF is the first format, and with All
    /// sheets the file is one PDF page per sheet. The file name offered is the drawing's.
    #[test]
    fn the_ribbons_export_writes_a_pdf_of_every_sheet() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.sheet.add", json!({})).unwrap();
        h.frames(4);
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.export"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export));
        h.app.drawing_workspace.export = Some(ExportForm { format: 0, all_sheets: true, ..Default::default() });
        h.frames(2);
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert!(name.ends_with(".pdf"), "{name}");
            assert_eq!(extensions, &["pdf"]);
            Box::pin(std::future::ready(Some(dir.join("drawing.pdf").to_string_lossy().into_owned())))
        }));
        h.step(&json!({"click":{"handle":"drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        let bytes = std::fs::read(h.dir.join("drawing.pdf")).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(bytes.starts_with(b"%PDF-") && text.contains("/Count 2"), "two pages");
        assert!(h.app.drawing_workspace.options.is_none(), "the panel closes");
        let path = h.dir.join("drawing.pdf").to_string_lossy().into_owned();
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(said, tr!("ui.saved_to", path = &path), "nothing off the sheet: the status as it was");
    }

    /// A design saved as a copy of another keeps the drawing name it was copied with: the export
    /// offers the design's own file name. The next export opens with the choices of the last.
    #[test]
    fn export_offers_the_designs_file_name_and_remembers_the_last_choices() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.sheet.add", json!({})).unwrap();
        h.app.run("drawing.set", json!({"name": "Bracket-0001"})).unwrap();
        h.app.session.path = Some(h.dir.join("Bracket-0002.sc").to_string_lossy().into_owned());
        h.frames(4);
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.export"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.drawing_workspace.export.clone().unwrap_or_default(), ExportForm::default(), "the first export opens with the defaults");
        h.app.drawing_workspace.export = Some(ExportForm { all_sheets: true, stamp: Some(false), ..Default::default() });
        h.frames(2);
        let offered = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, _| {
            *seen.lock().unwrap() = name.to_string();
            Box::pin(std::future::ready(Some(dir.join("out.pdf").to_string_lossy().into_owned())))
        }));
        h.step(&json!({"click":{"handle":"drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert_eq!(*offered.lock().unwrap(), "Bracket-0002.pdf", "the file's name, not the drawing's");

        h.step(&json!({"click":{"handle":"button:drawing.export"}})).unwrap();
        h.frames(4);
        let form = h.app.drawing_workspace.export.clone().unwrap();
        assert!(form.all_sheets && !form.stamped(), "opens with every sheet and no stamp, as last time: {form:?}");

        // An unsaved design, or one holding more than one drawing, offers the drawing's name.
        h.app.session.path = None;
        assert_eq!(file_name(&h.app, &form, active_sheet(&h.app)), "Bracket-0001.pdf");
    }

    /// With two tables off the paper the file is still written, and the status line says how many
    /// objects lie outside the sheet.
    #[test]
    fn an_export_says_how_many_objects_lie_outside_the_sheet() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);
        let count = tables_put_off_the_paper(&mut h.app, &["parts_list", "revision"]);
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.export"}})).unwrap();
        h.frames(4);
        let path = h.dir.join("outside.pdf").to_string_lossy().into_owned();
        let chosen = path.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        h.step(&json!({"click":{"handle":"drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"), "the file is still written");
        let key = if count == 1 { "ui.drawing_export.saved_outside_one" } else { "ui.drawing_export.saved_outside_other" };
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(said, solidcraft_ui_text::format(key, &[("path", &path), ("count", &count.to_string())]));
        assert!(said.contains(&path) && said.contains(&count.to_string()), "{said}");
    }

    /// The title block of a sheet that shows only `Thin` has the mass of `Thick`, the active
    /// configuration: the file is still written, and the status line says so (#43638).
    #[test]
    fn an_export_says_when_the_title_block_is_of_another_configuration() {
        let mut h = Harness::new();
        a_sheet_of_thin(&mut h);
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.export"}})).unwrap();
        h.frames(4);
        let path = h.dir.join("thin.pdf").to_string_lossy().into_owned();
        let chosen = path.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        h.step(&json!({"click":{"handle":"drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"), "the file is still written");
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(said, solidcraft_ui_text::format("ui.drawing_export.saved_other_configuration", &[("path", &path)]));
    }

    /// What lies outside the sheet is said first, then that a title block or parts list is of another
    /// configuration; a reply that lists neither has the status as it was.
    #[test]
    fn a_status_says_what_lies_outside_and_what_is_of_another_configuration() {
        let outside = |id: &str| json!({"kind": "outside_sheet", "sheet": "s", "object": {"kind": "view", "id": id}, "why": "off the paper"});
        let other =
            json!({"kind": "other_configuration", "sheet": "s", "object": {"kind": "title_block", "id": "s"}, "cell": "mass", "why": "its mass"});
        let text = |key: &str, args: &[(&str, &str)]| solidcraft_ui_text::format(key, args);
        let path = ("path", "sheet.pdf");
        let only = json!({"path": "sheet.pdf", "other_configuration": [other]});
        assert_eq!(saved_status("sheet.pdf", &only), text("ui.drawing_export.saved_other_configuration", &[path]));
        let one = json!({"path": "sheet.pdf", "outside_sheet": [outside("a")], "other_configuration": [other]});
        let status = text("ui.drawing_export.saved_outside_one", &[path]);
        assert_eq!(saved_status("sheet.pdf", &one), text("drawing_export.status_other_configuration", &[("status", &status)]));
        let two = json!({"path": "sheet.pdf", "outside_sheet": [outside("a"), outside("b")], "other_configuration": [other]});
        let status = text("ui.drawing_export.saved_outside_other", &[path, ("count", "2")]);
        assert_eq!(saved_status("sheet.pdf", &two), text("drawing_export.status_other_configuration", &[("status", &status)]));
        for neither in [json!({"path": "sheet.pdf"}), json!({"path": "sheet.pdf", "other_configuration": []})] {
            assert_eq!(saved_status("sheet.pdf", &neither), text("ui.saved_to", &[path]));
        }
    }

    /// An object listed twice is counted once, and a reply without the list counts none.
    #[test]
    fn objects_outside_the_sheet_are_counted_once_each() {
        let view = json!({"kind": "outside_sheet", "sheet": "s", "object": {"kind": "view", "id": "a"}, "why": "outside its drawing space"});
        let marks = json!({"kind": "outside_sheet", "sheet": "s", "object": {"kind": "view", "id": "a"}, "why": "its centre marks"});
        let dimension = json!({"kind": "outside_sheet", "sheet": "s", "object": {"kind": "dimension", "id": "b"}, "why": "off the paper"});
        let reply = json!({"path": "sheet.pdf", "outside_sheet": [view, marks, dimension]});
        assert_eq!(outside_count(&reply["outside_sheet"]), 2);
        assert_eq!(outside_count(&json!({"path": "view.dxf"})["outside_sheet"]), 0, "a reply without the list");
        assert_eq!(outside_count(&json!([])), 0);
    }

    /// The line colours you chose (Preferences › Design › Drawings) go to an export by kind of line,
    /// only the kinds you chose; none chosen, or a black file, leaves the parameters as they were (#18991).
    #[test]
    fn your_line_colours_go_into_the_export() {
        let mut h = Harness::new();
        let mut p = params(&ExportForm { format: 1, line_kinds: true, ..Default::default() }, Some(7));
        let before = p.clone();
        add_line_colours(&h.app, &mut p);
        assert_eq!(p, before, "none chosen");
        h.call("ui.prefs", json!({"drawing_dimension_text_colour": [0x12, 0x34, 0x56]}));
        let mut black = params(&ExportForm { format: 1, ..Default::default() }, Some(7));
        let unchanged = black.clone();
        add_line_colours(&h.app, &mut black);
        assert_eq!(black, unchanged, "a black file takes no colours");
        add_line_colours(&h.app, &mut p);
        assert_eq!(p["line_colours"], json!({"text": [0x12, 0x34, 0x56]}));
        let bad = h.call("ui.prefs", json!({"drawing_hidden_line_colour": [256, 0, 0]}));
        assert!(bad["error"].as_str().is_some_and(|e| e.contains("drawing_hidden_line_colour")), "{bad}");
    }

    /// The parameters each choice gives `drawing.export`.
    #[test]
    fn each_choice_names_its_sheets_and_format() {
        let sheet = Some(7);
        let id = ids::encode(7);
        assert_eq!(params(&ExportForm { all_sheets: true, ..Default::default() }, sheet), json!({"format": "pdf"}));
        assert_eq!(params(&ExportForm::default(), sheet), json!({"format": "pdf", "sheet": id}));
        assert_eq!(
            params(&ExportForm { format: 1, all_sheets: true, ..Default::default() }, sheet),
            json!({"format": "svg", "sheet": id}),
            "svg is one sheet"
        );
        assert_eq!(params(&ExportForm { format: 2, ..Default::default() }, sheet), json!({"format": "png", "sheet": id}));
        assert_eq!(
            params(&ExportForm { format: 3, all_sheets: true, ..Default::default() }, sheet),
            json!({"format": "dxf", "sheet": id}),
            "dxf is one sheet"
        );
        let outlines = ExportForm { all_sheets: true, text_outlines: true, ..Default::default() };
        assert_eq!(params(&outlines, sheet), json!({"format": "pdf", "text": "outlines"}), "the old outline text, asked for");
        assert_eq!(params(&ExportForm { format: 1, ..outlines }, sheet), json!({"format": "svg", "sheet": id}), "text is for pdf");
        // Lines by kind for the files that show the lines' colours; the PNG and DXF pass it over.
        // Not chosen, the command's own default draws every line black.
        let kinds = |format| params(&ExportForm { format, all_sheets: true, line_kinds: true, ..Default::default() }, sheet);
        assert_eq!(kinds(0), json!({"format": "pdf", "lines": "kinds"}));
        assert_eq!(kinds(1), json!({"format": "svg", "sheet": id, "lines": "kinds"}));
        assert_eq!((kinds(2), kinds(3)), (json!({"format": "png", "sheet": id}), json!({"format": "dxf", "sheet": id})));
        // Preserve the main panel's provenance defaults and explicit choices.
        assert!(ExportForm::default().stamped());
        assert!(!ExportForm { format: 1, ..Default::default() }.stamped());
        assert!(!ExportForm { format: 3, stamp: Some(true), ..Default::default() }.stamped());
        assert_eq!(params(&ExportForm { stamp: Some(false), ..Default::default() }, sheet), json!({"format": "pdf", "sheet": id, "stamp": false}));
        assert_eq!(
            params(&ExportForm { format: 1, stamp: Some(true), ..Default::default() }, sheet),
            json!({"format": "svg", "sheet": id, "stamp": true})
        );
        assert_eq!(params(&ExportForm { format: 3, stamp: Some(true), ..Default::default() }, sheet), json!({"format": "dxf", "sheet": id}));
    }

    #[test]
    fn selected_sheet_names_are_distinct_safe_components() {
        assert_eq!(batch_file_name("../part", "A/B", 1, "svg"), "01 - _part - A_B.svg");
        assert_eq!(batch_file_name("part", "A\\B", 2, "svg"), "02 - part - A_B.svg");
        assert_eq!(batch_file_name(" ... ", ".", 3, "png"), "03.png");
        let bounded = batch_file_name(&"é".repeat(100), &"構".repeat(100), 10, "png");
        assert!(bounded.len() < 180 && bounded.ends_with(".png"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn synthetic_drawing(h: &mut Harness, count: usize) -> Vec<u64> {
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({"name": "Synthetic drawing"})).unwrap();
        for index in 1..count {
            let size = if index == 1 { "a4" } else { "a5" };
            h.app.run("drawing.sheet.add", json!({"name": format!("Sheet {}", index + 1), "size": {"standard": size}})).unwrap();
        }
        h.frames(4);
        let ids: Vec<_> = h.app.session.drawing("test").unwrap().sheets.iter().map(|sheet| sheet.id).collect();
        crate::drawing_sheet_page::select_sheet(&mut h.app, ids[0]);
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        ids
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_selected_svg(h: &mut Harness) {
        for (handle, label) in
            [("button:drawing.export", ""), ("drawing:export:format", "SVG (vector)"), ("drawing:export:sheets", "Selected sheets")]
        {
            h.step(&json!({"click": {"handle": handle}})).unwrap();
            if !label.is_empty() {
                h.step(&json!({"widget": label})).unwrap();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn selected_exports_keep_the_provenance_choice_through_the_folder_picker() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        for (format, extension) in [(1, "svg"), (2, "png")] {
            for stamp in [false, true] {
                let mut h = Harness::new();
                let ids = synthetic_drawing(&mut h, 3);
                let selected = HashSet::from([ids[1], ids[2]]);
                h.app.session.execute("file.save_as", &json!({"path": h.dir.join("Synthetic.sc").to_string_lossy()})).unwrap();
                let output = h.dir.join("Selected stamps");
                std::fs::create_dir(&output).unwrap();
                let folder = output.clone();
                let picks = Arc::new(AtomicUsize::new(0));
                let picked = picks.clone();
                h.app.services.pick_folder = Some(Box::new(move |_| {
                    let result = (picked.fetch_add(1, Ordering::SeqCst) != 0).then(|| folder.to_string_lossy().into_owned());
                    Box::pin(std::future::ready(result))
                }));
                let calls = Arc::new(AtomicUsize::new(0));
                let seen = calls.clone();
                // Lines by kind go to each SVG as to one file; a PNG passes them over.
                let lines = if extension == "svg" { json!("kinds") } else { Value::Null };
                h.app.session.set_command_check(Some(Arc::new(move |id, params, _| {
                    if id == "drawing.export" {
                        if params["stamp"] != json!(stamp) {
                            return Err("the selected-sheet batch lost its provenance choice".into());
                        }
                        if params["lines"] != lines {
                            return Err("the selected-sheet batch lost its line choice".into());
                        }
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(())
                })));
                open_selected_svg(&mut h);
                let form = h.app.drawing_workspace.export.as_mut().unwrap();
                form.format = format;
                form.selected = Some(selected.clone());
                form.stamp = Some(stamp);
                form.line_kinds = true;
                h.frames(4);
                h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
                wait_for_export(&mut h);
                let form = h.app.drawing_workspace.export.as_ref().unwrap();
                assert_eq!((form.stamp, form.selected.as_ref()), (Some(stamp), Some(&selected)), "Cancel keeps both choices");
                assert_eq!(calls.load(Ordering::SeqCst), 0);
                assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);

                h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
                wait_for_export(&mut h);
                assert_eq!(picks.load(Ordering::SeqCst), 2);
                assert_eq!(calls.load(Ordering::SeqCst), 2, "each selected sheet receives the explicit choice");
                assert_eq!(std::fs::read_dir(&output).unwrap().count(), 2);
                for number in [2, 3] {
                    // Saved as Synthetic.sc with one drawing: the files take the design's name.
                    let path = output.join(batch_file_name("Synthetic", &format!("Sheet {number}"), number, extension));
                    let bytes = std::fs::read(path).unwrap();
                    if extension == "svg" {
                        assert_eq!(String::from_utf8(bytes).unwrap().contains("data-kind=\"provenance\""), stamp);
                    } else {
                        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
                    }
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_export_panel_writes_only_the_checked_sheets_to_the_chosen_folder() {
        let mut h = Harness::new();
        let ids = synthetic_drawing(&mut h, 12);
        let sources = [ids[1], ids[2]];
        let expected = sources.map(|sheet| h.app.run("drawing.export", json!({"sheet": super::ids::encode(sheet)})).unwrap()["svg"].clone());
        let output = h.dir.join("Selected exports");
        std::fs::create_dir(&output).unwrap();
        let folder = output.clone();
        h.app.services.pick_folder = Some(Box::new(move |_| Box::pin(std::future::ready(Some(folder.to_string_lossy().into_owned())))));
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("selected sheets should choose one folder")));
        h.app.ui.show_browser = true;
        h.call("ui.resize", json!({"width": 1024, "height": 640}));
        h.step(&json!({"click": {"handle": format!("drawing:sheets:sheet:{}", super::ids::encode(ids[0]))}})).unwrap();
        h.frames(4);
        assert_eq!(active_sheet(&h.app), Some(ids[0]));
        h.step(&json!({"click": {"handle": "tab:DRAWING REVIEW"}})).unwrap();
        open_selected_svg(&mut h);
        h.frames(12);
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(HashSet::from([ids[0]])));
        let check = |h: &mut Harness, id| {
            h.step(&json!({"click": {"handle": format!("drawing:export:sheet:{}", super::ids::encode(id))}})).unwrap();
            h.frames(4);
        };
        check(&mut h, ids[0]);
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(HashSet::new()));
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export), "an empty selection disables Export");
        check(&mut h, ids[1]);
        check(&mut h, ids[2]);
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(HashSet::from(sources)));
        let cancel = crate::scenario::handle_at("drawing:export:cancel").unwrap();
        let export = crate::scenario::handle_at("drawing:export:go").unwrap();
        assert!(h.ctx.content_rect().contains(cancel) && h.ctx.content_rect().contains(export));
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert_eq!(std::fs::read_dir(&output).unwrap().count(), 2);
        for (offset, expected) in expected.into_iter().enumerate() {
            let number = offset + 2;
            let path = output.join(format!("{number:02} - Synthetic drawing - Sheet {number}.svg"));
            assert_eq!(std::fs::read(path).unwrap(), expected.as_str().unwrap().as_bytes());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cancelling_the_folder_picker_writes_nothing() {
        let mut h = Harness::new();
        synthetic_drawing(&mut h, 2);
        h.app.services.pick_folder = Some(Box::new(|_| Box::pin(std::future::ready(None))));
        open_selected_svg(&mut h);
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export));
        assert!(h.app.drawing_workspace.export.as_ref().unwrap().selected.as_ref().is_some_and(|sheets| sheets.len() == 1));
        assert!(std::fs::read_dir(&h.dir).unwrap().all(|entry| { entry.unwrap().path().extension().is_none_or(|ext| ext != "svg") }));
    }
}
