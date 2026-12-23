//! Placement and editing of sheet notes: their styled text with the format bar ([`super::note_format`]).
use cad_values::Vec2;
use serde_json::json;
use solidcraft_engine::{
    doc::{
        drawing::{
            note::{Note, WRAP_MM},
            rich_content::RichContent,
        },
        ids,
    },
    geom::cell::{HAlign, MAX_TEXT_BYTES, Part},
    sketch::Rich,
};
use solidcraft_theme::Tokens;
use std::sync::Arc;

use super::close_panel;
use super::note_format::{self, Styled};
use crate::{
    SolveApp,
    ui_kit::{self, Button},
};

/// The choices of the alignment control, in the order it lists them: where the note's text stands from
/// its place, with the word the commands take for each.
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
    /// The note's text as edited: its rich text, the box's text and selection, the next letters' style.
    styled: Styled,
    /// Which end of the text sits at its place: left for a note about to be placed, as the command
    /// has it, and the note's own when one is edited. None for an edited note saved before alignments,
    /// which stays as it is unless the choice is touched (the control has its own entry for it).
    align: Option<HAlign>,
    /// The note being edited was saved before alignments: the control has a fourth entry for its layout
    /// (the block centred, its lines starting at the block's left edge), selected while `align` is None.
    legacy: bool,
    /// The note being edited has linked fields: each is edited as one piece, kept live.
    fields: bool,
    /// The width its lines wrap to, in millimetres, as typed: empty for lines as long as the text (#25829).
    wrap: String,
    /// Last record displayed, so only locally edited fields are written when the card closes.
    saved: Option<Arc<Note>>,
    /// The preview last drawn: for this text, with the pointer here, on this sheet, aligned so, wrapped
    /// to this width. Drawn again only when one of them changes.
    shown: Option<(Rich<Part>, Vec2, u64, Option<HAlign>, Option<f64>, Option<crate::drawing_sheet_page::Marks>)>,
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
pub(crate) const PREVIEW_TOLERANCE_MM: f64 = 0.01;

fn ready(styled: &Styled) -> bool {
    !styled.text.trim().is_empty() && styled.text.len() <= MAX_TEXT_BYTES
}

/// Whether `note`'s text has a linked field.
fn has_fields(note: &Note) -> bool {
    note.content.joined().0.iter().any(|part| matches!(part, Part::Field { .. }))
}

/// The content `drawing.note.add` and `.edit` take for `rich`: plain parts when it has no style or
/// paragraph setting, else its paragraphs and runs.
fn content(rich: &Rich<Part>) -> serde_json::Value {
    serde_json::to_value(RichContent::new(rich.clone())).unwrap_or_default()
}

impl Draft {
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
            self.fields = has_fields(note);
            // Text not edited here follows the record; an edit stays until OK or Cancel.
            if last.is_none_or(|previous| previous.content.rich() == &self.styled.rich) {
                self.styled = Styled::of(note.content.rich().clone());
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
            }
            let height = draft.saved.as_ref().and_then(|note| note.cap_mm).unwrap_or(note_format::BOX_TEXT_MM);
            let id = ui.scope_id().with("note_text");
            let done = draft.styled.steps();
            note_format::bar(ui, &mut draft.styled, height);
            // A click on the bar goes on with the text: the next letters are typed in it. The box gives up the
            // keyboard as it is drawn in a frame with a click elsewhere, so it is asked for once it is drawn.
            let goes_on = draft.styled.steps() != done && ui.input(|input| input.pointer.any_click());
            if goes_on {
                note_format::put_caret(ui, id, &draft.styled);
            }
            let field = note_format::text_box(ui, id, &mut draft.styled);
            if goes_on {
                field.request_focus();
            }
            crate::scenario::publish_rect("drawing:note:text", field.rect);
            valid = ready(&draft.styled);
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
        if saved.content.rich() != &draft.styled.rich {
            set["content"] = content(&draft.styled.rich);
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
            Err(error) => app.set_status(error, true),
        }
    }
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: crate::drawing_sheet_page::OnScreen, point: Vec2, sheet: u64, clicked: bool) {
    if !app.drawing_workspace.note.as_ref().is_some_and(|draft| ready(&draft.styled) && wrap_mm(&draft.wrap).is_ok()) {
        return;
    }
    let Some(mut draft) = app.drawing_workspace.note.take() else { return };
    let wrap = wrap_mm(&draft.wrap).ok().flatten();
    let mut params = json!({"anchor":{"sheet":ids::encode(sheet)}, "at":[point.x, point.y], "content":content(&draft.styled.rich), "align": draft.align.map(word)});
    if let Some(width) = wrap {
        params["wrap_mm"] = json!(width);
    }
    // The note as the sheet will draw it once placed: its own group, in the drawing's lettering, at
    // its paper size, in the accent colour as every preview on the sheet is.
    let fresh = draft.shown.as_ref().is_some_and(|(rich, at, on, align, width, _)| {
        *rich == draft.styled.rich && *at == point && *on == sheet && *align == draft.align && *width == wrap
    });
    if !fresh {
        let marks = solidcraft_engine::drawing_scene::note_preview_scene(&app.session, &params)
            .ok()
            .map(|scene| crate::drawing_sheet_page::Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM));
        draft.shown = Some((draft.styled.rich.clone(), point, sheet, draft.align, wrap, marks));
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
            Err(error) => app.set_status(error, true),
        }
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    /// The Wrap width field of an open editor follows a width a grip on the sheet set (#27222); one
    /// typed there and not kept yet stays.
    #[test]
    fn the_wrap_field_follows_a_width_dragged_on_the_sheet() {
        let note = |wrap: Option<f64>| -> Arc<Note> {
            let mut note =
                json!({"id": ids::encode(9), "anchor": {"sheet": ids::encode(1)}, "at": [10.0, 10.0], "content": [{"text": "DEBURR ALL"}]});
            if let Some(width) = wrap {
                note["wrap_mm"] = json!(width);
            }
            Arc::new(serde_json::from_value(note).unwrap())
        };
        let mut draft = Draft::default();
        draft.read(&note(None));
        assert_eq!(draft.wrap, "");
        draft.read(&note(Some(62.3)));
        assert_eq!((draft.wrap.as_str(), wrap_mm(&draft.wrap)), ("62.3 mm", Ok(Some(62.3))));
        draft.wrap = "40".into();
        draft.read(&note(Some(70.0)));
        assert_eq!(draft.wrap, "40", "typed and not kept yet");
    }

    #[test]
    fn a_wrap_width_is_a_number_with_or_without_its_unit_and_only_an_empty_field_clears_it() {
        assert_eq!(wrap_mm(""), Ok(None));
        assert_eq!(wrap_mm("   "), Ok(None));
        assert_eq!(wrap_mm("90"), Ok(Some(90.0)));
        assert_eq!(wrap_mm(" 90 mm "), Ok(Some(90.0)));
        assert_eq!(wrap_mm("90mm"), Ok(Some(90.0)));
        // A decimal comma, as every other number field takes.
        assert_eq!([wrap_mm("40,5"), wrap_mm("40,5 mm")], [Ok(Some(40.5)); 2]);
        // The unit alone, or twice, is a mistake, not a request to take the width away.
        assert_eq!(wrap_mm("mm"), Err(()));
        assert_eq!(wrap_mm(" mm "), Err(()));
        assert_eq!(wrap_mm("10mmmm"), Err(()));
        assert_eq!(wrap_mm("ten"), Err(()));
        assert_eq!(wrap_mm("0"), Err(()));
    }
}
