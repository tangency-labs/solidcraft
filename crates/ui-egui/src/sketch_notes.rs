//! Notes on sketch curves and points in the view: Sketch Note writes on the one selected, resting
//! the pointer on something with a note shows it, and selecting it opens the note in a box beside
//! it, where a click edits the text. `inspect.sketch_notes` marks everything that has one. The work
//! is the engine's `sketch.note.set` and `sketch.note.delete`, one undo step each.

use std::hash::{Hash, Hasher};

use cad_values::Vec3;
use egui::{Pos2, Rect, Stroke, pos2, vec2};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::cmd::sketch_note;
use solidcraft_engine::doc::notes::{MAX_NOTE_CHARS, NoteColor};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::point_along;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{Container, Surface};
use crate::viewport::{Hit, NOTE_WRAP_WIDTH, Proj};

/// The box open in the view: whose note it is, and its text as typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    /// The design it was opened in: another one's sketch of the same id is not it.
    owner: u64,
    sketch: u64,
    entity: String,
    text: String,
    /// The text is being typed: until then the box follows the note.
    typing: bool,
    /// The field takes the keyboard when it is next drawn.
    focus: bool,
}

/// The sketch and the id of what `sel` names, when notes can be written on it.
fn entity_of(app: &SolveApp, sel: &Sel) -> Option<(u64, String)> {
    let active = app.session.active_sketch;
    let (sketch, id) = match sel {
        Sel::SketchCurve { id, sketch } => (sketch.or(active)?, id.as_str()),
        Sel::SketchPoint { .. } => (active?, crate::sketch_modify_ui::point_id(&app.session, sel)?),
        Sel::ExternalSketchCurve { sketch, id } | Sel::ExternalSketchPoint { sketch, id } => (*sketch, id.as_str()),
        _ => return None,
    };
    let feature = app.session.doc.feature(sketch)?;
    let kind = sketch_note::kind(app.session.doc.sketch(feature.id).ok()?, id);
    kind.filter(|_| !app.session.sheet_sketching()).map(|_| (sketch, id.to_string()))
}

/// The one curve or point selected.
pub(crate) fn selected(app: &SolveApp) -> Option<(u64, String)> {
    let [sel] = app.session.selection.as_slice() else { return None };
    entity_of(app, sel)
}

/// The note on a curve or point, read from the design: a note evaluates nothing, so the solved
/// sketch may not have it yet.
pub(crate) fn note<'a>(app: &'a SolveApp, sketch: u64, entity: &str) -> Option<&'a str> {
    app.session.doc.sketch(sketch).ok()?.notes.get(entity).map(String::as_str)
}

/// The ids to mark in `sketch`, while `inspect.sketch_notes` is on.
pub(crate) fn marked(app: &SolveApp, sketch: u64) -> Option<&std::collections::BTreeMap<String, String>> {
    let notes = app.session.sketch_notes.then(|| app.session.doc.sketch(sketch).ok()).flatten().map(|sk| &sk.notes)?;
    (!notes.is_empty()).then_some(notes)
}

/// What the marks in the sketch scene depend on, for its key.
pub(crate) fn hash_marks(app: &SolveApp, h: &mut impl Hasher) {
    app.session.sketch_notes.hash(h);
    if app.session.sketch_notes {
        for feature in &app.session.doc.features {
            if let Some(notes) = marked(app, feature.id) {
                feature.id.hash(h);
                notes.keys().for_each(|id| id.hash(h));
            }
        }
    }
}

/// Sketch Note, from the ribbon, a menu or a key: the box opens on what is selected.
pub(crate) fn start(app: &mut SolveApp) {
    let Some((sketch, entity)) = selected(app) else {
        app.set_status(tr!(app, "ui.sketch_note.select_first").to_owned(), true);
        return;
    };
    let text = note(app, sketch, &entity).unwrap_or_default().to_owned();
    app.viewport.sketch_note = Some(Open { owner: app.session.uid, sketch, entity, text, typing: true, focus: true });
}

/// The sketch was cancelled: what was being typed on it goes with its other changes.
pub(crate) fn cancelled(app: &mut SolveApp, sketch: Option<u64>) {
    let owner = app.session.uid;
    app.viewport.sketch_note.take_if(|open| open.owner == owner && Some(open.sketch) == sketch);
}

/// Keep what was typed: a new or changed text is the note, an emptied one deletes it. False when
/// it was refused.
fn keep(app: &mut SolveApp, open: &Open) -> bool {
    if !open.typing || open.owner != app.session.uid {
        return true;
    }
    let before = note(app, open.sketch, &open.entity);
    let text = open.text.trim();
    let mut params = json!({"sketch": open.sketch, "entity": open.entity});
    let done = match before {
        None if text.is_empty() => return true,
        Some(_) if text.is_empty() => app.run("sketch.note.delete", params),
        before if before == Some(text) => return true,
        _ => {
            params["text"] = json!(text);
            app.run(sketch_note::WRITE, params)
        }
    };
    match done {
        Ok(_) => true,
        Err(why) => {
            app.set_status(why, true);
            false
        }
    }
}

/// The note under the pointer, while nothing else is being done and its box is not open. The
/// cursor's coordinates give way to it: they stand in the same place.
pub(crate) fn pointed(app: &SolveApp) -> Option<&str> {
    let (Hit::SketchCurve { sketch, id, .. } | Hit::SketchPoint { sketch, id, .. }) = app.viewport.hover.as_ref()? else { return None };
    let open = app.viewport.sketch_note.as_ref().is_some_and(|open| open.sketch == *sketch && open.entity == *id);
    if open || app.tool.is_some() || app.dialog.is_some() { None } else { note(app, *sketch, id) }
}

/// While the pointer rests on a curve or point with a note, the note.
pub(crate) fn tooltip(app: &SolveApp, response: &egui::Response) {
    if let Some(text) = pointed(app) {
        crate::ui_kit::Container::pointer_tooltip_ui(response, |ui| {
            ui.label(text);
        });
    }
}

/// Where the box stands: above the geometry as a model note's does, below it when the ribbon or a
/// panel covers that place only.
fn box_pos(app: &SolveApp, at: Pos2, size: egui::Vec2) -> Pos2 {
    let pos = crate::model_notes::editor_pos(app, at, size);
    let below = pos2(pos.x, at.y + 14.0);
    let panels = crate::shell::covered_rects(app);
    let clear = |pos| !panels.iter().any(|panel| panel.intersects(Rect::from_min_size(pos, size)));
    if !clear(pos) && clear(below) { below } else { pos }
}

/// How many steps along a curve are tried for a place in sight.
const STEPS: u32 = 64;

/// Where the box points: the middle of the curve, or the point. With that out of sight, the first
/// place along the curve that is in sight, and while a note is typed the edge of the view nearest
/// to the middle, so that the box never leaves with the text.
fn anchor(app: &SolveApp, open: &Open, proj: &Proj) -> Option<Pos2> {
    let state = crate::open_meshing::shown_world(app);
    let solved = state.sketch(open.sketch)?;
    let sk = &solved.sketch;
    if let Some(wire) = sk.wires.iter().find(|w| w.id == open.entity) {
        return place(open, proj, *wire.pts.get(wire.pts.len() / 2)?, wire.pts.iter().copied());
    }
    let world = |at| solved.plane.to_world(at);
    let Some(curve) = sk.curve_index(&open.entity) else {
        let at = sk.resolve_point(&open.entity).and_then(|i| sk.point(i))?;
        return place(open, proj, world(at), std::iter::empty());
    };
    let along = (0..=STEPS).filter_map(|k| point_along(sk, curve, f64::from(k) / f64::from(STEPS)));
    place(open, proj, world(point_along(sk, curve, 0.5)?), along.map(world))
}

/// [`anchor`]'s choice between `middle` and the places `along` the curve.
fn place(open: &Open, proj: &Proj, middle: Vec3, along: impl Iterator<Item = Vec3>) -> Option<Pos2> {
    let middle = proj.to_screen(middle);
    let seen = |at: &Pos2| proj.rect.contains(*at);
    let edge = || middle.map_or(proj.rect.center(), |at| proj.rect.clamp(at));
    middle.filter(seen).or_else(|| along.filter_map(|at| proj.to_screen(at)).find(seen)).or_else(|| open.typing.then(edge))
}

/// Each frame: the box follows the selection. Enter, a click elsewhere or another selection keeps
/// what was typed, Shift+Enter starts a new line and Esc leaves the note as it was. With several
/// views it is in the focused one, once: a second field would take each letter typed again.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    if app.viewport.card {
        return;
    }
    let picked = selected(app).filter(|_| app.tool.is_none() && app.dialog.is_none());
    let same = |open: &Open| picked.as_ref().is_some_and(|(sketch, entity)| open.sketch == *sketch && open.entity == *entity);
    if let Some(left) = app.viewport.sketch_note.take_if(|open| open.owner != app.session.uid || !same(open)) {
        keep(app, &left);
    }
    let Some((sketch, entity)) = picked else { return };
    let kept = note(app, sketch, &entity).map(str::to_owned);
    let mut open = match (app.viewport.sketch_note.take(), &kept) {
        (Some(open), _) if open.typing => open,
        (_, Some(text)) => Open { owner: app.session.uid, sketch, entity, text: text.clone(), typing: false, focus: false },
        _ => return,
    };
    if crate::viewport::sketch_dragging(app) || crate::dim_view::editing() {
        app.viewport.sketch_note = Some(open);
        return;
    }
    let Some(at) = anchor(app, &open, proj) else {
        app.viewport.sketch_note = Some(open);
        return;
    };
    let t = Tokens::get();
    let look = crate::model_notes::look(Some(NoteColor::Yellow), &t);
    let ctx = ui.ctx().clone();
    let (area, field) = (egui::Id::unique("sc_sketch_note"), egui::Id::unique("sc_sketch_note_text"));
    let size = ctx.memory(|m| m.area_rect(area)).map(|r| r.size()).filter(|s| s.is_finite()).unwrap_or(vec2(NOTE_WRAP_WIDTH, 32.0));
    let pos = box_pos(app, at, size);
    let corner = vec2(if pos.x < at.x { size.x - 6.0 } else { 6.0 }, if pos.y < at.y { size.y - 4.0 } else { 4.0 });
    painter.line_segment([at, pos + corner], Stroke::new(1.0, t.sketch_note));
    let max_height = app.viewport.rect.map_or(240.0, |r| r.height() * 0.4);
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let focused = ctx.memory(|m| m.has_focus(field));
    let (mut enter, mut left) = (false, false);
    Container::new(&ctx, Surface::Canvas).area(area).fixed_pos(pos).order(egui::Order::Background).show(&ctx, |ui| {
        let frame = Container::popup_frame(ui.style()).fill(look.map_or(t.dialog_body, |(fill, _)| fill)).inner_margin(t.space_4);
        Container::show_backing(ui, frame, |ui| {
            let (response, pressed) = crate::ui_kit::note_field(ui, field, &mut open.text, "ui.sketch_note.hint", look, NOTE_WRAP_WIDTH, max_height);
            if std::mem::take(&mut open.focus) {
                response.request_focus();
            }
            // No more than a note holds: a longer one would be refused when it is kept.
            if let Some((end, _)) = open.text.char_indices().nth(MAX_NOTE_CHARS) {
                open.text.truncate(end);
            }
            // The field's own focus: `Response::has_focus` is also false while the window has none,
            // and what is typed then (by an agent, say) would be lost.
            open.typing |= ui.memory(|m| m.has_focus(field));
            left = response.lost_focus();
            enter = pressed;
            crate::scenario::publish_rect("viewport:sketch_note", response.rect);
        });
    });
    if escape && (focused || left) {
        // The note as it was; the next Esc is the sketch's.
        app.esc_handled = true;
        open.typing = false;
        ctx.memory_mut(|m| m.surrender_focus(field));
        app.viewport.sketch_note = kept.map(|text| Open { text, ..open });
    } else if enter || left {
        ctx.memory_mut(|m| m.surrender_focus(field));
        if !keep(app, &open) {
            // Refused: the text stays to be changed.
            open.focus = enter;
            app.viewport.sketch_note = Some(open);
        }
    } else {
        app.viewport.sketch_note = Some(open);
    }
}

#[cfg(test)]
#[path = "sketch_notes_tests.rs"]
mod tests;
