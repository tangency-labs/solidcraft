//! Placement and editing of plain-text sheet notes.
use cad_values::Vec2;
use serde_json::json;
use solidcraft_engine::{
    doc::{
        drawing::note::{LeaderShape, Note, WRAP_MM},
        ids,
    },
    geom::cell::{HAlign, MAX_TEXT_BYTES, Part},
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

/// The choices of the leader control, in the order it lists them, with the word the commands take for each.
const SHAPES: [(LeaderShape, &str, &str, &str); 2] = [
    (LeaderShape::Straight, "straight", "ui.drawing_note.leader_straight", "drawing:note:leader:straight"),
    (LeaderShape::Curve, "curve", "ui.drawing_note.leader_curve", "drawing:note:leader:curve"),
];

/// The numbers of `note`'s leaders, as `drawing.note.edit` takes them.
fn leaders(note: &Note) -> impl Iterator<Item = usize> {
    (0..=note.branches.len()).filter(|leader| note.has_leader(*leader))
}

/// The shape all of `note`'s leaders have: None when they differ, or it has none.
fn leader_shape(note: &Note) -> Option<LeaderShape> {
    let mut shapes = leaders(note).map(|leader| note.run(leader).shape);
    let first = shapes.next()?;
    shapes.all(|shape| shape == first).then_some(first)
}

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
    /// The note being edited has linked fields: its text isn't edited here, its alignment is.
    fields: bool,
    /// How the leaders of the note being edited run (#37703). None while they differ: they stay as they are
    /// unless the choice is touched, which makes them all run so.
    leader: Option<LeaderShape>,
    /// The width its lines wrap to, in millimetres, as typed: empty for lines as long as the text (#25829).
    wrap: String,
    /// How far its text is turned about its place, in degrees, as typed: empty for level (#34834).
    angle: String,
    /// Last record displayed, so only locally edited fields are written when the card closes.
    saved: Option<Arc<Note>>,
    /// The preview last drawn: for this text, with the pointer here, on this sheet, aligned so, wrapped
    /// to this width, turned this far. Drawn again only when one of them changes.
    shown: Option<(String, Vec2, u64, Option<HAlign>, Option<f64>, f64, Option<crate::drawing_sheet_page::Marks>)>,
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

/// The turn typed in the Angle field, as a view's is read ([`super::placement::parse_angle_deg`]): 0 when it is empty,
/// Err for anything that isn't a number of degrees.
fn rotation(typed: &str) -> Result<f64, ()> {
    if typed.trim().is_empty() { Ok(0.0) } else { super::placement::parse_angle_deg(typed).ok_or(()) }
}

/// How finely a preview's letters are flattened, on paper.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

fn ready(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES
}

fn plain_text(note: &Note) -> Option<String> {
    note.content
        .0
        .iter()
        .map(|part| match part {
            Part::Text(text) => Some(text.as_str()),
            Part::Field { .. } => None,
        })
        .collect()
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
        if last.is_none_or(|last| rotation(&self.angle) == Ok(last.rotation)) {
            self.angle = if note.rotation == 0.0 { String::new() } else { format!("{}°", super::placement::format_angle_deg(note.rotation)) };
        }
        if last.is_none_or(|last| self.align == last.align) {
            self.align = note.align;
        }
        self.legacy = note.align.is_none();
        if last.is_none_or(|last| self.leader == leader_shape(last)) {
            self.leader = leader_shape(note);
        }
        if last.is_none_or(|last| last.content != note.content) {
            let text = plain_text(note);
            self.fields = text.is_none();
            // The editor can change plain text. A linked field always belongs to the saved record.
            if self.fields || last.and_then(plain_text).is_none_or(|previous| previous == self.text) {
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
            // Empty: level. An angle turns the text about its place, to run along an edge or a fold line.
            ui_kit::text_row(ui, tr!("ui.drawing_panel.angle"), &mut draft.angle, "0°");
            if rotation(&draft.angle).is_err() {
                ui_kit::text(ui, tr!("ui.drawing_panel.angle_invalid"), ui_kit::Text::Error("drawing_note_angle_invalid"));
                valid = false;
            }
            if draft.saved.as_deref().is_some_and(|note| leaders(note).next().is_some()) {
                let labels = SHAPES.map(|(_, _, key, _)| solidcraft_ui_text::tr_by_id(key));
                let targets = SHAPES.map(|(.., target)| target);
                let shown = draft.leader.and_then(|shown| SHAPES.iter().position(|(shape, ..)| *shape == shown)).unwrap_or(SHAPES.len());
                let mut index = shown;
                ui_kit::row(ui, tr!("ui.drawing_note.leader"), |ui| {
                    ui_kit::segmented(ui, &mut index, &labels, ui_kit::Segments { targets: &targets, ..Default::default() })
                });
                if index != shown {
                    draft.leader = SHAPES.get(index).map(|(shape, ..)| *shape);
                }
                ui_kit::text(ui, tr!("ui.drawing_note.bend_hint"), ui_kit::Text::Note("drawing_note_bend_hint"));
            }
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
        if !draft.fields && plain_text(saved).as_deref() != Some(draft.text.as_str()) {
            set["content"] = json!(draft.text);
        }
        if let Some(align) = draft.align.filter(|align| Some(*align) != saved.align) {
            set["align"] = json!(word(align));
        }
        if let Ok(width) = wrap_mm(&draft.wrap)
            && width != saved.wrap_mm
        {
            set["wrap_mm"] = json!(width);
        }
        if let Ok(degrees) = rotation(&draft.angle)
            && degrees != saved.rotation
        {
            set["rotation"] = json!(degrees);
        }
        if let Some((shape, word, ..)) = SHAPES.iter().find(|(shape, ..)| draft.leader == Some(*shape)) {
            let run: Vec<_> =
                leaders(saved).filter(|leader| saved.run(*leader).shape != *shape).map(|leader| json!({"leader": leader, "shape": word})).collect();
            if !run.is_empty() {
                set["leaders"] = json!(run);
            }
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
    let Some(Ok(turned)) = app.drawing_workspace.note.as_ref().map(|draft| rotation(&draft.angle)) else { return };
    let Some(mut draft) = app.drawing_workspace.note.take() else { return };
    let wrap = wrap_mm(&draft.wrap).ok().flatten();
    let mut params = json!({"anchor":{"sheet":ids::encode(sheet)}, "at":[point.x, point.y], "content":draft.text, "align": draft.align.map(word)});
    if let Some(width) = wrap {
        params["wrap_mm"] = json!(width);
    }
    if turned != 0.0 {
        params["rotation"] = json!(turned);
    }
    // The note as the sheet will draw it once placed: its own group, in the drawing's lettering, at
    // its paper size, in the accent colour as every preview on the sheet is.
    let fresh = draft.shown.as_ref().is_some_and(|(text, at, on, align, width, degrees, _)| {
        *text == draft.text && *at == point && *on == sheet && *align == draft.align && *width == wrap && *degrees == turned
    });
    if !fresh {
        let marks = solidcraft_engine::drawing_scene::note_preview_scene(&app.session, &params)
            .ok()
            .map(|scene| crate::drawing_sheet_page::Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM));
        draft.shown = Some((draft.text.clone(), point, sheet, draft.align, wrap, turned, marks));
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
