//! Bend notes on the model (RFC 0025 §4.6): each saved bend note drawn at its bend, its text read
//! from the bend (`Document::bend_note_shown`), so it always says what the part does. Nothing here
//! is saved: where it stands is the record's (`BendNote.at`, `bend_note.place`).
//!
//! - The leader runs from the label to the middle of the bend on its inner face.
//! - The label faces the screen and keeps its size at any zoom, as notes and weld symbols do; by
//!   default it sits up and to the right of the bend.
//! - A note whose bend is gone stays where it was last drawn in this design, marked lost (✕).
//!   One already lost when its design opened has never been drawn, so it has no place to stay:
//!   it is not drawn, and its browser row names it as a lost bend note.
//! - A note whose bend's flange is suppressed is listed faded and not drawn, as a suppressed
//!   weld's symbol is, and comes back with it.
//! - The Annotations folder's Bend Notes kind (its menu, and the group's eye) shows or hides them
//!   all; a note's own `hidden` hides it alone, and a note on an annotation plane (the one that
//!   sees its bend end-on, `Document::bend_note_plane`) hides with that plane. They stay out of
//!   the way while a sketch is edited.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::{Align2, FontId, Stroke, vec2};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::model_ref::Status;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// The type filter's kind for bend notes, beside dimensions, frames, datums, notes and welds.
pub(crate) const BENDS: &str = "bends";

/// Where the label sits from the bend by default, screen points: right, then up.
const LABEL_OUT: f32 = 30.0;
const LABEL_UP: f32 = 24.0;

/// One bend note as the view draws it.
#[derive(Clone, Debug)]
pub(crate) struct Shown {
    pub(crate) id: ObjectId,
    /// The bend's note (`B1 UP 90° R1`), as last read when its bend is no longer found.
    pub(crate) text: Option<String>,
    /// Its bend is no longer found: drawn where it last was, marked ✕.
    pub(crate) lost: bool,
    /// Its bend is suppressed: listed, not drawn.
    pub(crate) suppressed: bool,
    /// Where it points (design coordinates): the bend now, else where it last was.
    anchor: Option<Vec3>,
    /// The label's offset from the anchor (mm), when the user placed it.
    at: Option<Vec3>,
    /// It is hidden itself, or with its annotation plane.
    pub(crate) hidden: bool,
}

impl Shown {
    /// It is not drawn whatever the group's eye says: its row reads faded.
    pub(crate) fn faded(&self) -> bool {
        self.hidden || self.suppressed
    }
}

thread_local! {
    /// The notes as last worked out, keyed by the design and the model they were worked out on
    /// (held weakly so that no other takes their place in memory).
    static WORKED: RefCell<Option<(Weak<Document>, Weak<ModelState>, Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// Where each note's bend last was and what it said, by its design (session uid; note ids
    /// are per design) and note id, so a note whose bend goes stays there, lost.
    static LAST: RefCell<BTreeMap<(u64, ObjectId), (Vec3, String)>> = const { RefCell::new(BTreeMap::new()) };
    /// Where each label was drawn last (screen): its id and box, for tests and scripts.
    static DRAWN: RefCell<Vec<(ObjectId, egui::Rect)>> = const { RefCell::new(Vec::new()) };
}

/// The design's bend notes, each with its bend's text and place as the model has them now.
pub(crate) fn worked(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let key = (Arc::downgrade(doc), Arc::downgrade(&state));
    if let Some(hit) = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1)).map(|(_, _, w)| w.clone())) {
        return hit;
    }
    let shown: Vec<Shown> = doc
        .bend_notes
        .iter()
        .map(|note| {
            let now = doc.bend_note_shown(&app.session.model, note);
            let suppressed = matches!(now, Err(Status::Suppressed));
            // Whatever else keeps it from its bend: gone, or not to be told from others.
            let lost = !suppressed && !matches!(now, Ok(_) | Err(Status::Ok | Status::Overridden));
            let key = (app.session.uid, note.id);
            let last = LAST.with(|last| {
                let mut last = last.borrow_mut();
                if let Ok(b) = now {
                    last.insert(key, (b.anchor, b.text));
                }
                last.get(&key).cloned()
            });
            let (anchor, text) = last.map_or((None, None), |(a, t)| (Some(a), Some(t)));
            // A note on an annotation plane hides with its plane.
            let plane_hidden = note.plane.is_some_and(|p| doc.annotations.planes.iter().any(|a| a.id == p && a.hidden));
            Shown { id: note.id, text, lost, suppressed, anchor, at: note.at, hidden: note.hidden || plane_hidden }
        })
        .collect();
    let shown = Arc::new(shown);
    WORKED.with(|c| *c.borrow_mut() = Some((key.0, key.1, shown.clone())));
    shown
}

/// Whether the view draws bend notes: the root's Annotations folder and its Bend Notes kind are
/// shown.
pub(crate) fn shown(app: &SolveApp) -> bool {
    use crate::model_annotations::{folder_key, kind_key};
    !app.session.folder_hidden(&folder_key(0)) && !app.session.folder_hidden(&kind_key(0, BENDS))
}

/// Where bend note `id`'s label was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_rect(id: u64) -> Option<egui::Rect> {
    let id = ObjectId::numbered(id);
    DRAWN.with(|d| d.borrow().iter().find(|(drawn, _)| *drawn == id).map(|(_, rect)| *rect))
}

/// Each bend note at its bend: the leader from the label to the bend, and the label.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    DRAWN.with(|d| d.borrow_mut().clear());
    if app.session.doc.bend_notes.is_empty() || crate::sketch_view::active_sketch(app).is_some() || !shown(app) {
        return;
    }
    let t = Tokens::get();
    let font = FontId::proportional(t.font_body);
    for note in worked(app).iter().filter(|n| !n.faded()) {
        let Some(anchor) = note.anchor else { continue };
        let Some(bend) = proj.to_screen(anchor) else { continue };
        let at = match note.at {
            Some(offset) => proj.to_screen(anchor + offset),
            None => Some(bend + vec2(LABEL_OUT, -LABEL_UP)),
        };
        let Some(at) = at else { continue };
        // A lost one in the warning colour, as a lost frame or datum (D26).
        let ink = if note.lost { t.warning } else { t.text };
        painter.line_segment([at, bend], Stroke::new(1.0, ink));
        painter.circle_filled(bend, 2.0, ink);
        let galley = painter.layout_no_wrap(note.text.clone().unwrap_or_default(), font.clone(), ink);
        let rect = Align2::LEFT_BOTTOM.anchor_size(at, galley.size()).expand(3.0);
        painter.rect_filled(rect, 2.0, t.panel);
        painter.galley(rect.min + vec2(3.0, 3.0), galley, ink);
        if note.lost {
            // ✕ by the label's top-right corner, as a lost frame or datum shows it.
            let c = rect.right_top() + vec2(8.0, -2.0);
            let r = 4.0;
            let stroke = Stroke::new(1.8, ink);
            painter.line_segment([c + vec2(-r, -r), c + vec2(r, r)], stroke);
            painter.line_segment([c + vec2(-r, r), c + vec2(r, -r)], stroke);
        }
        DRAWN.with(|d| d.borrow_mut().push((note.id, rect)));
        crate::scenario::publish_target(&format!("bend_note:{}", note.id), rect);
    }
}
