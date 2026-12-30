//! The drawing's Export panel (Drawing Review › Output › Export). The file worker writes the sheet
//! shown, a PDF of every sheet or of the sheets selected here in the order put here, or separate SVG
//! or PNG files for the sheets selected. A PDF or SVG has every line black, or each kind of line in
//! its colour; the selected sheets get the same choice as one file does. A PNG takes each sheet's own
//! resolution unless another is typed for this export.
//!
//! Nothing chosen here is kept in the drawing: its sheets keep their order and their resolution.

use std::path::Path;

use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::{Drawing, MAX_DPI, MIN_DPI, Sheet};
use solidcraft_engine::doc::ids;
use solidcraft_engine::geom::pixel_grid::MAX_SIDE_PX;
use solidcraft_engine::schema::drawing_export::{ExportColour, ExportPaper, LineColours};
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

/// How a PNG stores its pixels, first the default: (label id, `colour`).
const COLOURS: [(&str, ExportColour); 4] = [
    ("ui.drawing_export.colour_grey", ExportColour::Grey),
    ("ui.drawing_export.colour_black_white", ExportColour::BlackWhite),
    ("ui.drawing_export.colour_rgb", ExportColour::Rgb),
    ("ui.drawing_export.colour_transparent", ExportColour::Transparent),
];
/// The papers a PNG is drawn on, first the default: (label id, `paper`).
const PAPERS: [(&str, ExportPaper); 3] = [
    ("ui.sheet_page.colour.white", ExportPaper::White),
    ("ui.sheet_page.colour.blueprint", ExportPaper::Blueprint),
    ("ui.sheet_page.colour.prussian_blue", ExportPaper::PrussianBlue),
];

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
    /// The sheets selected for this export, in the order a PDF puts them; none for the sheet shown,
    /// or every sheet of a PDF ([`Self::all_sheets`]).
    selected: Option<Vec<u64>>,
    /// A PNG's resolution as typed for this export; none for each sheet's own.
    dpi: Option<String>,
    /// How a PNG on white paper stores its pixels, and its paper.
    colour: ExportColour,
    paper: ExportPaper,
}

impl ExportForm {
    /// Whether the export is stamped: the choice, or the format's default. Never for DXF.
    pub(crate) fn stamped(&self) -> bool {
        let (_, format, _) = FORMATS[self.format.min(FORMATS.len() - 1)];
        format != "dxf" && self.stamp.unwrap_or(format == "pdf")
    }

    /// This form without what is for one export of one drawing: its sheets and the picture's
    /// resolution, colour and paper.
    fn for_another(self) -> Self {
        let Self { format, all_sheets, line_kinds, text_outlines, stamp, .. } = self;
        Self { format, all_sheets, line_kinds, text_outlines, stamp, ..Self::default() }
    }

    /// The sheets of `drawing` a file is written for as SVG or PNG: the selected ones in the
    /// drawing's order where several files can be written (`batch`), else `shown`.
    fn written<'a>(&self, drawing: &'a Drawing, shown: Option<u64>, batch: bool) -> Vec<&'a Sheet> {
        let selected = self.selected.as_ref().filter(|_| batch);
        let takes = |id: u64| selected.map_or(Some(id) == shown, |selected| selected.contains(&id));
        drawing.sheets.iter().filter(|sheet| takes(sheet.id)).map(|sheet| &**sheet).collect()
    }

    /// The resolution typed for this export: none where each sheet keeps its own, an error where what
    /// is typed is none a picture may have.
    fn typed_dpi(&self) -> Result<Option<f64>, ()> {
        match self.dpi.as_deref().map(str::trim) {
            None | Some("") => Ok(None),
            Some(typed) => super::panels::picture_dpi(typed).map(Some).ok_or(()),
        }
    }

    /// The width and height in pixels `sheet` is written at, or why it can't be.
    fn pixels(&self, sheet: &Sheet) -> Result<[u32; 2], String> {
        let range = || tr!("ui.drawing_export.dpi_range", min = &MIN_DPI.to_string(), max = &MAX_DPI.to_string());
        let dpi = self.typed_dpi().map_err(|()| range())?.unwrap_or(sheet.dpi);
        let size = sheet.sheet.size_mm().map_err(|e| e.to_string())?;
        solidcraft_engine::io::paper::png_pixels(size, dpi)
            .map_err(|_| tr!("ui.drawing_export.too_many_pixels", dpi = &dpi.to_string(), max = &MAX_SIDE_PX.to_string()))
    }
}

/// Whether the format's file shows the lines' colours: a PDF or SVG does, and a PNG in colour on
/// white paper. Another PNG is one ink, and a DXF colours its lines by layer.
fn shows_line_colours(form: &ExportForm, format: &str) -> bool {
    match format {
        "pdf" | "svg" => true,
        "png" => form.paper == ExportPaper::White && matches!(form.colour, ExportColour::Rgb | ExportColour::Transparent),
        _ => false,
    }
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The `drawing.export` parameters for `form` on the sheet `sheet`, without the path.
fn params(form: &ExportForm, sheet: Option<u64>) -> Value {
    let (_, format, _) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let mut params = match (format, &form.selected, form.all_sheets, sheet) {
        ("pdf", Some(selected), _, _) => {
            json!({"format": format, "sheets": selected.iter().copied().map(ids::encode).collect::<Vec<_>>()})
        }
        // A PDF naming no sheet holds every sheet, in the drawing's order.
        ("pdf", None, true, _) | (_, _, _, None) => json!({"format": format}),
        (_, _, _, Some(sheet)) => json!({"format": format, "sheet": ids::encode(sheet)}),
    };
    if format == "png" {
        // Each sheet's own resolution, and grey on white, are the command's defaults.
        if let Ok(Some(dpi)) = form.typed_dpi() {
            params["dpi"] = json!(dpi);
        }
        if form.paper != ExportPaper::White {
            params["paper"] = json!(form.paper);
        } else if form.colour != ExportColour::default() {
            params["colour"] = json!(form.colour);
        }
    }
    if form.line_kinds && shows_line_colours(form, format) {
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
/// defaults. The sheets chosen and the picture's resolution, colour and paper were for that one
/// export, so they start again.
pub(super) fn opening_form(app: &SolveApp) -> ExportForm {
    app.drawing_workspace.export_last.clone().map(ExportForm::for_another).unwrap_or_default()
}

/// The file name offered: the design's ([`export_name`]), and the sheet's when only one sheet is written.
fn file_name(app: &SolveApp, form: &ExportForm, sheet: Option<u64>) -> String {
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let drawing = app.session.drawing("drawing.inspect").ok();
    let name = export_name(app, drawing.map(|d| d.as_ref()));
    // A PDF of one selected sheet is named after it, not after the sheet shown.
    let (one, sheet) = match (FORMATS[form.format.min(FORMATS.len() - 1)].1, form.selected.as_deref()) {
        ("pdf", Some(&[only])) => (true, Some(only)),
        ("pdf", Some(_)) => (false, None),
        (format, _) => (!(format == "pdf" && form.all_sheets), sheet),
    };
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

/// The status once an export is written to `path`, with `reply` what the command answered: where it
/// is, and how many objects lie outside the sheet when any do. The file is written either way.
pub(crate) fn saved_status(path: &str, reply: &Value) -> String {
    match outside_count(&reply["outside_sheet"]) {
        0 => tr!("ui.saved_to", path = path),
        1 => tr!("ui.drawing_export.saved_outside_one", path = path),
        count => tr!("ui.drawing_export.saved_outside_other", path = path, count = &count.to_string()),
    }
}

/// Ask where to write it, then write it in the background. A panel left open meanwhile (`close`)
/// closes once the export has started.
fn export(app: &mut SolveApp, form: ExportForm, close: bool) {
    let sheet = active_sheet(app);
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let name = file_name(app, &form, sheet);
    let mut params = params(&form, sheet);
    add_line_colours(app, &mut params);
    let owner = owner(app);
    app.pick_save(&name, &[extension], move |app, path| {
        let Some(path) = path else { return };
        // Sheet ids repeat from one design to the next: never write another drawing's.
        if self::owner(app) != owner {
            app.set_status(tr!("drawing_export.batch_changed"), true);
            return;
        }
        let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ExportSheet);
        request.options = params.as_object().cloned().unwrap_or_default();
        request.options.insert("path".into(), json!(path));
        if let Err(error) = crate::file_load::begin_request(app, request) {
            app.set_status(error, true);
        } else if close && app.drawing_workspace.options == Some(super::Tool::Export) {
            super::close_panel(app);
        }
    });
}

/// Makes the panel's `form` the one of the drawing open now: the sheets, the resolution, the colour
/// and the paper chosen for another drawing go, and the panel says so. Sheets the drawing no longer
/// has leave the selection.
fn settle(app: &mut SolveApp, form: &mut ExportForm) {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    if let Some(selected) = &mut form.selected {
        selected.retain(|id| drawing.sheets.iter().any(|sheet| sheet.id == *id));
    }
    let here = (app.session.uid, drawing.id);
    if app.drawing_workspace.export_of.replace(here).is_some_and(|was| was != here) {
        let again = form.clone().for_another();
        app.drawing_workspace.export_again = *form != again;
        *form = again;
    }
}

/// The session and the drawing open in it: whose sheets the panel lists.
fn owner(app: &SolveApp) -> Option<(u64, u64)> {
    app.session.drawing("drawing.export").ok().map(|drawing| (app.session.uid, drawing.id))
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

/// The selected sheets, one file each, with `choices` what one file's export would take beside its
/// sheet ([`params`] and [`add_line_colours`]).
fn export_selected(
    app: &mut SolveApp,
    selected: &[u64],
    format: &'static str,
    extension: &'static str,
    stamp: Option<bool>,
    choices: serde_json::Map<String, Value>,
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
        let request = crate::file_load::Request::sheet_batch(&folder, drawing_id, format, files, stamp, choices);
        if let Err(error) = crate::file_load::begin_request(app, request) {
            app.set_status(error, true);
        } else if app.drawing_workspace.options == Some(super::Tool::Export) {
            super::close_panel(app);
        }
    });
}

/// Which sheets a file is made of: the one shown, for a PDF every one (`all`), or those checked in
/// the list.
fn sheet_choices(app: &SolveApp, ui: &mut egui::Ui, form: &mut ExportForm, all: bool) {
    let mut options = vec![tr!("ui.drawing_export.this_sheet"), tr!("ui.drawing_export.selected_sheets")];
    if all {
        options.insert(1, tr!("ui.drawing_export.all_sheets"));
    }
    let last = options.len() - 1;
    let was = if form.selected.is_some() { last } else { usize::from(all && form.all_sheets) };
    let mut scope = was;
    let response = ui_kit::choice_row(ui, tr!("ui.drawing_export.sheets"), "drawing:export:sheets", &mut scope, &options);
    crate::scenario::publish_handle("drawing:export:sheets", response.rect.center());
    if scope != last {
        form.selected = None;
        if all {
            form.all_sheets = scope == 1;
        }
        return;
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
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
                    // A sheet checked now goes last.
                    selected.retain(|id| *id != sheet.id);
                    if checked {
                        selected.push(sheet.id);
                    }
                }
                if response.rect.width() >= available {
                    response.backing_on_hover_text(label);
                }
            }
        },
    );
}

/// The pages of a PDF of the selected sheets, first to last, each with its paper and the buttons that
/// move it. Only the export's order changes: the drawing keeps its own.
fn pages(app: &SolveApp, ui: &mut egui::Ui, selected: &mut [u64]) {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    let tokens = Tokens::get();
    let height = ui.spacing().interact_size.y.max(tokens.form_close_size);
    let gap = ui.spacing().item_spacing.x;
    let count = selected.len();
    let mut swap = None;
    egui::ScrollArea::vertical().id_salt("drawing:export:page-list").max_height(4.0 * tokens.space_24).show_rows(ui, height, count, |ui, rows| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        for at in rows {
            let Some(sheet) = selected.get(at).and_then(|id| drawing.sheets.iter().find(|sheet| sheet.id == *id)) else { continue };
            let page = tr!("ui.drawing_export.page", number = &(at + 1).to_string());
            let line = format!("{page} · {} · {}", crate::i18n::tr_sheet_name(&sheet.name), super::panels::paper_caption(sheet.sheet));
            ui.horizontal(|ui| {
                let buttons = 2.0 * (tokens.form_close_size - tokens.space_4 + gap);
                let size = egui::vec2((ui.available_width() - buttons).max(0.0), height);
                let text = egui::RichText::new(&line).size(tokens.font_label).color(tokens.form_ink);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                let label = ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_min_width(size.x);
                    ui.add(egui::Label::new(text).truncate())
                });
                label.inner.backing_on_hover_text(&line);
                let (up, down) = (at.checked_sub(1), Some(at + 1).filter(|next| *next < count));
                for (glyph, tip, key, to) in [(ui_kit::MOVE_UP, tr!("Move up"), "up", up), (ui_kit::MOVE_DOWN, tr!("Move down"), "down", down)] {
                    let button = ui_kit::compact_button(ui, glyph, tip, to.is_some(), false);
                    if ui.is_rect_visible(button.rect) {
                        crate::scenario::publish_target(&format!("drawing:export:page_{key}:{}", ids::encode(sheet.id)), button.rect);
                    }
                    if button.clicked() {
                        swap = to.map(|to| (at, to));
                    }
                }
            });
        }
    });
    if let Some((from, to)) = swap.filter(|(from, to)| from.max(to) < &count) {
        selected.swap(from, to);
    }
}

/// A PNG's own rows: the resolution and the colour of this export, the paper, and how many pixels
/// each file has.
fn picture_rows(app: &SolveApp, ui: &mut egui::Ui, form: &mut ExportForm, batch: bool) {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    let sheets = form.written(drawing, active_sheet(app), batch);
    // The field shows the sheets' own resolution while none is typed, where they have one.
    let own = sheets.first().map(|sheet| sheet.dpi).filter(|dpi| sheets.iter().all(|sheet| sheet.dpi == *dpi));
    let shown = own.map(|dpi| dpi.to_string()).unwrap_or_default();
    let mut typed = form.dpi.clone().unwrap_or_else(|| shown.clone());
    let tokens = Tokens::get();
    let hint = if own.is_none() { tr!("ui.drawing_export.own_each") } else { "" };
    let response = ui_kit::row(ui, tr!("ui.drawing_settings.picture"), |ui| {
        let (_, response) = ui_kit::text_field_reserving(ui, &mut typed, hint, tokens.space_24);
        let at = response.rect.right_center() - egui::vec2(tokens.space_8, 0.0);
        ui.painter().text(at, egui::Align2::RIGHT_CENTER, "dpi", egui::FontId::monospace(tokens.font_small), tokens.form_dim);
        response
    });
    crate::scenario::publish_target("drawing:export:dpi", response.rect);
    if response.changed() {
        // Emptied, or what the sheets have: each sheet's own again.
        form.dpi = Some(typed).filter(|typed| own.is_none() || typed.trim() != shown);
    } else if !response.has_focus() {
        form.dpi.take_if(|typed| typed.trim().is_empty());
    }
    let mut paper = PAPERS.iter().position(|(_, paper)| *paper == form.paper).unwrap_or_default();
    let labels = PAPERS.map(|(label, _)| tr(label));
    let r = ui_kit::choice_row(ui, tr!("ui.drawing_panel.paper"), "drawing:export:paper", &mut paper, &labels);
    crate::scenario::publish_handle("drawing:export:paper", r.rect.center());
    form.paper = PAPERS.get(paper).map(|(_, paper)| *paper).unwrap_or_default();
    // Only the colours the paper takes are offered; the one chosen for white comes back with it.
    let offered: Vec<(&'static str, ExportColour)> = COLOURS.into_iter().filter(|(_, colour)| form.paper.takes(*colour)).collect();
    let was = offered.iter().position(|(_, colour)| *colour == form.colour).unwrap_or_default();
    let mut colour = was;
    let labels: Vec<&str> = offered.iter().map(|(label, _)| tr(label)).collect();
    let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.colour"), "drawing:export:colour", &mut colour, &labels);
    crate::scenario::publish_handle("drawing:export:colour", r.rect.center());
    if colour != was
        && let Some((_, colour)) = offered.get(colour)
    {
        form.colour = *colour;
    }
    if form.paper != ExportPaper::White {
        let note = "ui.drawing_export.blue_paper_note";
        ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
    }
    pixel_rows(ui, form, &sheets);
}

/// How many pixels each of `sheets` has, or why one can't be written.
fn pixel_rows(ui: &mut egui::Ui, form: &ExportForm, sheets: &[&Sheet]) {
    let sizes: Vec<_> = sheets.iter().map(|sheet| (*sheet, form.pixels(sheet))).collect();
    if let Some(why) = sizes.iter().find_map(|(_, size)| size.as_ref().err()) {
        ui_kit::text(ui, why, ui_kit::Text::Error("drawing_export_pixels"));
        return;
    }
    let count = |[width, height]: [u32; 2]| tr!("ui.drawing_export.pixels", width = &width.to_string(), height = &height.to_string());
    if let [(_, Ok(size))] = sizes.as_slice() {
        ui_kit::value_row(ui, tr!("ui.drawing_export.size"), &count(*size));
        return;
    }
    let tokens = Tokens::get();
    let height = ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(tokens.font_label)));
    egui::ScrollArea::vertical().id_salt("drawing:export:pixel-list").max_height(3.0 * tokens.space_24).show_rows(
        ui,
        height,
        sizes.len(),
        |ui, rows| {
            for (sheet, size) in sizes.iter().take(rows.end).skip(rows.start) {
                let Ok(size) = size else { continue };
                let line = format!("{} · {}", crate::i18n::tr_sheet_name(&sheet.name), count(*size));
                let text = egui::RichText::new(&line).size(tokens.font_label).color(tokens.form_dim);
                ui.add(egui::Label::new(text).truncate()).backing_on_hover_text(&line);
            }
        },
    );
}

/// Whether the sheets selected can go to a folder, one file each: SVG and PNG of a drawing of several
/// sheets, where folders can be picked.
fn batch(app: &SolveApp, format: &str) -> bool {
    let several = app.session.drawing("drawing.inspect").is_ok_and(|drawing| drawing.sheets.len() > 1);
    several && matches!(format, "svg" | "png") && !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some()
}

/// Whether Export has what it needs: a sheet, and for a PNG a resolution each sheet can have.
fn ready(app: &SolveApp, form: &ExportForm) -> bool {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return false };
    let format = FORMATS[form.format.min(FORMATS.len() - 1)].1;
    let batch = batch(app, format);
    if (batch || format == "pdf") && form.selected.as_ref().is_some_and(Vec::is_empty) {
        return false;
    }
    format != "png" || form.written(drawing, active_sheet(app), batch).iter().all(|sheet| form.pixels(sheet).is_ok())
}

/// The panel's choices as they are for the drawing open now ([`settle`]), the last ones when it opens.
fn current(app: &mut SolveApp) -> ExportForm {
    if app.drawing_workspace.export.is_none() {
        app.drawing_workspace.export_again = false;
    }
    let mut form = app.drawing_workspace.export.take().unwrap_or_else(|| opening_form(app));
    settle(app, &mut form);
    form
}

/// What a button of the panel asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Cancel,
    Export,
}

/// The panel's buttons, held below its rows: the lists of sheets and pages fill a small window.
/// [`finish`] does what the one clicked asks for.
pub(super) fn footer(app: &mut SolveApp, ui: &mut egui::Ui) -> Option<Action> {
    let form = current(app);
    let enabled = ready(app, &form);
    app.drawing_workspace.export = Some(form);
    let buttons = |ui: &mut egui::Ui| {
        let go = ui_kit::button(ui, tr!("ui.drawing_export.export"), Button::Enabled(enabled));
        crate::scenario::publish_handle("drawing:export:go", go.rect.center());
        let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal);
        crate::scenario::publish_handle("drawing:export:cancel", cancel.rect.center());
        if go.clicked() { Some(Action::Export) } else { cancel.clicked().then_some(Action::Cancel) }
    };
    ui_kit::Panel::pinned_footer(ui, "drawing_export_footer", 1, |ui| {
        super::inset(ui, |ui| ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons).inner).inner)
    })
    .inner
}

/// Do what `action` asks for with the panel's choices. True when the panel closes.
pub(super) fn finish(app: &mut SolveApp, action: Action) -> bool {
    let Some(form) = app.drawing_workspace.export.clone().filter(|_| action == Action::Export) else { return true };
    if !ready(app, &form) {
        return false;
    }
    app.drawing_workspace.export_last = Some(form.clone());
    let (_, format, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    if let Some(selected) = form.selected.as_ref().filter(|_| batch(app, format)) {
        // The same choices as one file: the rule is `params` and `add_line_colours`, not a copy.
        let mut one = params(&form, None);
        add_line_colours(app, &mut one);
        let choices = one
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| matches!(key.as_str(), "lines" | "line_colours" | "dpi" | "colour" | "paper"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        // The choice stays while the folder picker is open. Cancel returns to it.
        export_selected(app, selected, format, extension, form.stamp, choices);
        return false;
    }
    // Sheets put in an order stay while the file picker is open: Cancel there returns to them.
    let keep = form.selected.is_some() && format == "pdf";
    export(app, form, keep);
    !keep
}

/// The panel's rows.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let mut form = current(app);
    let sheets = app.session.drawing("drawing.inspect").map(|d| d.sheets.len()).unwrap_or_default();
    let settled = form.clone();
    super::inset(ui, |ui| {
        let labels = FORMATS.map(|(label, _, _)| tr(label));
        let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.format"), "drawing:export:format", &mut form.format, &labels);
        crate::scenario::publish_handle("drawing:export:format", r.rect.center());
        let format = FORMATS[form.format.min(FORMATS.len() - 1)].1;
        let batch = batch(app, format);
        if app.drawing_workspace.export_again {
            let note = "ui.drawing_export.started_again";
            ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
        }
        if format == "pdf" {
            if sheets > 1 {
                sheet_choices(app, ui, &mut form, true);
                if let Some(selected) = &mut form.selected {
                    pages(app, ui, selected);
                }
            } else {
                form.selected = None;
                let mut pages = usize::from(form.all_sheets);
                let options = [tr!("ui.drawing_export.this_sheet"), tr!("ui.drawing_export.all_sheets")];
                let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.sheets"), "drawing:export:sheets", &mut pages, &options);
                crate::scenario::publish_handle("drawing:export:sheets", r.rect.center());
                form.all_sheets = pages == 1;
            }
            let mut text = usize::from(form.text_outlines);
            let options = [tr!("ui.drawing_export.text_real"), tr!("ui.drawing_export.text_outlines")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.text"), "drawing:export:text", &mut text, &options);
            crate::scenario::publish_handle("drawing:export:text", r.rect.center());
            form.text_outlines = text == 1;
            let note = match (&form.selected, form.all_sheets && sheets > 1) {
                (Some(_), _) => "ui.drawing_export.pdf_selected",
                (None, true) => "ui.drawing_export.pdf_pages",
                (None, false) => "ui.drawing_export.pdf_note",
            };
            ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
        } else {
            if batch {
                sheet_choices(app, ui, &mut form, false);
            }
            let note = match (batch && form.selected.is_some(), format) {
                (true, _) => "ui.drawing_export.selected_note",
                (false, "dxf") => "ui.drawing_export.dxf_note",
                (false, _) => "ui.drawing_export.one_sheet",
            };
            ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
            if format == "png" {
                picture_rows(app, ui, &mut form, batch);
            }
        }
        if shows_line_colours(&form, format) {
            let mut lines = usize::from(form.line_kinds);
            let options = [tr!("ui.drawing_export.lines_black"), tr!("ui.drawing_export.lines_kinds")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.lines"), "drawing:export:lines", &mut lines, &options);
            crate::scenario::publish_handle("drawing:export:lines", r.rect.center());
            form.line_kinds = lines == 1;
        }
        if format != "dxf" {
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
    });
    if form != settled {
        app.drawing_workspace.export_again = false;
    }
    app.drawing_workspace.export = Some(form);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::scenario::Harness;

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
                let selected = vec![ids[1], ids[2]];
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
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(vec![ids[0]]));
        let check = |h: &mut Harness, id| {
            h.step(&json!({"click": {"handle": format!("drawing:export:sheet:{}", super::ids::encode(id))}})).unwrap();
            h.frames(4);
        };
        check(&mut h, ids[0]);
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(Vec::new()));
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export), "an empty selection disables Export");
        check(&mut h, ids[1]);
        check(&mut h, ids[2]);
        assert_eq!(h.app.drawing_workspace.export.as_ref().unwrap().selected, Some(sources.to_vec()));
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

    /// A drawing with One (A4 landscape), Two and Three (A3 landscape), One shown and its Export
    /// panel open.
    #[cfg(not(target_arch = "wasm32"))]
    fn one_two_three(h: &mut Harness) -> [u64; 3] {
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        let a4 = json!({"size": {"standard": "a4"}, "orientation": "landscape"});
        h.app.run("drawing.create", json!({"name": "Order", "first_sheet_name": "One", "first_sheet_paper": a4})).unwrap();
        for name in ["Two", "Three"] {
            h.app.run("drawing.sheet.add", json!({"name": name, "size": {"standard": "a3"}, "orientation": "landscape"})).unwrap();
        }
        h.frames(4);
        let ids: Vec<_> = h.app.session.drawing("test").unwrap().sheets.iter().map(|sheet| sheet.id).collect();
        h.app.ui.show_browser = true;
        h.frames(4);
        h.step(&json!({"click": {"handle": format!("drawing:sheets:sheet:{}", ids::encode(ids[0]))}})).unwrap();
        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(4);
        assert_eq!(active_sheet(&h.app), Some(ids[0]));
        h.step(&json!({"click": {"handle": "button:drawing.export"}})).unwrap();
        h.frames(2);
        ids.try_into().unwrap()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn choose(h: &mut Harness, handle: &str, label: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.step(&json!({"widget": label})).unwrap();
        h.frames(2);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn form(h: &Harness) -> &ExportForm {
        h.app.drawing_workspace.export.as_ref().expect("the Export panel is open")
    }

    /// The save dialog answers `path`, none for Cancel; what it is asked comes back.
    #[cfg(not(target_arch = "wasm32"))]
    fn answer_save(h: &mut Harness, path: Option<&Path>) -> std::sync::Arc<std::sync::Mutex<String>> {
        let (asked, path) = (std::sync::Arc::new(std::sync::Mutex::new(String::new())), path.map(|path| path.to_string_lossy().into_owned()));
        let seen = asked.clone();
        h.app.services.pick_save = Some(Box::new(move |name, _| {
            *seen.lock().unwrap() = name.to_owned();
            Box::pin(std::future::ready(path.clone()))
        }));
        asked
    }

    /// The design as saved, whether it has unsaved changes, and its undo and redo steps.
    #[cfg(not(target_arch = "wasm32"))]
    fn design(h: &Harness) -> (String, bool, usize, usize) {
        let s = &h.app.session;
        (s.doc.to_json(), s.is_dirty(), s.undo.len(), s.redo.len())
    }

    /// The width and height of each page of a PDF, in millimetres.
    #[cfg(not(target_arch = "wasm32"))]
    fn page_sizes(pdf: &[u8]) -> Vec<[i64; 2]> {
        let text = String::from_utf8_lossy(pdf);
        let sizes = text.split("/MediaBox [").skip(1).filter_map(|rest| {
            let sides: Vec<f64> = rest.split(']').next()?.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            Some([(sides.get(2)? * 25.4 / 72.0).round() as i64, (sides.get(3)? * 25.4 / 72.0).round() as i64])
        });
        sizes.collect()
    }

    /// #44728: the sheets checked for a PDF are put in an order of their own. Two (A3) moved before
    /// One (A4) is page 1; Three, not checked, is in no page. The drawing keeps its order, and neither
    /// Cancel in the save dialog nor the export changes the design, its unsaved mark or its undo steps.
    /// In a small window the rows scroll above the buttons.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_pdf_of_selected_sheets_has_them_in_the_order_put_here() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 960, "height": 600}));
        let [one, two, three] = one_two_three(&mut h);
        choose(&mut h, "drawing:export:sheets", "Selected sheets");
        assert_eq!(form(&h).selected, Some(vec![one]), "the sheet shown is checked");
        h.step(&json!({"click": {"handle": format!("drawing:export:sheet:{}", ids::encode(two))}})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).selected, Some(vec![one, two]), "a sheet checked goes last");
        for button in ["drawing:export:cancel", "drawing:export:go"] {
            let at = crate::scenario::handle_at(button).unwrap();
            assert!(h.ctx.content_rect().contains(at), "{button} is below the rows, not scrolled away: {at:?}");
        }
        for page in ["Page 1 · One · A4, Landscape", "Page 2 · Two · A3, Landscape"] {
            assert!(h.widget(page).is_some(), "{page}");
        }
        h.step(&json!({"click": {"handle": format!("drawing:export:page_up:{}", ids::encode(two))}})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).selected, Some(vec![two, one]));
        for page in ["Page 1 · Two · A3, Landscape", "Page 2 · One · A4, Landscape"] {
            assert!(h.widget(page).is_some(), "{page}");
        }

        let before = design(&h);
        answer_save(&mut h, None);
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert_eq!(form(&h).selected, Some(vec![two, one]), "Cancel in the save dialog returns to the order");
        assert_eq!(design(&h), before, "Cancel changes nothing");

        let path = h.dir.join("order.pdf");
        let asked = answer_save(&mut h, Some(&path));
        h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
        wait_for_export(&mut h);
        assert_eq!(*asked.lock().unwrap(), "Order.pdf");
        assert_eq!(page_sizes(&std::fs::read(&path).unwrap()), [[420, 297], [297, 210]], "Two on A3, then One on A4");
        assert_eq!(design(&h), before, "the export changes nothing");
        let order: Vec<u64> = h.app.session.drawing("test").unwrap().sheets.iter().map(|sheet| sheet.id).collect();
        assert_eq!(order, [one, two, three], "the drawing's own order");
        assert!(h.app.drawing_workspace.options.is_none(), "the panel closes");

        // The next export starts without them.
        h.step(&json!({"click": {"handle": "button:drawing.export"}})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).selected, None);
    }

    /// #44728: a PNG takes the resolution and the colour typed for this export. One is 297 × 210 mm:
    /// at 50 dpi a pixel is 25.4 / 50 = 0.508 mm, 584.6 × 413.4 of them, and the grid rounds up. The
    /// panel's size is the file's, and the sheet keeps its own resolution.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_png_takes_the_resolution_of_this_export() {
        let mut h = Harness::new();
        let [one, ..] = one_two_three(&mut h);
        choose(&mut h, "drawing:export:format", "PNG (picture)");
        let own = h.app.session.drawing("test").unwrap().sheets[0].dpi;
        assert_eq!(params(form(&h), Some(one)), json!({"format": "png", "sheet": ids::encode(one)}), "the sheet's own unless changed");
        assert_eq!(own, 300.0);
        assert!(h.widget("3508 × 2481 pixels").is_some(), "297 / 25.4 · 300 = 3507.9 by 2480.3");
        let before = design(&h);
        // The colour type is the 26th byte: 0 grey, 2 colour, 3 a palette, 6 colour with alpha.
        for (dpi, size, colour, kind) in [("50", [585_u32, 414], "Grayscale", 0), ("100", [1170, 827], "In color", 2)] {
            if h.app.drawing_workspace.options.is_none() {
                h.step(&json!({"click": {"handle": "button:drawing.export"}})).unwrap();
                h.frames(2);
                assert_eq!((&form(&h).dpi, form(&h).colour), (&None, ExportColour::Grey), "each export starts from the sheet's own");
            }
            h.app.drawing_workspace.export.as_mut().unwrap().dpi = Some(dpi.into());
            h.frames(2);
            choose(&mut h, "drawing:export:colour", colour);
            assert!(h.widget(&format!("{} × {} pixels", size[0], size[1])).is_some(), "{dpi} dpi");
            let path = h.dir.join(format!("one-{dpi}.png"));
            answer_save(&mut h, Some(&path));
            h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
            wait_for_export(&mut h);
            let bytes = std::fs::read(&path).unwrap();
            let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
            assert_eq!(([side(16), side(20)], bytes[25]), (size, kind), "{dpi} dpi");
            assert_eq!(design(&h), before, "{dpi} dpi: the export changes nothing");
        }
        assert_eq!(h.app.session.drawing("test").unwrap().sheets[0].dpi, own);
    }

    /// What can't be written is said in the panel, and Export waits: a resolution no picture has, and
    /// one at which a side is past the pixels a picture may have.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_png_too_fine_or_of_no_resolution_is_not_offered() {
        let mut h = Harness::new();
        one_two_three(&mut h);
        choose(&mut h, "drawing:export:format", "PNG (picture)");
        answer_save(&mut h, None);
        for typed in ["10", "5000", "many"] {
            h.app.drawing_workspace.export.as_mut().unwrap().dpi = Some(typed.into());
            h.frames(2);
            assert!(h.widget("A picture has 25 to 2400 dpi.").is_some(), "{typed}");
            h.step(&json!({"click": {"handle": "drawing:export:go"}})).unwrap();
            assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Export), "{typed}: Export is off");
        }
        // A0 is 1189 mm long: 1189 / 25.4 · 2400 = 112 346 pixels.
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        h.app.run("drawing.sheet.set", json!({"sheet": ids::encode(sheet), "size": {"standard": "a0"}})).unwrap();
        h.app.drawing_workspace.export.as_mut().unwrap().dpi = Some("2400".into());
        h.frames(2);
        assert!(h.widget("At 2400 dpi a side is longer than 65536 pixels. Choose a lower resolution.").is_some());
        // Emptied, the sheet's own holds again.
        h.app.drawing_workspace.export.as_mut().unwrap().dpi = Some(String::new());
        h.frames(2);
        assert_eq!(form(&h).dpi, None);
        assert!(h.widget("A picture has 25 to 2400 dpi.").is_none());
    }

    /// The panel offers a paper only the colours the command takes on it, and says why the others are
    /// missing on blue paper.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_blue_paper_offers_only_colour() {
        let mut h = Harness::new();
        let [one, ..] = one_two_three(&mut h);
        for (_, paper) in PAPERS {
            for (_, colour) in COLOURS {
                let p = json!({"sheet": ids::encode(one), "format": "png", "dpi": 25, "paper": paper, "colour": colour, "path": h.dir.join(format!("{paper:?}{colour:?}.png"))});
                assert_eq!(h.app.run("drawing.export", p).is_ok(), paper.takes(colour), "{paper:?} {colour:?}");
            }
        }
        choose(&mut h, "drawing:export:format", "PNG (picture)");
        choose(&mut h, "drawing:export:colour", "Black and white");
        choose(&mut h, "drawing:export:paper", "Blueprint");
        assert!(h.widget("Blue paper is always in color. Grayscale, black and white and a transparent background need white paper.").is_some());
        assert_eq!(params(form(&h), Some(one)), json!({"format": "png", "sheet": ids::encode(one), "paper": "blueprint"}));
        choose(&mut h, "drawing:export:paper", "White");
        assert_eq!(
            params(form(&h), Some(one)),
            json!({"format": "png", "sheet": ids::encode(one), "colour": "black_white"}),
            "white has its colour back"
        );
    }

    /// Sheet ids repeat from one drawing to the next: what was chosen for one is never taken for
    /// another, and the panel says that it starts again. A sheet deleted meanwhile leaves the order.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn another_drawing_never_takes_the_sheets_chosen() {
        let mut h = Harness::new();
        let [one, two, three] = one_two_three(&mut h);
        choose(&mut h, "drawing:export:sheets", "Selected sheets");
        let chosen = h.app.drawing_workspace.export.as_mut().unwrap();
        (chosen.selected, chosen.dpi) = (Some(vec![three, two, one]), Some("50".into()));
        h.app.run("drawing.sheet.delete", json!({"sheet": ids::encode(three)})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).selected, Some(vec![two, one]), "the deleted sheet is left out");
        let again = "The choices for the other drawing don't apply here. Choose the sheets for this one.";
        assert!(h.widget(again).is_none());

        // The same choices, made in a drawing of the same sheets' ids in another design.
        h.app.drawing_workspace.export_of = h.app.drawing_workspace.export_of.map(|(uid, drawing)| (uid + 1, drawing));
        h.frames(2);
        assert_eq!((&form(&h).selected, &form(&h).dpi), (&None, &None));
        assert!(h.widget(again).is_some(), "said, not silent");
        choose(&mut h, "drawing:export:sheets", "All sheets");
        assert!(h.widget(again).is_none(), "gone with the next choice");
    }
}
