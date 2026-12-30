//! Placement and editing of sheet notes. Linked fields remain read-only.
use cad_values::Vec2;
use serde_json::json;
use solidcraft_engine::{
    Session,
    doc::{
        bom::Tree,
        drawing::note::{Note, WRAP_MM, uppercase},
        ids,
    },
    geom::cell::{Content, HAlign, MAX_PARTS, MAX_TEXT_BYTES, Part},
};
use solidcraft_theme::Tokens;
use std::sync::Arc;

use super::close_panel;
use crate::{
    SolveApp,
    ui_kit::{self, Button},
};

/// The choices of the alignment control, in the order it lists them: where the note's text stands
/// from its place.
/// with the word the commands take for each.
const ALIGNS: [(HAlign, &str, &str, &str); 3] = [
    (HAlign::Left, "left", "ui.drawing_note.align_left", "drawing:note:align:left"),
    (HAlign::Centre, "centre", "ui.drawing_note.align_centre", "drawing:note:align:centre"),
    (HAlign::Right, "right", "ui.drawing_note.align_right", "drawing:note:align:right"),
];

/// The word `drawing.note.add` and `.edit` take for `align`.
fn word(align: HAlign) -> &'static str {
    ALIGNS.iter().find(|(one, ..)| *one == align).map_or("centre", |(_, word, ..)| word)
}

#[derive(Default)]
pub(super) struct Draft {
    text: String,
    /// Which end of the text sits at its place: left for a note about to be placed, as the command
    /// has it, and the note's own when one is edited. None for an edited note saved before alignments,
    /// which stays as it is unless the choice is touched (the control has its own entry for it).
    align: Option<HAlign>,
    /// The note being edited was saved before alignments: the control has a fourth entry for its layout
    /// (the block centred, its lines starting at the block's left edge), selected while `align` is None.
    legacy: bool,
    /// The note being edited has linked fields: never replace them with the text they display.
    fields: bool,
    capitals: bool,
    except: String,
    /// Reading linked properties can require a component's mass. Only read them again
    /// when the note, the design or the input has changed.
    preview: Option<CasePreview>,
    /// The width its lines wrap to, in millimetres, as typed: empty for lines as long as the text (#25829).
    wrap: String,
    /// Last record displayed, so only locally edited fields are written when the card closes.
    saved: Option<Arc<Note>>,
    /// The preview last drawn: for this text, with the pointer here, on this sheet, aligned so, wrapped
    /// to this width. Drawn again only when one of them changes.
    shown: Option<(String, Vec2, u64, Option<HAlign>, Option<f64>, Option<crate::drawing_sheet_page::Marks>)>,
}

struct CasePreview {
    revision: u64,
    text: String,
    except: String,
    shown: Result<String, String>,
}

/// The wrap width typed in the Wrap width field: None when it is empty (lines as long as the text),
/// else a number of millimetres, with a decimal point or comma and with or without its unit, in [`WRAP_MM`]; Err for anything else,
/// the unit alone (`mm`) or twice (`10mmmm`) among it: only an empty field takes the width away.
fn wrap_mm(typed: &str) -> Result<Option<f64>, ()> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    let number = typed.strip_suffix("mm").unwrap_or(typed).trim();
    ui_kit::parse_number(number).filter(|width| WRAP_MM.contains(width)).map(Some).ok_or(())
}

/// How finely a preview's letters are flattened, on paper.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

fn ready(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES
}

fn plain_text(content: &Content) -> Option<String> {
    content
        .0
        .iter()
        .map(|part| match part {
            Part::Text(text) => Some(text.as_str()),
            Part::Field { .. } => None,
        })
        .collect()
}

impl Draft {
    fn exceptions(&self) -> Vec<String> {
        self.except.split([',', '，', '、', '،']).map(str::trim).filter(|s| !s.is_empty()).take(MAX_PARTS + 1).map(String::from).collect()
    }

    /// Resolve links for display only, after converting the literal text. The edit itself
    /// sends just the exceptions and any explicit changes to the original plain text.
    fn preview_text(&self, session: &Session, note: &Note) -> Result<String, String> {
        let edited = self.text_changed(note).then(|| Content(vec![Part::Text(self.text.clone())]));
        let content = uppercase(edited.as_ref().unwrap_or(&note.content), &self.exceptions()).map_err(|e| e.to_string())?;
        if let Some(text) = plain_text(&content) {
            return Ok(text);
        }
        let drawing = session.drawing("drawing.inspect").map_err(|e| e.to_string())?;
        let Some(sheet) = drawing.sheet_of(&note.anchor) else { return Err(tr!("workspace_focus.sheet_unavailable").to_owned()) };
        let state = session.model.state();
        let mut tree = Tree::new(&session.doc, &state);
        Ok(solidcraft_engine::title_block_text::with_values(session, &mut tree, drawing, sheet, std::iter::once(&content), |v| v.text(&content)))
    }

    fn text_changed(&self, note: &Note) -> bool {
        !self.fields && plain_text(&note.content).as_deref() != Some(self.text.as_str())
    }

    fn uppercase_controls(&mut self, session: &Session, ui: &mut egui::Ui) -> bool {
        let Some(note) = self.saved.as_deref() else { return false };
        if note.format || note.hardware.is_some() || (self.fields && !note.content.0.iter().any(|p| matches!(p, Part::Text(_)))) {
            self.capitals = false;
            return true;
        }
        let check = ui_kit::checkbox(ui, tr!("ui.drawing_note.uppercase"), &mut self.capitals);
        crate::scenario::publish_rect("drawing:note:uppercase", check.rect);
        if !self.capitals {
            return true;
        }
        ui_kit::text_row(ui, tr!("ui.drawing_note.except"), &mut self.except, tr!("ui.drawing_note.commas"));
        if self.preview.as_ref().is_none_or(|p| p.revision != session.revision || p.text != self.text || p.except != self.except) {
            self.preview = Some(CasePreview {
                revision: session.revision,
                text: self.text.clone(),
                except: self.except.clone(),
                shown: self.preview_text(session, note),
            });
        }
        match self.preview.as_ref().map(|p| &p.shown) {
            Some(Ok(text)) => {
                ui_kit::text(ui, tr!("Preview"), ui_kit::Text::Heading("drawing_note_preview"));
                ui_kit::text(ui, text, ui_kit::Text::Note("drawing_note_capitals"));
                true
            }
            Some(Err(why)) => {
                ui_kit::text(ui, why, ui_kit::Text::Error("drawing_note_capitals_error"));
                false
            }
            None => false,
        }
    }

    /// An untouched control follows each new record. A local edit stays until OK or Cancel.
    fn read(&mut self, note: &Arc<Note>) {
        if self.saved.as_ref().is_some_and(|last| Arc::ptr_eq(last, note)) {
            return;
        }
        let last = self.saved.as_deref().filter(|last| last.id == note.id);
        if last.is_none_or(|last| wrap_mm(&self.wrap) == Ok(last.wrap_mm)) {
            self.wrap = note.wrap_mm.map(|width| format!("{width} mm")).unwrap_or_default();
        }
        if last.is_none_or(|last| self.align == last.align) {
            self.align = note.align;
        }
        self.legacy = note.align.is_none();
        if last.is_none_or(|last| last.content != note.content) {
            self.preview = None;
            let text = plain_text(&note.content);
            self.fields = text.is_none();
            // The editor can change plain text. A linked field always belongs to the saved record.
            if self.fields || last.and_then(|n| plain_text(&n.content)).is_none_or(|previous| previous == self.text) {
                self.text = text.unwrap_or_default();
            }
        }
        self.saved = Some(Arc::clone(note));
    }
}

pub(super) fn editor(app: &mut SolveApp, ui: &mut egui::Ui, selected: Option<u64>) {
    if let Some(id) = selected {
        let saved = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.notes.get(drawing.notes.index_of(id)?));
        if let Some(note) = saved {
            app.drawing_workspace.note.get_or_insert_with(Draft::default).read(note);
        }
    } else {
        app.drawing_workspace.note.get_or_insert_with(|| Draft { align: Some(HAlign::Left), ..Draft::default() });
    }
    let (cancel, save) = super::inset(ui, |ui| {
        let mut valid = false;
        if let Some(draft) = app.drawing_workspace.note.as_mut() {
            if draft.fields {
                ui_kit::text(ui, tr!("ui.drawing_note.fields"), ui_kit::Text::Note("drawing_note_fields"));
                valid = true;
            } else {
                let field = ui_kit::multiline_text_field(ui, tr!("ui.drawing_panel.text"), ui.scope_id().with("note_text"), &mut draft.text);
                crate::scenario::publish_rect("drawing:note:text", field.rect);
                valid = ready(&draft.text);
            }
            if selected.is_some() {
                valid &= draft.uppercase_controls(&app.session, ui);
            }
            let mut labels = ALIGNS.map(|(_, _, key, _)| solidcraft_ui_text::tr_by_id(key)).to_vec();
            let mut targets = ALIGNS.map(|(.., target)| target).to_vec();
            if draft.legacy {
                labels.push(tr!("ui.drawing_note.align_saved"));
                targets.push("drawing:note:align:saved");
            }
            // The entry for the layout a note was saved with is selected until another is chosen; choosing
            // Centre then is per-line centring, a different layout.
            let saved = ALIGNS.len();
            let shown = draft.align.and_then(|shown| ALIGNS.iter().position(|(align, ..)| *align == shown)).unwrap_or(saved);
            let mut index = shown;
            ui_kit::row(ui, tr!("ui.drawing_note.align"), |ui| {
                ui_kit::segmented(ui, &mut index, &labels, ui_kit::Segments { targets: &targets, ..Default::default() })
            });
            if index != shown {
                draft.align = ALIGNS.get(index).map(|(align, ..)| *align);
            }
            // Empty: each line is as long as its text. A width wraps its lines between words, as
            // the preview shows while it is placed.
            ui_kit::text_row(ui, tr!("ui.drawing_note.wrap"), &mut draft.wrap, tr!("ui.drawing_note.wrap_none"));
            let wrap = wrap_mm(&draft.wrap);
            if wrap.is_err() {
                ui_kit::text(ui, tr!("ui.drawing_note.wrap_range"), ui_kit::Text::Error("drawing_note_wrap_range"));
            }
            valid &= wrap.is_ok();
            if selected.is_none() {
                ui_kit::text(ui, tr!("ui.drawing_note.place"), ui_kit::Text::Note("drawing_note_place"));
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
            let save = selected.is_some() && ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal)).inner.clicked();
            (cancel, save)
        })
        .inner
    });
    if cancel {
        close_panel(app);
    } else if save
        && let Some(id) = selected
        && let Some(draft) = app.drawing_workspace.note.as_ref()
    {
        let Some(saved) = draft.saved.as_deref() else { return };
        let mut set = json!({});
        if draft.text_changed(saved) {
            set["content"] = json!(draft.text);
        }
        if draft.capitals {
            set["uppercase_except"] = json!(draft.exceptions());
        }
        if let Some(align) = draft.align.filter(|align| Some(*align) != saved.align) {
            set["align"] = json!(word(align));
        }
        if let Ok(width) = wrap_mm(&draft.wrap)
            && width != saved.wrap_mm
        {
            set["wrap_mm"] = json!(width);
        }
        let params = json!({"note": ids::encode(id), "set": set});
        match app.run("drawing.note.edit", params) {
            Ok(_) => {
                close_panel(app);
            }
            Err(error) => super::say_refused(app, "drawing.note.edit", &error),
        }
    }
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: crate::drawing_sheet_page::OnScreen, point: Vec2, sheet: u64, clicked: bool) {
    if !app.drawing_workspace.note.as_ref().is_some_and(|draft| ready(&draft.text) && wrap_mm(&draft.wrap).is_ok()) {
        return;
    }
    let Some(mut draft) = app.drawing_workspace.note.take() else { return };
    let wrap = wrap_mm(&draft.wrap).ok().flatten();
    let mut params = json!({"anchor":{"sheet":ids::encode(sheet)}, "at":[point.x, point.y], "content":draft.text, "align": draft.align.map(word)});
    if let Some(width) = wrap {
        params["wrap_mm"] = json!(width);
    }
    // The note as the sheet will draw it once placed: its own group, in the drawing's lettering, at
    // its paper size, in the accent colour as every preview on the sheet is.
    let fresh = draft.shown.as_ref().is_some_and(|(text, at, on, align, width, _)| {
        *text == draft.text && *at == point && *on == sheet && *align == draft.align && *width == wrap
    });
    if !fresh {
        let marks = solidcraft_engine::drawing_scene::note_preview_scene(&app.session, &params)
            .ok()
            .map(|scene| crate::drawing_sheet_page::Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM));
        draft.shown = Some((draft.text.clone(), point, sheet, draft.align, wrap, marks));
    }
    if let Some((.., Some(marks))) = &draft.shown {
        at.paint_preview(painter, marks, Vec2::ZERO, Tokens::get().accent);
    }
    app.drawing_workspace.note = Some(draft);
    if clicked {
        match app.run("drawing.note.add", params) {
            Ok(_) => {
                close_panel(app);
            }
            Err(error) => super::say_refused(app, "drawing.note.add", &error),
        }
    }
}

/// What each number field here reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    vec![("wrap width", wrap_mm(typed).ok().flatten())]
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_mm;

    #[test]
    fn a_wrap_width_is_a_number_with_or_without_its_unit_and_only_an_empty_field_clears_it() {
        assert_eq!(wrap_mm(""), Ok(None));
        assert_eq!(wrap_mm("   "), Ok(None));
        assert_eq!(wrap_mm("90"), Ok(Some(90.0)));
        assert_eq!(wrap_mm(" 90 mm "), Ok(Some(90.0)));
        assert_eq!(wrap_mm("90mm"), Ok(Some(90.0)));
        assert_eq!(wrap_mm("62,5 mm"), Ok(Some(62.5)));
        // The unit alone, or twice, is a mistake, not a request to take the width away.
        assert_eq!(wrap_mm("mm"), Err(()));
        assert_eq!(wrap_mm(" mm "), Err(()));
        assert_eq!(wrap_mm("10mmmm"), Err(()));
        assert_eq!(wrap_mm("ten"), Err(()));
        assert_eq!(wrap_mm("0"), Err(()));
    }
}
