//! The drawing's Export panel (Drawing Review › Output › Export): the file format (PDF, SVG, PNG or
//! DXF), for a PDF whether it holds the sheet shown or every sheet, one page each, and for a PDF or
//! SVG whether each kind of line keeps its colour or every line is black, then a file dialog. The file is
//! written by `drawing.export` off the window thread, as an agent's export is
//! ([`crate::file_load::Kind::ExportSheet`]), so a large sheet doesn't stop the window.

use serde_json::{Value, json};
use solidcraft_engine::doc::ids;
use solidcraft_engine::schema::drawing_export::LineColours;

use crate::SolveApp;
use crate::drawing_sheet_page::active_sheet;
use crate::ui_kit::{self, Button};

/// The formats offered, first the default: (label id, `format`, extension).
const FORMATS: [(&str, &str, &str); 4] = [
    ("ui.drawing_export.pdf", "pdf", "pdf"),
    ("ui.drawing_export.svg", "svg", "svg"),
    ("ui.drawing_export.png", "png", "png"),
    ("ui.drawing_export.dxf", "dxf", "dxf"),
];
pub(super) const DXF_FORMAT: usize = 3;

/// The panel's choices, kept while it is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExportForm {
    /// Index into [`FORMATS`].
    pub(crate) format: usize,
    /// A PDF of every sheet rather than the sheet shown.
    pub(crate) all_sheets: bool,
    /// A PDF or SVG with every line black, not each kind of line in its colour.
    pub(crate) black_lines: bool,
    /// A PDF whose text is glyph outlines, not real text.
    pub(crate) text_outlines: bool,
    /// The provenance stamp, when chosen; none: the format's default (on for a PDF, off for an
    /// SVG or PNG).
    pub(crate) stamp: Option<bool>,
}

impl ExportForm {
    /// Whether the export is stamped: the choice, or the format's default. Never for DXF.
    pub(crate) fn stamped(self) -> bool {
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
pub(crate) fn params(form: ExportForm, sheet: Option<u64>) -> Value {
    let (_, format, _) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let mut params = match (format, form.all_sheets, sheet) {
        // A PDF naming no sheet holds every sheet, in the drawing's order.
        ("pdf", true, _) | (_, _, None) => json!({"format": format}),
        (_, _, Some(sheet)) => json!({"format": format, "sheet": ids::encode(sheet)}),
    };
    if form.black_lines && shows_line_colours(format) {
        params["lines"] = json!("black");
    }
    if format == "pdf" && form.text_outlines {
        params["text"] = json!("outlines");
    }
    // The format's own default (stamped PDF) is left to the command; a choice is passed.
    if format != "dxf" && form.stamp.is_some() {
        params["stamp"] = json!(form.stamped());
    }
    params
}

/// `params` for `drawing.export` or `drawing.print` with the line colours you chose, when you chose
/// any: the file draws each kind of line in yours, and the rest in SolidCraft's.
pub(crate) fn add_line_colours(app: &SolveApp, params: &mut Value) {
    let chosen = crate::drawing_sheet_page::chosen_line_colours(&app.preferences);
    if chosen != LineColours::default() {
        params["line_colours"] = json!(chosen);
    }
}

/// The file name offered: the drawing's name, and the sheet's when only one sheet is written.
fn file_name(app: &SolveApp, form: ExportForm, sheet: Option<u64>) -> String {
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let drawing = app.session.drawing("drawing.inspect").ok();
    let name = drawing.map(|d| d.name.clone()).filter(|name| !name.is_empty()).unwrap_or_else(|| app.session.doc.name.clone());
    let one = !(FORMATS[form.format.min(FORMATS.len() - 1)].1 == "pdf" && form.all_sheets);
    let sheet_name = drawing.zip(sheet).and_then(|(d, id)| d.sheets.iter().find(|s| s.id == id).map(|s| s.name.clone()));
    match sheet_name {
        Some(sheet) if one && drawing.is_some_and(|d| d.sheets.len() > 1) => format!("{name} - {sheet}.{extension}"),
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

/// Ask where to write it, then write it in the background.
pub(crate) fn export(app: &mut SolveApp, form: ExportForm) {
    let sheet = active_sheet(app);
    let mut params = params(form, sheet);
    add_line_colours(app, &mut params);
    let (_, _, extension) = FORMATS[form.format.min(FORMATS.len() - 1)];
    let name = file_name(app, form, sheet);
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

/// The panel: its rows, then Cancel and Export. True when it closes.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let mut form = app.drawing_workspace.export.unwrap_or_default();
    let sheets = app.session.drawing("drawing.inspect").map(|d| d.sheets.len()).unwrap_or_default();
    let (cancel, go) = super::inset(ui, |ui| {
        let labels = FORMATS.map(|(label, _, _)| tr(label));
        let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.format"), "drawing:export:format", &mut form.format, &labels);
        crate::scenario::publish_handle("drawing:export:format", r.rect.center());
        if FORMATS[form.format.min(FORMATS.len() - 1)].1 == "pdf" {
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
            let note =
                if FORMATS[form.format.min(FORMATS.len() - 1)].1 == "dxf" { "ui.drawing_export.dxf_note" } else { "ui.drawing_export.one_sheet" };
            ui_kit::text(ui, tr(note), ui_kit::Text::Note(note));
        }
        if shows_line_colours(FORMATS[form.format.min(FORMATS.len() - 1)].1) {
            let mut lines = usize::from(form.black_lines);
            let options = [tr!("ui.drawing_export.lines_kinds"), tr!("ui.drawing_export.lines_black")];
            let r = ui_kit::choice_row(ui, tr!("ui.drawing_export.lines"), "drawing:export:lines", &mut lines, &options);
            crate::scenario::publish_handle("drawing:export:lines", r.rect.center());
            form.black_lines = lines == 1;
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
                let go = ui_kit::button(ui, tr!("ui.drawing_export.export"), Button::Normal);
                crate::scenario::publish_handle("drawing:export:go", go.rect.center());
                let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
                (cancel, go.clicked())
            })
            .inner
        })
        .inner
    });
    app.drawing_workspace.export = Some(form);
    if go {
        export(app, form);
    }
    cancel || go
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
        assert_eq!(params(h.app.drawing_workspace.export.unwrap(), active_sheet(&h.app))["format"], "dxf");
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

    /// The line colours you chose (Preferences › Design › Drawings) go to the export and to Print, only
    /// the kinds you chose; none chosen leaves the parameters as they were (#18991).
    #[test]
    fn your_line_colours_go_into_the_export() {
        let mut h = Harness::new();
        let mut p = params(ExportForm { format: 1, ..Default::default() }, Some(7));
        let before = p.clone();
        add_line_colours(&h.app, &mut p);
        assert_eq!(p, before, "none chosen");
        h.call("ui.prefs", json!({"drawing_dimension_text_colour": [0x12, 0x34, 0x56]}));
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
        let form = |format, all_sheets| ExportForm { format, all_sheets, ..Default::default() };
        assert_eq!(params(form(0, true), sheet), json!({"format": "pdf"}));
        assert_eq!(params(form(0, false), sheet), json!({"format": "pdf", "sheet": id}));
        assert_eq!(params(form(1, true), sheet), json!({"format": "svg", "sheet": id}), "svg is one sheet");
        assert_eq!(params(form(2, false), sheet), json!({"format": "png", "sheet": id}));
        assert_eq!(params(form(3, true), sheet), json!({"format": "dxf", "sheet": id}), "dxf is one sheet");
        // Black lines for the files that show the lines' colours; the PNG and DXF pass it over.
        let black = |format| params(ExportForm { black_lines: true, ..form(format, true) }, sheet);
        assert_eq!(black(0), json!({"format": "pdf", "lines": "black"}));
        assert_eq!(black(1), json!({"format": "svg", "sheet": id, "lines": "black"}));
        assert_eq!((black(2), black(3)), (json!({"format": "png", "sheet": id}), json!({"format": "dxf", "sheet": id})));
        let outlines = ExportForm { text_outlines: true, ..form(0, true) };
        assert_eq!(params(outlines, sheet), json!({"format": "pdf", "text": "outlines"}), "the old outline text, asked for");
        assert_eq!(params(ExportForm { format: 1, ..outlines }, sheet), json!({"format": "svg", "sheet": id}), "text is for pdf");
        // The provenance stamp: the command's default unless chosen, and never for DXF.
        let pdf = ExportForm { format: 0, all_sheets: true, text_outlines: false, black_lines: false, stamp: None };
        assert!(pdf.stamped() && !ExportForm { format: 1, ..pdf }.stamped() && !ExportForm { format: 3, stamp: Some(true), ..pdf }.stamped());
        assert_eq!(params(ExportForm { stamp: Some(false), ..pdf }, sheet), json!({"format": "pdf", "stamp": false}));
        assert_eq!(params(ExportForm { format: 1, stamp: Some(true), ..pdf }, sheet), json!({"format": "svg", "sheet": id, "stamp": true}));
        assert_eq!(params(ExportForm { format: 3, stamp: Some(true), ..pdf }, sheet), json!({"format": "dxf", "sheet": id}));
    }
}
