//! A note's width, gripped on its sheet (#27222). Selected alone, a note shows a square on the left
//! and the right middle of its text's box, along its lines (which lie level whichever way its view
//! is turned). A drag of one sets the width its lines wrap to, and the text reflows under the
//! pointer, its leaders meeting the new box; the other side stays where it is, whichever way the text
//! is aligned. The width stops at the widest word and at a note's own limits ([`NoteDrag::width_dragged`]).
//! Release sends one `drawing.note.edit` (one undo step) of the width, with the note's place where its
//! alignment doesn't hold the other side by itself. A double-click on a grip takes the width away, as
//! emptying the Wrap field does. Only the dragged note is laid out, and only when the width changes. The
//! drag never leaves what the drawing takes, so it has no refusal to say.
use std::rc::Rc;

use cad_values::Vec2;
use egui::{Color32, CursorIcon, Modifiers, Pos2, Stroke, StrokeKind};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::cmd::{NoteDrag, NoteSide};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::Aabb2;

use super::grips::{GRAB_PX, GripSet, Handle, Look, Sheet, grip_at};
use super::{Marks, OnScreen};
use crate::SolveApp;
use crate::drawing_workspace::{kinds, note::PREVIEW_TOLERANCE_MM};

const EDIT: &str = "drawing.note.edit";

/// A note's text box as its grips have it.
#[derive(Clone)]
pub(super) struct NoteBox {
    id: u64,
    /// The box as the sheet draws it now.
    drawn: Aabb2,
    /// The note made ready to lay out, once a grip is pressed: none where it can't be, and the drag
    /// then changes nothing.
    ready: Option<Rc<Ready>>,
    dragged: Option<Dragged>,
}

/// A note read for one drag, and laid out as it is when the drag starts.
struct Ready {
    drag: NoteDrag,
    kept: Rc<Laid>,
}

/// Where a drag has a side of the box: how wide its lines may be there, and the note laid out so.
#[derive(Clone)]
struct Dragged {
    side: NoteSide,
    width_mm: f64,
    laid: Rc<Laid>,
}

/// The note laid out alone, for the window to draw.
struct Laid {
    at: [f64; 2],
    text_box: Aabb2,
    marks: Marks,
}

/// `drag`'s note with a side `dragged` to a wrap width, or as it is.
fn lay(drag: &NoteDrag, dragged: Option<(NoteSide, f64)>) -> Option<Rc<Laid>> {
    #[cfg(test)]
    layouts::count();
    let laid = drag.laid(dragged).ok()?;
    Some(Rc::new(Laid { at: laid.at, text_box: laid.text_box_mm, marks: Marks::of(&laid.scene, 0, PREVIEW_TOLERANCE_MM) }))
}

impl NoteBox {
    /// Note `id`'s box as `sheet` draws it. None for a note drawn without its text, and while the note
    /// or the view it sits on is drawn out of date: its box would be the old one.
    pub(super) fn of(sheet: Sheet, id: u64) -> Option<NoteBox> {
        let state = sheet.notes.iter().find(|one| one.note == id)?;
        if sheet.stale_notes.contains(&id) || state.view.is_some_and(|view| sheet.stale.contains(&view)) {
            return None;
        }
        Some(NoteBox { id, drawn: state.text_box_mm?, ready: None, dragged: None })
    }

    /// The left and the right of the width its lines wrap to while a side is dragged, else of its box.
    fn sides(&self) -> [f64; 2] {
        let now = self.kept().map_or(self.drawn, |kept| kept.text_box);
        match &self.dragged {
            None => [now.min.x, now.max.x],
            Some(Dragged { side: NoteSide::Left, width_mm, .. }) => [now.max.x - width_mm, now.max.x],
            Some(Dragged { side: NoteSide::Right, width_mm, .. }) => [now.min.x, now.min.x + width_mm],
        }
    }

    fn kept(&self) -> Option<&Rc<Laid>> {
        self.ready.as_ref().map(|ready| &ready.kept)
    }

    /// The note laid out where the drag has it.
    fn laid(&self) -> Option<&Rc<Laid>> {
        self.dragged.as_ref().map(|dragged| &dragged.laid).or_else(|| self.kept())
    }

    fn paint_ink(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        if let Some(laid) = self.laid() {
            at.paint_preview(painter, &laid.marks, Vec2::ZERO, colour);
        }
    }

    /// The box its text takes where the drag has it, for tests of what the drag shows.
    #[cfg(test)]
    pub(super) fn shown(&self) -> Option<Aabb2> {
        self.laid().map(|laid| laid.text_box)
    }
}

impl std::fmt::Debug for NoteBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let dragged = self.dragged.as_ref().map(|dragged| (dragged.side, dragged.width_mm));
        f.debug_struct("NoteBox").field("id", &self.id).field("drawn", &self.drawn).field("dragged", &dragged).finish_non_exhaustive()
    }
}

/// The same note with the same side at the same width: how it is laid out follows from them.
impl PartialEq for NoteBox {
    fn eq(&self, other: &NoteBox) -> bool {
        let dragged = |set: &NoteBox| set.dragged.as_ref().map(|dragged| (dragged.side, dragged.width_mm));
        self.id == other.id && self.drawn == other.drawn && dragged(self) == dragged(other)
    }
}

impl GripSet for NoteBox {
    type Grip = NoteSide;

    fn command(&self) -> &'static str {
        EDIT
    }

    fn object(&self) -> u64 {
        self.id
    }

    /// The left and the right middle of its box. None on a box too narrow on screen to leave its
    /// middle free of them: a drag there moves the note.
    fn handles(&self, at: OnScreen) -> Vec<Handle<NoteSide>> {
        let [left, right] = self.sides();
        if self.dragged.is_none() && (right - left) * at.scale < 3.0 * f64::from(GRAB_PX) {
            return Vec::new();
        }
        let y = self.drawn.center().y;
        let handle = |grip, x, name: &str| Handle { grip, at: Vec2::new(x, y), look: Look::Square, name: name.into() };
        vec![handle(NoteSide::Left, left, "note_left"), handle(NoteSide::Right, right, "note_right")]
    }

    /// A press on the text itself moves the note, as an unselected one does: no grip takes it.
    fn off_handle(&self, _: OnScreen, _: Pos2) -> Option<NoteSide> {
        None
    }

    fn pressed(mut self, app: &SolveApp) -> NoteBox {
        self.ready = NoteDrag::new(&app.session, self.id).ok().and_then(|drag| Some(Rc::new(Ready { kept: lay(&drag, None)?, drag })));
        self
    }

    fn reshape(&self, grip: NoteSide, press: Vec2, by: Vec2, held: Modifiers) -> NoteBox {
        self.reshape_on(self, grip, press, by, held)
    }

    /// Laid out again only when the width it wraps to changes; a width it can't be laid out at leaves
    /// it where it was.
    fn reshape_on(&self, last: &NoteBox, side: NoteSide, _: Vec2, by: Vec2, _: Modifiers) -> NoteBox {
        let out = match side {
            NoteSide::Left => -by.x,
            NoteSide::Right => by.x,
        };
        let width = self.ready.as_ref().and_then(|ready| Some((ready, ready.drag.width_dragged(out)?)));
        let dragged = width.and_then(|(ready, width_mm)| match &last.dragged {
            Some(shown) if shown.side == side && shown.width_mm == width_mm => Some(shown.clone()),
            shown => lay(&ready.drag, Some((side, width_mm))).map(|laid| Dragged { side, width_mm, laid }).or_else(|| shown.clone()),
        });
        NoteBox { dragged, ..self.clone() }
    }

    /// The width, and the note's place when it moved to hold the box's other side.
    fn release(&self) -> Result<Value, String> {
        // Only a changed shape is released ([`super::grips`]), and a change has its side.
        let Some(dragged) = &self.dragged else { return Ok(json!({"note": encode(self.id), "set": {}})) };
        let mut set = json!({"wrap_mm": dragged.width_mm});
        if self.kept().is_some_and(|kept| kept.at != dragged.laid.at) {
            set["at"] = json!(dragged.laid.at);
        }
        Ok(json!({"note": encode(self.id), "set": set}))
    }

    /// The note as the release draws it, in a thin frame as wide as its lines may be.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        self.paint_ink(painter, at, colour);
        let [left, right] = self.sides();
        let text = self.laid().map_or(self.drawn, |laid| laid.text_box);
        let frame = Aabb2 { min: Vec2::new(left, text.min.y), max: Vec2::new(right, text.max.y) };
        painter.rect_stroke(at.rect(&frame), 0.0, Stroke::new(1.0, colour.gamma_multiply(0.45)), StrokeKind::Middle);
    }

    fn cursor(_: NoteSide) -> CursorIcon {
        CursorIcon::ResizeHorizontal
    }

    fn draws_itself(&self) -> bool {
        self.kept().is_some()
    }

    fn paint_let_go(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        self.paint_ink(painter, at, colour);
    }
}

/// A double-click at `screen` on a side grip of the note selected alone: its width goes, so each line
/// is as long as its text, in one `drawing.note.edit` (one undo step; none for a note with no width).
/// False when no such grip is there.
pub(super) fn fit_at(app: &mut SolveApp, at: OnScreen, sheet: Sheet, screen: Pos2) -> bool {
    let [Sel::Drawing { drawing, object }] = app.session.selection.as_slice() else { return false };
    let id = *object;
    if *drawing != sheet.drawing.id || kinds::grips(sheet.drawing, id) != Some(kinds::Grips::NoteSides) {
        return false;
    }
    if NoteBox::of(sheet, id).and_then(|set| grip_at(&set, at, screen)).is_none() {
        return false;
    }
    if sheet.drawing.notes.by_id(id).is_some_and(|note| note.wrap_mm.is_some())
        && let Err(error) = app.run(EDIT, json!({"note": encode(id), "set": {"wrap_mm": null}}))
    {
        app.set_status(error, true);
    }
    true
}

/// Counts the layouts a drag asks for on this thread, for tests of when it lays out.
#[cfg(test)]
pub(super) mod layouts {
    use std::cell::Cell;

    thread_local! {
        static LAID: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        LAID.with(|laid| laid.set(laid.get() + 1));
    }

    /// The layouts asked for since the last ask.
    pub(in crate::drawing_sheet_page) fn take() -> usize {
        LAID.with(|laid| laid.replace(0))
    }
}
