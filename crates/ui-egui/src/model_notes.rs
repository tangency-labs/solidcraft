//! Notes in the model workspace (#1631): Add Note anchors a note at a point picked on the model
//! and takes its text in a box at the callout; a double-click on a callout edits its text there;
//! a callout is picked, hidden and deleted in the view like the rest of the model. The work is the
//! note commands (`note.add`, `note.update`, `note.delete`), each one undo step. A script, an
//! agent or the command line still runs `note.add` with its parameters and never sees this tool.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use egui::{Pos2, Rect, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::notes::{LinkState, Note, NoteColor, NotePlace};
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Kind, tool_body::ToolBody};
use crate::selection::{self, SelInput};
use crate::tool_form::Field;
use crate::ui_kit::{Container, Surface};
use crate::viewport::{Hit, Proj};

/// The command the tool runs, and the id its ribbon button and the command search start.
pub(crate) const ADD: &str = "note.add";

/// What Add Note's Point takes: a place on a face, a point on an edge, a vertex, the origin, and
/// the snap points a hovered edge or face wakes.
const POINT: selection::Accept = selection::FACES | selection::EDGES | selection::VERTICES | selection::ORIGIN | selection::SNAP_POINTS;

/// The note being written in the Add Note tool, or edited after a double-click on its callout.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /// The note whose text is edited; `None` while a new one is written.
    pub note: Option<ObjectId>,
    /// The exact point the note is anchored at. A picked edge records its middle as the pick;
    /// the note goes where the edge was clicked, so the point clicked is kept here.
    pub anchor: Option<[f64; 3]>,
    /// The pick in Point that `anchor` was taken with: a new or cleared pick lets it go.
    pub picked: Option<Sel>,
    /// The text as typed.
    pub text: String,
    /// Part of the requirements (#36559): an instruction for whoever makes the part. Off for a
    /// new note, which is personal.
    pub requirement: bool,
    /// The colour its callout is filled with, when it has one.
    pub color: Option<NoteColor>,
    /// The colour the edited note had when the edit began: only a choice made since is sent.
    pub color_before: Option<NoteColor>,
}

/// The fill and the text colour of a note with a colour, in its callout and in the box its text is
/// typed in; `None` for a note without one, which keeps the theme's own.
pub(crate) fn look(color: Option<NoteColor>, t: &Tokens) -> Option<(egui::Color32, egui::Color32)> {
    let [r, g, b] = color?.hue();
    Some(solidcraft_theme::tinted(t.panel, egui::Color32::from_rgb(r, g, b)))
}

/// The notes in the view between frames: the callout selected (in the design open when it was
/// picked) and the one under the pointer, and where each visible callout was drawn last, per view
/// tile (for clicks and the right-click menu).
#[derive(Default)]
pub(crate) struct State {
    pub(crate) selected: Option<ObjectId>,
    /// The session the selected note belongs to: another design's note of the same id is not it.
    owner: u64,
    pub(crate) hovered: Option<ObjectId>,
    /// (tile, note, callout box), screen space.
    drawn: Vec<(Rect, ObjectId, Rect)>,
}

/// Where each linked note was found, for the design and the model it was worked out from (by
/// identity, held weakly so that no other takes their place in memory).
type Places = (Weak<Document>, Weak<ModelState>, Rc<HashMap<ObjectId, NotePlace>>);

thread_local! {
    static PLACES: RefCell<Option<Places>> = const { RefCell::new(None) };
}

/// Where `note` stands with the model now, and how its link does. Worked out again only when the
/// design or the model changed: every tile asks each frame.
pub(crate) fn place(app: &SolveApp, note: &Note) -> NotePlace {
    let unlinked = NotePlace { anchor: note.anchor, state: LinkState::Ok };
    if note.link.is_none() {
        return unlinked;
    }
    let (doc, model) = (&app.session.doc, &app.session.model);
    let key = (Arc::downgrade(doc), Arc::downgrade(&model.state()));
    let known = PLACES.with(|c| c.borrow().as_ref().filter(|(d, s, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1)).map(|(.., places)| places.clone()));
    let places = known.unwrap_or_else(|| {
        let places: Rc<HashMap<_, _>> = Rc::new(doc.notes.iter().map(|n| n.id).zip(doc.note_places(model)).collect());
        PLACES.with(|c| *c.borrow_mut() = Some((key.0, key.1, places.clone())));
        places
    });
    places.get(&note.id).cloned().unwrap_or(unlinked)
}

/// The Add Note tool: one pick for the point, then the text at the callout.
pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == ADD).then(|| (Kind::Note(Draft::default()), vec![SelInput::new("ui.note_point", POINT, false).tip("ui.note_point_tip")]))
}

/// Add Note Here (the view's right-click menu): the tool, with its anchor at `at`, the exact point
/// under the right-click, so the text box opens there at once.
pub(crate) fn start_at(app: &mut SolveApp, at: [f64; 3]) {
    app.start(ADD);
    if let Some(d) = app.dialog.as_mut() {
        let first = d.inputs.first().and_then(|i| i.items.first()).cloned();
        if let Kind::Note(k) = &mut d.kind {
            k.anchor = Some(at);
            k.picked = first;
        }
    }
}

/// Edit a note's text and colour in place, in the box at its callout (a double-click on it, or Edit Note).
pub(crate) fn edit(app: &mut SolveApp, note: ObjectId) {
    let Some(n) = app.session.doc.notes.iter().find(|n| n.id == note) else { return };
    let at = place(app, n).anchor;
    let (anchor, text, color, requirement) = ([at.x, at.y, at.z], n.text.clone(), n.color, n.requirement);
    select(app, Some(note));
    app.start(ADD);
    if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Note(_))) {
        // The point stays where it is: only the text, the colour and the requirement switch are edited.
        d.inputs.clear();
        d.active = 0;
        d.kind = Kind::Note(Draft { note: Some(note), anchor: Some(anchor), picked: None, text, color, color_before: color, requirement });
    }
}

/// The point a pick stands for.
fn point_of(app: &SolveApp, sel: &Sel) -> Option<[f64; 3]> {
    let p = match sel {
        Sel::Face { point, .. } | Sel::Edge { point, .. } | Sel::Vertex { point, .. } => *point,
        Sel::ConstructionPoint { feature: Some(id), .. } => {
            solidcraft_engine::view::construction_points(&app.session).into_iter().find(|(f, ..)| f == id).map(|(_, _, p)| p)?
        }
        Sel::ConstructionPoint { name, .. } => app
            .session
            .origin_point(name)
            .or_else(|| solidcraft_engine::view::construction_points(&app.session).into_iter().find(|(_, n, _)| n == name).map(|(_, _, p)| p))?,
        _ => return None,
    };
    finite([p.x, p.y, p.z])
}

/// `p` when all three coordinates are finite.
fn finite(p: [f64; 3]) -> Option<[f64; 3]> {
    p.iter().all(|v| v.is_finite()).then_some(p)
}

/// Where the note is anchored: the note's own point while its text is edited; the point clicked
/// for the pick in Point; else the point that pick stands for (a face selected before the tool
/// started). A cleared Point has none, unless the point was given with no pick (Add Note Here
/// over empty Point).
fn anchor(app: &SolveApp, k: &Draft, inputs: &[SelInput]) -> Option<[f64; 3]> {
    if k.note.is_some() {
        return k.anchor;
    }
    match selection::items(inputs, 0).first() {
        Some(sel) if k.picked.as_ref() == Some(sel) => k.anchor,
        Some(sel) => point_of(app, sel),
        None => k.anchor.filter(|_| k.picked.is_none()),
    }
}

/// A pick into Add Note's Point: the note goes at the point clicked.
pub(crate) fn picked(d: &mut crate::dialogs::Dialog, hit: &Hit) {
    let first = d.inputs.first().and_then(|i| i.items.first()).cloned();
    if let Kind::Note(k) = &mut d.kind
        && k.note.is_none()
        && let Some(first) = first
    {
        k.anchor = match hit {
            Hit::Face { point, .. } | Hit::Edge { point, .. } | Hit::Vertex { point, .. } => finite([point.x, point.y, point.z]),
            _ => None,
        };
        k.picked = Some(first);
    }
}

/// The tool's panel: what to do next, the note's colour, and whether it is part of the requirements.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Draft, inputs: &[SelInput]) -> bool {
    let hint = if k.note.is_none() && anchor(app, k, inputs).is_none() { tr!(app, "ui.note_pick_hint") } else { tr!(app, "ui.note_type_hint") };
    let label = |c: NoteColor| match c {
        NoteColor::Red => tr!(app, "ui.note_color_red"),
        NoteColor::Orange => tr!(app, "ui.note_color_orange"),
        NoteColor::Yellow => tr!(app, "ui.note_color_yellow"),
        NoteColor::Green => tr!(app, "ui.note_color_green"),
        NoteColor::Blue => tr!(app, "ui.note_color_blue"),
        NoteColor::Purple => tr!(app, "ui.note_color_purple"),
    };
    let labels: Vec<&str> = std::iter::once(tr!(app, "ui.note_color_default")).chain(NoteColor::ALL.map(label)).collect();
    // The first choice is no colour; the others follow in `NoteColor::ALL`'s order.
    let mut chosen = k.color.and_then(|c| NoteColor::ALL.iter().position(|x| *x == c)).map_or(0, |i| i + 1);
    host.show([
        Field::hint("note_hint", hint),
        Field::choice("note_color", tr!(app, "ui.note_color"), &mut chosen, &labels).with_help(tr!(app, "ui.note_color_tip")),
        Field::toggle("note_requirement", tr!(app, "ui.note_requirement"), &mut k.requirement)
            .with_help(tr!(app, "ui.note_requirement_tip"))
            .target("dialog:note_requirement"),
    ]);
    k.color = chosen.checked_sub(1).and_then(|i| NoteColor::ALL.get(i)).copied();
    false
}

/// The command OK runs: `note.add` at the anchor, or `note.update` with the new text and, when
/// they were changed, the colour and the requirement flag.
pub fn commands(app: &SolveApp, k: &Draft, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let text = k.text.trim();
    if let Some(note) = k.note {
        if text.is_empty() {
            return Err(tr!(app, "ui.note_type_first").into());
        }
        let mut params = json!({"note": note, "text": text});
        if k.color != k.color_before {
            params["color"] = json!(k.color.map_or("default", NoteColor::name));
        }
        if app.session.doc.notes.iter().any(|n| n.id == note && n.requirement != k.requirement) {
            params["requirement"] = json!(k.requirement);
        }
        return Ok(vec![("note.update".into(), params)]);
    }
    let Some(at) = anchor(app, k, inputs) else { return Err(tr!(app, "ui.note_pick_first").into()) };
    if text.is_empty() {
        return Err(tr!(app, "ui.note_type_first").into());
    }
    // Linked to the corner, edge or face it lies on, so it follows the model (#34414).
    let mut params = json!({"anchor": at, "text": text, "link": true});
    // In Annotate mode, the note lies on the mode's plane, and is its component's.
    if let Some(plane) = app.session.annotation_plane_active() {
        params["plane"] = json!(plane);
    }
    if k.requirement {
        params["requirement"] = json!(true);
    }
    if let Some(color) = k.color {
        params["color"] = json!(color.name());
    }
    Ok(vec![(ADD.into(), params)])
}

/// The note whose callout is drawn at `p` (screen), the top one where callouts overlap.
pub(crate) fn callout_at(app: &SolveApp, p: Pos2) -> Option<ObjectId> {
    app.viewport.notes.drawn.iter().rev().find(|(tile, _, rect)| tile.contains(p) && rect.contains(p)).map(|(_, id, _)| *id)
}

/// A click in the view with no tool running: on a callout it selects that note (the rest of the
/// selection goes, as a click on a face replaces it), and a double-click edits its text. A
/// click elsewhere leaves the note selected only if it is the one clicked. True when the click
/// was on a callout.
pub(crate) fn click(app: &mut SolveApp, p: Pos2, double: bool) -> bool {
    let Some(note) = callout_at(app, p) else {
        app.viewport.notes.selected = None;
        return false;
    };
    if double {
        edit(app, note);
    } else {
        select(app, Some(note));
    }
    true
}

/// Delete with a note selected: the note goes, one undo step.
pub(crate) fn delete_selected(app: &mut SolveApp) -> bool {
    // While a note's text is typed, Delete belongs to the text: the note itself stays.
    if app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Note(_))) {
        return app.viewport.notes.selected.is_some();
    }
    if app.viewport.notes.owner != app.session.uid {
        app.viewport.notes.selected = None;
    }
    // A row picked in the Browser since, in a workspace with no model view to let the note go.
    if !app.tree.picked_components.is_empty() || !app.tree.picked_canvases.is_empty() || !app.tree.picked_joints.is_empty() {
        app.viewport.notes.selected = None;
    }
    let Some(note) = app.viewport.notes.selected.take() else { return false };
    if app.session.doc.notes.iter().any(|n| n.id == note)
        && let Err(why) = app.run("note.delete", json!({ "note": note }))
    {
        app.set_status(why, true);
    }
    true
}

/// Hide a note: it is kept with the design and no longer drawn.
pub(crate) fn hide(app: &mut SolveApp, note: ObjectId) {
    if app.viewport.notes.selected == Some(note) {
        app.viewport.notes.selected = None;
    }
    if let Err(why) = app.run("note.update", json!({ "note": note, "hidden": true })) {
        app.set_status(why, true);
    }
}

/// Delete a note (its right-click menu).
pub(crate) fn delete(app: &mut SolveApp, note: ObjectId) {
    select(app, Some(note));
    delete_selected(app);
}

/// The note edited in the open Add Note tool, whose own callout gives way to the text box.
pub(crate) fn editing(app: &SolveApp) -> Option<ObjectId> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Note(k)) => k.note,
        _ => None,
    }
}

/// Select the note `note` (or none): a note is picked on its own, as a body or a face is.
pub(crate) fn select(app: &mut SolveApp, note: Option<ObjectId>) {
    if note.is_some() && !app.session.selection.is_empty() {
        let _ = app.run("select.clear", json!({}));
    }
    // Rows picked in the Browser are no part of the selection: they go too, so Delete takes
    // what was picked last, and only that.
    if note.is_some() {
        app.tree.picked_components.clear();
        app.tree.picked_canvases.clear();
        app.tree.picked_joints.clear();
        app.tree.picked_links.clear();
        app.tree.picked_timeline_groups.clear();
    }
    app.viewport.notes.selected = note;
    app.viewport.notes.owner = app.session.uid;
}

/// Each frame: the callouts (and which is under the pointer), the selection kept in step with
/// the design, and the text box of the note being written.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>) {
    let callouts = crate::viewport::note_callouts(app, painter, proj);
    // This tile's callouts replace its own (and those of a tile laid out where it now is); the
    // other tiles keep theirs, so a click is tested against what its own tile drew.
    let tile = painter.clip_rect();
    app.viewport.notes.drawn.retain(|(other, ..)| !other.intersects(tile));
    app.viewport.notes.drawn.extend(callouts.iter().map(|c| (tile, c.id, c.text_rect.intersect(tile))));
    for c in &callouts {
        crate::scenario::publish_target(&format!("note:{}", c.id), c.text_rect);
    }
    app.viewport.notes.hovered = pointer.filter(|_| app.tool.is_none() && app.dialog.is_none()).and_then(|p| callout_at(app, p));
    // Something else selected, the note gone or hidden (undo, a script), or Esc: it is let go.
    let shown = |id: ObjectId| app.session.doc.notes.iter().any(|n| n.id == id && !n.hidden);
    if app.viewport.notes.selected.is_some_and(|id| !shown(id))
        || app.viewport.notes.owner != app.session.uid
        || !app.session.selection.is_empty()
        || !app.tree.picked_components.is_empty()
        || !app.tree.picked_canvases.is_empty()
        || !app.tree.picked_joints.is_empty()
        || (app.dialog.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)))
    {
        app.viewport.notes.selected = None;
    }
    crate::viewport::draw_notes(app, painter, proj);
    editor(app, ui, painter, proj);
}

/// Where the text box stands: up and to the right of the anchor, as the callout does; to its left
/// when the tool's panel lies there, so the box is never under it; and inside the view.
fn editor_pos(app: &SolveApp, at: Pos2, size: egui::Vec2) -> Pos2 {
    let right = at + vec2(14.0, -14.0 - size.y);
    let pos = match app.viewport.dialog_rect {
        Some(panel) if Rect::from_min_size(right, size).intersects(panel) => at + vec2(-14.0 - size.x, -14.0 - size.y),
        _ => right,
    };
    crate::dim_view::kept_in(pos, size, app.viewport.rect.filter(|r| r.is_finite() && r.is_positive()))
}

/// The box the note's text is typed in, at its callout: Enter adds the note (or saves the edit),
/// Shift+Enter starts a new line, Esc cancels the tool as it does every tool.
fn editor(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let Kind::Note(k) = &d.kind else { return };
    let Some(at) = anchor(app, k, &d.inputs).and_then(|at| proj.on_screen_at(at)) else { return };
    let mut text = k.text.clone();
    let t = Tokens::get();
    let look = look(k.color, &t);
    let ctx = ui.ctx().clone();
    let area = egui::Id::unique("sc_note_editor");
    let field = egui::Id::unique("sc_note_text");
    // Placed by the size it was drawn at last frame, so it grows upwards from the leader as the
    // callout does.
    let size = ctx.memory(|m| m.area_rect(area)).map(|r| r.size()).filter(|s| s.is_finite()).unwrap_or(vec2(crate::viewport::NOTE_WRAP_WIDTH, 32.0));
    let pos = editor_pos(app, at, size);
    let corner = if pos.x < at.x { pos + vec2(size.x - 6.0, size.y - 4.0) } else { pos + vec2(6.0, size.y - 4.0) };
    painter.line_segment([at, corner], Stroke::new(1.0, t.accent));
    painter.circle_filled(at, 3.0, t.accent);
    let mut enter = false;
    // A long note scrolls inside the box rather than running off the view.
    let max_height = app.viewport.rect.map_or(240.0, |r| r.height() * 0.4);
    Container::new(&ctx, Surface::Canvas).area(area).fixed_pos(pos).order(egui::Order::Background).show(&ctx, |ui| {
        let frame = Container::popup_frame(ui.style()).fill(look.map_or(t.dialog_body, |(fill, _)| fill)).inner_margin(t.space_4);
        Container::show_backing(ui, frame, |ui| {
            let (response, pressed) =
                crate::ui_kit::note_field(ui, field, &mut text, "ui.note_text_hint", look, crate::viewport::NOTE_WRAP_WIDTH, max_height);
            if !response.has_focus() && ui.memory(|m| m.focused().is_none()) {
                response.request_focus();
            }
            enter = pressed;
            crate::scenario::publish_rect("viewport:note_text", response.rect);
        });
    });
    if let Some(Kind::Note(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        k.text = text;
    }
    if enter {
        crate::dialogs::confirm(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_needs_its_point_and_text() {
        let h = crate::scenario::Harness::new();
        let app = &h.app;
        let inputs = start(app, ADD).map(|(_, inputs)| inputs).unwrap_or_default();
        let draft = |text: &str, anchor: Option<[f64; 3]>| Draft { note: None, anchor, text: text.into(), ..Draft::default() };
        assert!(commands(app, &draft("Check this", None), &inputs).is_err(), "no point picked yet");
        assert!(commands(app, &draft("  \n", Some([1.0, 2.0, 3.0])), &inputs).is_err(), "no text typed yet");
        let ok = commands(app, &draft("Check this\n", Some([1.0, 2.0, 3.0])), &inputs).unwrap_or_default();
        assert_eq!(ok, vec![(ADD.to_string(), json!({"anchor": [1.0, 2.0, 3.0], "text": "Check this", "link": true}))]);
        // The point clicked goes with its pick: a cleared Point has no anchor, another pick its own point.
        let face = |x: f64| {
            let mut sel = Sel::Face { body: "Block".into(), index: 0, point: Default::default() };
            if let Sel::Face { point, .. } = &mut sel {
                (point.x, point.z) = (x, 10.0);
            }
            sel
        };
        let clicked = Draft { note: None, anchor: Some([1.0, 0.0, 10.0]), picked: Some(face(1.0)), text: "Here".into(), ..Draft::default() };
        let mut inputs = inputs;
        assert!(commands(app, &clicked, &inputs).is_err(), "a cleared Point leaves no anchor");
        inputs[0].items = vec![face(5.0)];
        assert_eq!(commands(app, &clicked, &inputs).unwrap_or_default()[0].1["anchor"], json!([5.0, 0.0, 10.0]), "a new pick, its own point");
        inputs[0].items = vec![face(1.0)];
        assert_eq!(commands(app, &clicked, &inputs).unwrap_or_default()[0].1["anchor"], json!([1.0, 0.0, 10.0]));
        let edit = Draft { note: Some(ObjectId::numbered(7)), anchor: Some([0.0; 3]), text: "New text".into(), ..Draft::default() };
        assert_eq!(commands(app, &edit, &[]).unwrap_or_default(), vec![("note.update".to_string(), json!({"note": 7, "text": "New text"}))]);
        // Only a colour chosen in this edit is sent, so a change made elsewhere meanwhile stays.
        let (red, green) = (Some(NoteColor::Red), Some(NoteColor::Green));
        for (before, now, sent) in [(red, red, None), (red, green, Some("green")), (red, None, Some("default")), (None, green, Some("green"))] {
            let edit = Draft { color: now, color_before: before, ..edit.clone() };
            let params = commands(app, &edit, &[]).unwrap_or_default()[0].1.clone();
            assert_eq!(params.get("color").and_then(Value::as_str), sent, "{before:?} to {now:?}");
        }
    }
}
