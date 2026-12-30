//! A Single hole placed by distances from reference edges (#37). After the face pick the Hole
//! dialog takes up to two straight edges of that face (Reference 1 and 2), each with the hole
//! centre's distance from it (Distance 1 and 2). Picking an edge measures its distance from where
//! the hole is; typing a distance (in the dialog or in its box on the canvas) moves the hole
//! there; moving the hole by a pick or its marker with one edge picked keeps its distance and goes
//! along the edge, with two edges it goes anywhere and both distances follow (#6818). The canvas
//! shows each distance as a dimension from its edge to the hole's centre. OK sends the
//! edges and distances as `solid.hole`'s `references`, so the hole follows its edges when the
//! part changes; Edit Feature picks the edges again where they are now. A Cylinder takes the same
//! references for its base centre (#6380): its window picks the face it stands on (or takes the
//! one selected before it opened), then the edges.
//!
//! A circle or arc edge picked as Reference 1 (#18047) places the hole on its centre instead:
//! Distance 1 and Reference 2 make way for Offset X and Y (both 0 when it is picked, so the hole
//! jumps onto the centre), measured in the circle's frame
//! ([`solidcraft_engine::doc::hole_reference::circle_frame`]). Typing an offset moves the hole;
//! moving the hole measures the offsets again. OK sends it as `{circle, offset}`.

use cad_values::Vec3;
use egui::{Color32, Pos2, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::HoleReference;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::hole_reference::{CircleFrame, LineRef, ReferenceFrame, circle_frame_in, on_reference_face, reference_frame_in};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::targets::TARGETS;
use crate::dialogs::{Dialog, Kind};
use crate::place_gizmo::Freedom;
use crate::selection::{EDGES, FACES, PLANAR_FACES, SelInput, SelectionExt as _, VERTICES};
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

/// The reference edge inputs, after the face input.
pub(crate) const REFERENCES: [&str; 2] = ["Reference 1", "Reference 2"];
/// Each reference edge's distance row (and its box on the canvas).
pub(crate) const DISTANCES: [&str; 2] = ["Distance 1", "Distance 2"];
/// A reference circle's offset rows (#18047).
pub(crate) const OFFSETS: [&str; 2] = ["Offset X", "Offset Y"];

/// The distances typed for the reference edges, what they were last worked out for, the face's
/// frame for the picked edges, and the distance whose canvas box takes the keyboard next (a
/// newly picked edge's, so a number typed straight after the pick sets it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    pub distance: [String; 2],
    /// The model-space text each distance was measured from, while its field still shows the
    /// rounded form below.
    exact: [Option<String>; 2],
    /// The rounded text written into `distance` for that model value.
    shown: [Option<String>; 2],
    seen: Option<Seen>,
    /// `seen` as Edit Feature filled it from saved reference edges, all of them found: while it still holds, the
    /// feature goes back with the edges it was saved with ([`keeps_saved_edges`]).
    saved: Option<Seen>,
    frame: Option<Framed>,
    focus: Option<usize>,
    /// With a circle or arc as Reference 1 (#18047): the place's offset from its centre, X and Y.
    pub offset: [String; 2],
    /// The model-space text each offset was measured or saved as, while its field still shows
    /// the rounded form in `offset_shown`, as for the distances.
    offset_exact: [Option<String>; 2],
    offset_shown: [Option<String>; 2],
    circled: Option<Circled>,
    seen_circle: Option<SeenCircle>,
    /// The saved references of a feature that names the design's origin or an axis (#33236),
    /// which the reference inputs cannot show yet: OK sends them as they were while no reference
    /// is picked, so an edit leaves the placement as it was (#34880 review).
    kept: Vec<HoleReference>,
    /// Where `kept` put the hole when they were last read: a move of the placement away from
    /// it sets their values to the new place (#34880 review).
    kept_at: Option<Vec3>,
    /// The design's revision when `kept_at` was found: under a later one (a parameter of an
    /// offset changed) an unmoved placement goes where `kept` put the hole now (#34880 review).
    /// `None` after a sync whose references found no place, so the next one tries again, as
    /// the world may resolve them later without a new revision (#34880 review).
    kept_revision: Option<u64>,
    /// The saved edge names of `kept`, as the restore resolved them: a marker measured again
    /// finds each edge by its name, not by the point saved for it, which a parameter change may
    /// have moved off the edge (#34880 review).
    kept_names: Vec<String>,
    /// Where each kept reference's edge is shown in the world. `kept` holds the point to send,
    /// which for an edge found nowhere is the saved one, in its component's frame ([`as_saved`]):
    /// looked up from there, the edge would not be found again (#34880 review).
    kept_world: Vec<Vec3>,
    /// What decided the drill when `kept_at` was found ([`drill_input`]): a direction edit with
    /// the placement and the design unchanged changes the face and frame the references are
    /// measured on, so the marker is placed again (#34880 review).
    kept_drill: String,
}

#[cfg(test)]
impl Refs {
    /// The points the kept references hold for their edges, in order (the tests' view of them).
    pub(crate) fn kept_points(&self) -> Vec<Vec3> {
        self.kept.iter().map(|r| r.edge.0).collect()
    }
}

/// The circle frame found for Reference 1 (none when it is not a circle), and what it was found
/// for: the design's revision, the place, the edge and the bodies picked to measure on.
#[derive(Clone, Debug, PartialEq)]
struct Circled {
    revision: u64,
    place: Vec3,
    edge: Vec3,
    targets: (Vec<String>, Vec<u64>),
    frame: Option<CircleFrame>,
}

/// The place, circle and offsets the dialog last had in step.
#[derive(Clone, Debug, PartialEq)]
struct SeenCircle {
    place: Vec3,
    edge: Vec3,
    offset: [String; 2],
}

/// The text that drives the model for reference `k`: the exact measured value while the field
/// still shows its rounded form, else what the user typed.
fn model_text(refs: &Refs, k: usize) -> Option<&str> {
    model_source(refs, k).map(|(t, _)| t)
}

/// [`model_text`], and whether it is the text saved in the feature (`true`) or typed here.
fn model_source(refs: &Refs, k: usize) -> Option<(&str, bool)> {
    match (refs.exact.get(k).and_then(Option::as_deref), refs.shown.get(k).and_then(Option::as_deref)) {
        (Some(exact), Some(shown)) if refs.distance.get(k).is_some_and(|d| d == shown) => Some((exact, true)),
        _ => refs.distance.get(k).map(|t| (t.as_str(), false)),
    }
}

/// Distance `k` as OK places the hole: [`model_source`] read by [`length_now`].
fn distance_value(s: &Session, refs: &Refs, k: usize) -> Option<f64> {
    let (text, saved) = model_source(refs, k)?;
    length_now(s, text, saved)
}

/// A reference length as OK places the hole (#34880 review): text saved in the feature as the
/// feature reads it (a bare number alone is millimetres, one in a formula such as `3/8` is in
/// the design's unit), and text typed here as the command takes it (a bare number in the
/// design's unit). Read as millimetres, an inch design's `3/8` put the dialog's hole 0.375 mm
/// from its edge instead of 3/8 in.
fn length_now(s: &Session, text: &str, saved: bool) -> Option<f64> {
    let typed;
    let read = if saved {
        text
    } else {
        typed = s.doc.with_design_unit(text, ValueKind::Length);
        &typed
    };
    s.doc.eval_as_built(read, ValueKind::Length).ok()
}

/// The text that drives the model for offset `k`: as [`model_text`] for the distances.
fn offset_text(refs: &Refs, k: usize) -> &str {
    offset_source(refs, k).0
}

/// [`offset_text`], and whether it is the text saved in the feature (`true`) or typed here.
fn offset_source(refs: &Refs, k: usize) -> (&str, bool) {
    let typed = refs.offset.get(k).map_or("", |t| t.trim());
    match (refs.offset_exact.get(k).and_then(Option::as_deref), refs.offset_shown.get(k).and_then(Option::as_deref)) {
        (Some(exact), Some(shown)) if typed == shown.trim() => (exact, true),
        _ => (typed, false),
    }
}

/// Offset `k` shown at the document's precision, its exact model text kept until it is edited.
fn set_offset(s: &Session, refs: &mut Refs, k: usize, exact: String, value: f64, decimals: u8) {
    let shown = crate::prefs::format_length(value, &s.doc.units, decimals);
    if let (Some(slot), Some(e), Some(sh)) = (refs.offset.get_mut(k), refs.offset_exact.get_mut(k), refs.offset_shown.get_mut(k)) {
        *slot = shown.clone();
        *e = Some(exact);
        *sh = Some(shown);
    }
}

/// The place, edges and distances the dialog last had in step.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    place: Vec3,
    edges: [Option<Vec3>; 2],
    distance: [String; 2],
}

/// The face's frame (with the reference inputs its lines are for) and what it was found for: the
/// design's revision, the place, the edges and the bodies picked to measure on.
#[derive(Clone, Debug, PartialEq)]
struct Framed {
    revision: u64,
    place: Vec3,
    edges: [Option<Vec3>; 2],
    targets: (Vec<String>, Vec<u64>),
    frame: Option<(ReferenceFrame, Vec<usize>)>,
}

/// The reference edge inputs a Single hole's dialog has after its face input.
pub(crate) fn inputs() -> [SelInput; 2] {
    REFERENCES.map(|label| SelInput::new(label, EDGES, false).tip("dialog.reference_edge_tip"))
}

/// The Cylinder (or Cone, #24230) window's inputs: where it stands (a face, or a vertex), then the
/// reference edges.
pub(crate) fn cylinder_inputs(cmd: &str) -> Vec<SelInput> {
    let tip = if cmd == "solid.cone" { "dialog.cone_face_tip" } else { "dialog.cylinder_face_tip" };
    let mut v = vec![SelInput::new("Face", PLANAR_FACES | FACES | VERTICES, false).tip(tip)];
    v.extend(inputs());
    v
}

/// Is `cmd` a primitive that stands on a face by reference edges: the Cylinder (#6380) or the Cone
/// (#24230)?
pub(crate) fn stands(cmd: &str) -> bool {
    matches!(cmd, "solid.cylinder" | "solid.cone")
}

/// Does `d` take reference edges: a Single hole's dialog, or a Cylinder's or a Cone's?
pub(crate) fn takes(d: &Dialog) -> bool {
    match &d.kind {
        Kind::Hole { opts, .. } => !opts.multiple,
        Kind::Primitive { cmd, .. } => stands(cmd),
        _ => false,
    }
}

/// A Cylinder (or Cone) stands where its Face input is picked: on a planar face, along its normal
/// (as it stood when it is the place it already has); nowhere picked, at the origin.
fn cylinder_place(s: &Session, d: &mut Dialog) {
    let picked = d.inputs.first().and_then(|i| i.items.first()).cloned();
    let Kind::Primitive { cmd: "solid.cylinder" | "solid.cone", at, .. } = &mut d.kind else { return };
    let to = match picked {
        Some(Sel::Face { body, index, point }) => Some((point, crate::dialogs::planar_face(s, &body, index).map(|(_, n)| n))),
        Some(Sel::Vertex { point, .. }) => Some((point, None)),
        _ => None,
    };
    if to.map(|(p, _)| p) != at.map(|(p, _)| p) {
        *at = to;
    }
}

/// A round edge selected before the window opened, with no face or point beside it: the Cylinder
/// (or Cone) stands on the flat face the edge bounds, at the edge's centre, and keeps the edge as
/// Reference 1, as picking that face and then the edge does. An edge that bounds no flat face
/// gives its centre alone, as a click on it with the Face field active does.
pub(crate) fn stand_on_round_edge(s: &Session, d: &mut Dialog) {
    if !matches!(d.kind, Kind::Primitive { cmd, .. } if stands(cmd)) {
        return;
    }
    let [face, references @ ..] = d.inputs.as_mut_slice() else { return };
    let first = references.first().filter(|_| face.items.is_empty()).and_then(|inp| inp.items.first());
    let Some(Sel::Edge { body, index, .. }) = first else { return };
    let Some((centre, ..)) = crate::dialogs::edge_circle(s, body, *index) else { return };
    let faces = crate::open_meshing::session_world(s).body(body).map(|b| b.body.topology().edge_faces(*index)).unwrap_or_default();
    let flat = faces.into_iter().find(|f| crate::dialogs::planar_face(s, body, *f).is_some());
    face.items = vec![match flat {
        Some(index) => Sel::Face { body: body.clone(), index, point: centre },
        None => Sel::Vertex { body: body.clone(), point: centre },
    }];
    if flat.is_none() {
        // With no face to measure on, a reference edge says nothing.
        references.iter_mut().filter(|inp| REFERENCES.contains(&inp.label)).for_each(|inp| inp.items.clear());
    }
    cylinder_place(s, d);
}

/// The dialog's reference distances and what they were worked out for.
fn refs(d: &Dialog) -> Option<&Refs> {
    match &d.kind {
        Kind::Hole { opts, .. } => Some(opts.refs.as_ref()),
        Kind::Primitive { refs, .. } => Some(refs.as_ref()),
        _ => None,
    }
}

fn refs_mut(d: &mut Dialog) -> Option<&mut Refs> {
    match &mut d.kind {
        Kind::Hole { opts, .. } => Some(opts.refs.as_mut()),
        Kind::Primitive { refs, .. } => Some(refs.as_mut()),
        _ => None,
    }
}

/// The place: the cylinder's base, else the hole's first face pick.
pub(crate) fn place(d: &Dialog) -> Option<Vec3> {
    if let Kind::Primitive { at, .. } = &d.kind {
        return at.map(|(p, _)| p);
    }
    d.inputs.first()?.items.iter().find_map(|x| match x {
        Sel::Face { point, .. } => Some(*point),
        _ => None,
    })
}

/// Move the place (see [`place`]) to `p`: the face pick, and a cylinder's base with it.
fn set_place(d: &mut Dialog, p: Vec3) {
    if let Kind::Primitive { at: Some((point, _)), .. } = &mut d.kind {
        *point = p;
    }
    if let Some(Sel::Face { point, .. }) = d.inputs.first_mut().and_then(|inp| inp.items.iter_mut().find(|x| matches!(x, Sel::Face { .. }))) {
        *point = p;
    }
}

/// A point on each reference edge picked, by input.
fn edges(d: &Dialog) -> [Option<Vec3>; 2] {
    REFERENCES.map(|label| {
        d.inputs.iter().find(|i| i.label == label).and_then(|i| i.items.first()).and_then(|x| match x {
            Sel::Edge { point, .. } => Some(*point),
            _ => None,
        })
    })
}

/// What is picked in the dialog's Target Bodies: bodies, and features whose bodies are looked up at
/// each rebuild.
fn targets(d: &Dialog) -> (Vec<String>, Vec<u64>) {
    let input = d.inputs.iter().find(|i| i.label == TARGETS);
    input.map(|i| (i.items.body_names(), crate::dialogs::sel_feature_ids(&i.items))).unwrap_or_default()
}

/// What decides the drill's direction ([`direction`]) and the bodies the references are measured
/// on: a primitive's face normal, the dialog's direction input and its Target Bodies, as text, so
/// an edit of any is seen without finding the face.
fn drill_input(d: &Dialog) -> String {
    let normal = match &d.kind {
        Kind::Primitive { at: Some((_, n)), .. } => format!("{n:?}"),
        _ => String::new(),
    };
    format!("{normal}|{:?}|{:?}", d.extra.get("direction"), targets(d))
}

/// The way the hole drills at `at`: as it was made (editing), else into the face there. A
/// cylinder's: into the face it stands on, against its axis.
fn direction(s: &Session, d: &Dialog, at: Vec3) -> Option<Vec3> {
    if let Kind::Primitive { at: Some((_, normal)), .. } = &d.kind {
        return normal.map(|n| -n);
    }
    d.extra
        .get("direction")
        .and_then(|v| crate::dialogs::axis_now(s, v))
        .or_else(|| solidcraft_engine::doc::hole_direction_at(&crate::open_meshing::session_world(s), at, &origin_scope(s, d)))
}

/// The face's frame at the place for the picked edges (and which reference inputs they are), found
/// again only when the design, the place or the edges change.
fn frame(s: &Session, d: &mut Dialog) -> Option<(ReferenceFrame, Vec<usize>)> {
    let at = place(d)?;
    let edges = edges(d);
    if edges.iter().all(Option::is_none) {
        return None;
    }
    let targets = targets(d);
    if let Some(f) = &refs(d)?.frame
        && f.revision == s.revision
        && f.place == at
        && f.edges == edges
        && f.targets == targets
    {
        return f.frame.clone();
    }
    let found = framed(s, d, at, edges);
    if let Some(refs) = refs_mut(d) {
        refs.frame = Some(Framed { revision: s.revision, place: at, edges, targets, frame: found.clone() });
    }
    found
}

/// The face's frame at `at` for `edges`, found from the model as it is now, on the bodies
/// evaluation measures them on ([`origin_scope`]). Pinned by
/// `a_hole_is_measured_on_the_body_it_cuts_not_on_one_that_overlaps_it`.
fn framed(s: &Session, d: &Dialog, at: Vec3, edges: [Option<Vec3>; 2]) -> Option<(ReferenceFrame, Vec<usize>)> {
    let picked: Vec<(usize, Vec3)> = edges.iter().enumerate().filter_map(|(k, e)| e.map(|p| (k, p))).collect();
    direction(s, d, at).and_then(|dir| {
        let lines: Vec<LineRef> = picked.iter().map(|(_, p)| LineRef::Edge(*p, None)).collect();
        let found = reference_frame_in(&crate::open_meshing::session_world(s), at, dir, &lines, true, &origin_scope(s, d)).ok()?;
        Some((found, picked.iter().map(|(k, _)| *k).collect()))
    })
}

/// The frame of the circle or arc picked as Reference 1 (#18047), found again only when the
/// design, the place or the edge change; `None` when Reference 1 is not a circle the hole can sit
/// on.
pub(crate) fn circle(s: &Session, d: &mut Dialog) -> Option<CircleFrame> {
    if !takes(d) {
        return None;
    }
    let at = place(d)?;
    let edge = edges(d)[0]?;
    let targets = targets(d);
    if let Some(c) = &refs(d)?.circled
        && c.revision == s.revision
        && c.place == at
        && c.edge == edge
        && c.targets == targets
    {
        return c.frame.clone();
    }
    let found = direction(s, d, at)
        .and_then(|dir| circle_frame_in(&crate::open_meshing::session_world(s), at, dir, (edge, None), true, &origin_scope(s, d)).ok());
    if let Some(refs) = refs_mut(d) {
        refs.circled = Some(Circled { revision: s.revision, place: at, edge, targets, frame: found.clone() });
    }
    found
}

/// Is the input at `index` Reference 2 while Reference 1 is a circle, so hidden and skipped?
pub(crate) fn hidden_input(d: &Dialog, index: usize) -> bool {
    takes(d) && d.inputs.get(index).is_some_and(|i| i.label == REFERENCES[1]) && circled(d)
}

/// Whether Reference 1 was a circle when the dialog last checked (see [`circle`], which `sync`
/// runs before the commands are made).
fn circled(d: &Dialog) -> bool {
    let edge = edges(d)[0];
    refs(d).and_then(|r| r.circled.as_ref()).is_some_and(|c| c.frame.is_some() && Some(c.edge) == edge)
}

/// The offsets typed, each as a length the model reads (an empty box is 0).
fn offset_values(s: &Session, refs: &Refs) -> Option<[f64; 2]> {
    let mut out = [0.0; 2];
    for (k, v) in out.iter_mut().enumerate() {
        let (t, saved) = offset_source(refs, k);
        *v = if t.is_empty() { 0.0 } else { length_now(s, t, saved)? };
    }
    Some(out)
}

/// Keep a reference circle's offsets and the place in step: a new circle puts the place on its
/// centre (offsets 0), a typed offset moves the place there, a moved place is measured.
fn sync_circle(s: &Session, d: &mut Dialog, c: &CircleFrame, at: Vec3, decimals: u8) {
    // A circle is the only reference: Reference 2 is hidden, so a pick that would go there (the
    // dialog moves on to it after Reference 1) goes to Reference 1 instead.
    if let Some(second) = d.inputs.iter().position(|i| i.label == REFERENCES[1]) {
        d.inputs[second].items.clear();
        if d.active == second
            && let Some(first) = d.inputs.iter().position(|i| i.label == REFERENCES[0])
        {
            d.active = first;
        }
    }
    let Some(edge) = edges(d)[0] else { return };
    let Some(refs) = refs_mut(d) else { return };
    let mut to = at;
    match refs.seen_circle.as_ref() {
        Some(sn) if sn.edge == edge && sn.place == at => {
            if sn.offset != refs.offset
                && let Some(p) = offset_values(s, refs).and_then(|o| c.place(o).ok())
            {
                to = p;
            }
        }
        Some(sn) if sn.edge == edge => {
            // The fields show the document's precision; the model keeps the measured offsets
            // until the user edits a field.
            for (k, v) in c.offset_of(at).into_iter().enumerate() {
                let v = if v.abs() < 1e-9 { 0.0 } else { v };
                set_offset(s, refs, k, crate::length_input::model(&s.doc, v), v, decimals);
            }
        }
        // A new circle: on its centre.
        _ => {
            refs.offset = std::array::from_fn(|_| crate::prefs::format_length(0.0, &s.doc.units, decimals));
            refs.offset_exact = [None, None];
            refs.offset_shown = [None, None];
            to = c.centre;
        }
    }
    refs.seen_circle = Some(SeenCircle { place: to, edge, offset: refs.offset.clone() });
    if to != at {
        set_place(d, to);
    }
}

/// Let go of the reference edges the place cannot be measured from any more (after a move to
/// another body, say), as the command would refuse them; the others are kept and measured again.
pub(crate) fn keep_reachable(s: &Session, d: &mut Dialog) {
    let Some(at) = place(d) else { return };
    let Some(dir) = direction(s, d, at) else { return };
    let world = crate::open_meshing::session_world(s);
    let scope = origin_scope(s, d);
    for (k, edge) in edges(d).into_iter().enumerate() {
        let Some(p) = edge else { continue };
        if reference_frame_in(&world, at, dir, &[LineRef::Edge(p, None)], true, &scope).is_ok()
            || (k == 0 && circle_frame_in(&world, at, dir, (p, None), true, &scope).is_ok())
        {
            continue;
        }
        if let Some(inp) = REFERENCES.get(k).and_then(|label| d.inputs.iter_mut().find(|i| i.label == *label)) {
            inp.items.clear();
        }
        if let Some(refs) = refs_mut(d) {
            refs.distance[k].clear();
            refs.exact[k] = None;
            refs.shown[k] = None;
        }
    }
}

/// The face input's item the reference edges place: the first face pick (see [`place`]). The
/// edges place that one hole only; OK refuses them with more than one.
fn place_item(d: &Dialog) -> Option<usize> {
    d.inputs.first()?.items.iter().position(|x| matches!(x, Sel::Face { .. }))
}

/// What the picked reference edges leave the hole at item `i` of the face input free to do: with
/// one edge, along it at its distance; with two, anywhere again, a move then setting both
/// distances (as it did before any edge was picked); with none, anywhere. Only the hole the edges
/// place (see [`place_item`]) is held; another hole in the same dialog moves anywhere. A
/// Cylinder's reference edges hold it the same way. Read from
/// the frame last found for these edges (`sync` keeps it current), or found again when the design
/// changed since; an edge picked but not framed yet, or a frame that failed, leaves the hole free.
pub(crate) fn freedom(s: &Session, d: &Dialog, i: usize) -> Freedom {
    let Some(refs) = refs(d).filter(|_| takes(d)) else { return Freedom::Plane };
    if place_item(d) != Some(i) {
        return Freedom::Plane;
    }
    let edges = edges(d);
    let Some(f) = refs.frame.as_ref().filter(|f| f.edges == edges && f.targets == targets(d)) else { return Freedom::Plane };
    let fresh = if f.revision == s.revision { None } else { Some(place(d).and_then(|at| framed(s, d, at, edges))) };
    match fresh.as_ref().unwrap_or(&f.frame).as_ref().map(|(fr, _)| fr.lines.as_slice()) {
        Some([a]) => Freedom::Line(a.along),
        _ => Freedom::Plane,
    }
}

/// Why [`drag_to`] left the hole where it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stuck {
    /// The line the edge holds the hole on leaves the face before the point asked for.
    OffFace,
    /// Anything else: not the hole the edges place, no frame, not exactly one edge, or a distance
    /// that does not evaluate (which shows its own error).
    Not,
}

/// Move the hole at item `i` of the face input toward `near` as far as its one reference edge
/// lets it: onto the line at the typed distance from it, nearest `near` (a Cylinder's base with
/// it). The typed distance stays as it is, an expression included, so a drag never rewrites it.
pub(crate) fn drag_to(s: &Session, d: &mut Dialog, i: usize, near: Vec3) -> Result<(), Stuck> {
    if place_item(d) != Some(i) {
        return Err(Stuck::Not);
    }
    let Some((f, picked)) = frame(s, d) else { return Err(Stuck::Not) };
    if picked.len() != 1 {
        return Err(Stuck::Not);
    }
    let Some(refs) = refs(d).filter(|_| takes(d)) else { return Err(Stuck::Not) };
    let values: Option<Vec<f64>> = picked.iter().map(|k| distance_value(s, refs, *k)).collect();
    let Some(to) = values.and_then(|v| f.place(near, &v).ok()) else { return Err(Stuck::Not) };
    if !on_reference_face(&crate::open_meshing::session_world(s), &f, to) {
        return Err(Stuck::OffFace);
    }
    if !matches!(d.inputs.first().and_then(|inp| inp.items.get(i)), Some(Sel::Face { .. })) {
        return Err(Stuck::Not);
    }
    set_place(d, to);
    // In step already: the place moved by its distances, so there is nothing to measure again.
    let edges = edges(d);
    if let Some(sn) = refs_mut(d).and_then(|r| r.seen.as_mut()) {
        sn.place = to;
        sn.edges = edges;
    }
    d.error = None;
    Ok(())
}

/// Keep the distances and the hole's place in step: a new place or a new edge is measured, a
/// typed distance moves the place there (when it stays on the face). Run before the dialog's
/// commands are made.
pub(crate) fn sync(s: &Session, d: &mut Dialog, decimals: u8) {
    // The placement moved away from where the kept references put it (the marker dragged): they
    // are measured again from the new place, so OK sends what is shown (#34880 review).
    keep_up(s, d);
    // A reference picked replaces the saved ones kept for the origin or an axis: clearing that
    // pick then leaves the references cleared (#34880 review).
    if edges(d).iter().any(Option::is_some)
        && let Some(refs) = refs_mut(d)
    {
        refs.kept.clear();
    }
    if !takes(d) {
        return;
    }
    cylinder_place(s, d);
    let Some(at) = place(d) else {
        if let Some(refs) = refs_mut(d) {
            refs.seen = None;
            refs.seen_circle = None;
        }
        return;
    };
    if let Some(c) = circle(s, d) {
        sync_circle(s, d, &c, at, decimals);
        return;
    }
    if let Some(refs) = refs_mut(d) {
        refs.seen_circle = None;
    }
    let edges = edges(d);
    let framed = frame(s, d);
    let Some(refs) = refs_mut(d) else { return };
    let mut to = at;
    if let Some((f, picked)) = &framed {
        let same = refs.seen.as_ref().filter(|sn| sn.place == at && sn.edges == edges);
        match same {
            // Typed: the hole goes to the distances.
            Some(sn) if sn.distance != refs.distance => {
                let values: Option<Vec<f64>> = picked.iter().map(|k| distance_value(s, refs, *k)).collect();
                if let Some(c) =
                    values.and_then(|v| f.place(at, &v).ok()).filter(|c| on_reference_face(&crate::open_meshing::session_world(s), f, *c))
                {
                    to = c;
                }
            }
            Some(_) => {}
            // A new place, or a new edge: measured from where the hole is.
            None => {
                let moved = refs.seen.as_ref().is_none_or(|sn| sn.place != at);
                for (k, v) in picked.iter().zip(f.distances(at)) {
                    let new_edge = refs.seen.as_ref().is_none_or(|sn| sn.edges.get(*k) != edges.get(*k));
                    if let Some(slot) = refs.distance.get_mut(*k)
                        && (moved || new_edge || slot.trim().is_empty())
                    {
                        // The field shows the document's length precision; the model keeps the
                        // measured value until the user edits that field.
                        let measured = v.max(0.0);
                        refs.exact[*k] = Some(crate::length_input::model(&s.doc, measured));
                        let shown = crate::prefs::format_length(measured, &s.doc.units, decimals);
                        refs.shown[*k] = Some(shown.clone());
                        *slot = shown;
                    }
                    if new_edge && edges.get(*k).is_some_and(Option::is_some) {
                        refs.focus = Some(*k);
                    }
                }
            }
        }
    }
    refs.seen = Some(Seen { place: to, edges, distance: refs.distance.clone() });
    if to != at {
        set_place(d, to);
    }
}

/// The Single hole's (or the Cylinder's) selection rows, each reference edge with its distance on
/// the row below it once it is picked. Whether Enter was pressed in a distance.
pub(crate) fn input_rows(d: &mut Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody, s: &Session, decimals: u8) -> bool {
    let mut enter = false;
    let on_circle = circle(s, d).is_some();
    for i in 0..d.inputs.len() {
        // A circle is the only reference: no Reference 2 beside it.
        if on_circle && d.inputs.get(i).is_some_and(|inp| inp.label == REFERENCES[1]) {
            continue;
        }
        crate::dialogs::tool_body::picks_range(host, d, s, i..i + 1, crate::dialogs::tool_body::PickLayout::Inline);
        let Some(k) = d.inputs.get(i).filter(|inp| !inp.items.is_empty()).and_then(|inp| REFERENCES.iter().position(|l| *l == inp.label)) else {
            continue;
        };
        if on_circle {
            if let Some(refs) = refs_mut(d) {
                for (k, label) in OFFSETS.iter().enumerate() {
                    enter |= host.show([crate::tool_form::Field::expr(label, label, &mut refs.offset[k], "")
                        .with_quantity(solidcraft_ui_intent::form::Quantity::Length)]);
                    // The field no longer shows the saved or measured value: the user now owns
                    // what drives it, also when it is typed back to the rounded form.
                    if refs.offset_shown[k].as_deref().is_some_and(|shown| shown != refs.offset[k].as_str()) {
                        refs.offset_exact[k] = None;
                        refs.offset_shown[k] = None;
                    }
                }
            }
            continue;
        }
        let mut focus = false;
        if let Some(refs) = refs_mut(d)
            && let (Some(label), Some(value)) = (DISTANCES.get(k), refs.distance.get_mut(k))
        {
            enter |= host.show([crate::tool_form::Field::expr(label, label, value, "").with_quantity(solidcraft_ui_intent::form::Quantity::Length)]);
            // The field no longer shows the measured value: the user now owns what drives it.
            if refs.shown[k].as_deref().is_some_and(|shown| shown != value.as_str()) {
                refs.exact[k] = None;
                refs.shown[k] = None;
            }
            // Without value boxes in the view (#9479), a newly picked edge's distance takes the
            // keyboard here, as its box would.
            focus = refs.focus == Some(k);
        }
        if focus
            && host.focus_last_value_if_no_canvas_boxes(d)
            && let Some(refs) = refs_mut(d)
        {
            refs.focus = None;
        }
    }
    sync(s, d, decimals);
    enter
}

/// The `references` OK sends: each picked edge (a point on it) with its distance; the saved
/// references kept for a feature that names the origin or an axis, while none is picked.
pub(crate) fn params(d: &Dialog) -> Vec<Value> {
    let Some(refs) = refs(d).filter(|_| takes(d)) else { return Vec::new() };
    // saved references belong to the feature being edited: a new one (after Apply, or a
    // dialog recalled with the last values) starts without them (#34880 review)
    if d.editing.is_some() && !refs.kept.is_empty() && edges(d).iter().all(Option::is_none) {
        return refs.kept.iter().map(reference_param).collect();
    }
    if circled(d)
        && let Some(p) = edges(d)[0]
    {
        let offset: Vec<&str> = (0..2).map(|k| offset_text(refs, k)).map(|t| if t.is_empty() { "0" } else { t }).collect();
        return vec![json!({"circle": [p.x, p.y, p.z], "offset": offset})];
    }
    edges(d)
        .iter()
        .enumerate()
        .filter_map(|(k, e)| {
            // An edge with no distance (a circular edge has no line to measure from) places
            // nothing; sending its empty box would make the command refuse the whole hole.
            let distance = model_text(refs, k).filter(|t| !t.trim().is_empty())?;
            e.map(|p| json!({"edge": [p.x, p.y, p.z], "distance": distance.trim()}))
        })
        .collect()
}

/// Whether the feature being edited goes back with the edges it was saved with, at the distances and the place they had:
/// beside those alone a base may hold a formula. The origin and an axis are no edges.
pub(crate) fn keeps_saved_edges(d: &Dialog) -> bool {
    refs(d).filter(|_| takes(d) && d.editing.is_some()).and_then(|refs| refs.saved.as_ref().map(|saved| (refs, saved))).is_some_and(
        |(refs, saved)| saved.edges == edges(d) && saved.distance == refs.distance && place(d).is_some_and(|p| same_place(saved.place, p)),
    )
}

/// The saved `references` of a feature at `at` drilled along `dir`, with each edge's point moved
/// to where its edge is now, found by its name (`names`) as the model finds it: sent back as a
/// fresh pick, the saved point of an edge that has moved since would find no edge (#34880
/// review). The origin and axes stay as saved, standing where `frame` ([`datum_world`]) puts them
/// in the world; an edge not found keeps its point. The face is looked up on the bodies `scope`
/// names (the feature's participants), as evaluation looks it up (#34880 review).
pub(crate) fn references_now(
    s: &Session,
    at: Vec3,
    dir: Option<Vec3>,
    references: &[HoleReference],
    names: &[String],
    frame: Option<&solidcraft_engine::doc::Mat>,
    scope: &[String],
) -> Vec<HoleReference> {
    let mut out = references.to_vec();
    let Some(dir) = dir else { return out };
    let st = crate::open_meshing::session_world(s);
    let scope = solidcraft_engine::doc::scope_bodies(&st, scope);
    let lines = solidcraft_engine::doc::hole_reference::line_refs(references, names, frame);
    let Ok(frame) = solidcraft_engine::doc::hole_reference::reference_frame_in(&st, at, dir, &lines, false, &scope) else { return out };
    let Some(mesh) = st.body(&frame.body).map(|b| b.mesh()) else { return out };
    let mut found = frame.edges.iter();
    for r in out.iter_mut().filter(|r| r.datum.is_none() && r.circle.is_none()) {
        if let Some(p) = found.next().and_then(|i| mesh.edges.get(*i)).map(|e| crate::selection::polyline_mid(e)) {
            r.edge.0 = p;
        }
    }
    out
}

/// The saved `references` of `f` as the window looks them up: each edge's point taken from the
/// frame it is saved in, that of the body `on` a hole stands on (a hole from the air's is its
/// component's) or of a cylinder's or cone's component, into the world. An edge is found by its
/// name first; one whose name is lost is then the edge nearest its point, as evaluation takes it,
/// not one nearest the same numbers in the world (#34880 review). Pinned by
/// `a_reference_edge_without_its_name_is_found_where_its_part_is_shown`.
pub(crate) fn shown(s: &Session, f: &solidcraft_engine::doc::Feature, on: Option<&str>, references: &[HoleReference]) -> Vec<HoleReference> {
    let component = match &f.kind {
        solidcraft_engine::doc::FeatureKind::Hole { position_in_component: false, .. } => {
            on.and_then(|b| s.model.state().body(b).map(|b| b.component)).unwrap_or(f.component)
        }
        _ => f.component,
    };
    let mut out = references.to_vec();
    if component != 0 {
        let frame = crate::dialogs::feature_frame(s, component);
        for r in out.iter_mut().filter(|r| r.datum.is_none()) {
            r.edge.0 = solidcraft_engine::doc::apply_point(&frame, r.edge.0);
        }
    }
    out
}

/// `found` ([`references_now`] of the [`shown`] references) to send back: a cylinder's or cone's
/// edge or a circle found nowhere goes at its saved point, which the redefine knows for its own
/// (`crates/engine/src/frames.rs`); a hole's edge in the world, as a picked one.
pub(crate) fn as_saved(
    f: &solidcraft_engine::doc::Feature,
    mut found: Vec<HoleReference>,
    shown: &[HoleReference],
    saved: &[HoleReference],
) -> Vec<HoleReference> {
    let hole = matches!(f.kind, solidcraft_engine::doc::FeatureKind::Hole { .. });
    for ((r, was), saved) in found.iter_mut().zip(shown).zip(saved) {
        if r.edge == was.edge && (!hole || r.circle.is_some()) {
            r.edge = saved.edge;
        }
    }
    found
}

/// The frame a Move into a placed component gave the datum references of `refs`, which the
/// feature is placed in ([`HoleReference::datum_frame`]).
fn carried(refs: &[HoleReference]) -> Option<&solidcraft_engine::doc::Mat> {
    refs.iter().find_map(|r| r.datum_frame.as_ref())
}

/// Where the origin and axes of a feature's references stand in the world the dialog reads: the
/// frame a Move into a placed component gave them ([`carried`]), then the place of the feature's
/// `component` in the world. The saved frame stays in the component's own frame, as evaluation
/// reads it; `None` for a feature of the design itself never moved so (#34880 review).
pub(crate) fn datum_world(s: &Session, component: u64, refs: &[HoleReference]) -> Option<solidcraft_engine::doc::Mat> {
    let local = carried(refs).copied();
    if component == 0 {
        return local;
    }
    let placed = crate::dialogs::feature_frame(s, component);
    Some(local.map_or(placed, |m| solidcraft_engine::doc::mat_mul(&placed, &m)))
}

/// The component of the feature dialog `d` edits; the design's own (0) for a new one.
pub(crate) fn component_of(s: &Session, d: &Dialog) -> u64 {
    d.editing.and_then(|(id, _)| s.doc.feature(id)).map_or(0, |f| f.component)
}

/// The bodies dialog `d` measures its references on (the origin, an axis, the edges and a
/// reference circle), as evaluation will read them once OK is pressed
/// ([`solidcraft_engine::doc::hole_reference::reference_scope`]): the Target Bodies picked in it,
/// else the edited feature's participants (a part scope as its part's bodies), and for a Hole
/// that names none the bodies it cuts by default; none (every body) for a Cylinder or Cone that
/// names none (#34880 review).
fn origin_scope(s: &Session, d: &Dialog) -> Vec<String> {
    let st = crate::open_meshing::session_world(s);
    let (mut picked, features) = targets(d);
    let hole = matches!(d.kind, Kind::Hole { .. });
    let Some(f) = d.editing.and_then(|(id, _)| s.doc.feature(id)) else {
        // a new hole that names no body cuts the active component's own (`solid.hole`)
        if picked.is_empty() && features.is_empty() && hole && !s.cut_takes_every_body(&st) {
            return st.bodies.iter().filter(|b| !b.envelope && b.component == s.active_component).map(|b| b.name.clone()).collect();
        }
        for made in features.iter().flat_map(|id| st.feature_body_names(*id)) {
            if !picked.iter().any(|n| n == made) {
                picked.push(made.to_string());
            }
        }
        return picked;
    };
    // Target Bodies emptied in the window name none, unless it keeps the saved `*`.
    let emptied = hole && !d.extra.contains_key("participants") && d.inputs.iter().any(|i| i.label == TARGETS);
    let features: Vec<_> = features.into_iter().map(solidcraft_engine::doc::FeatureId).collect();
    if (picked == f.participants && features == f.participant_features) || (picked.is_empty() && features.is_empty() && !emptied) {
        return solidcraft_engine::doc::hole_reference::reference_scope(&st, f);
    }
    let mut f = f.clone();
    f.participants = picked;
    f.participant_features = features;
    solidcraft_engine::doc::hole_reference::reference_scope(&st, &f)
}

/// Where saved references `refs` that name the origin or an axis put a hole at about `at`,
/// drilled along `dir`, with their values worked out now; `None` where they place nothing.
fn datum_place(
    s: &Session,
    at: Vec3,
    dir: Vec3,
    refs: &[HoleReference],
    names: &[String],
    frame: Option<&solidcraft_engine::doc::Mat>,
    scope: &[String],
) -> Option<Vec3> {
    let st = crate::open_meshing::session_world(s);
    let scope = solidcraft_engine::doc::scope_bodies(&st, scope);
    // Read as the feature reads it: the parameters, and a bare number in the design's unit
    // (#34482; #34880 review: an expression such as `1 + 0` too).
    let length = |e: &solidcraft_engine::doc::Expr| s.doc.eval_as_built(e.as_str(), ValueKind::Length).ok();
    if let [r] = refs
        && r.datum == Some(solidcraft_engine::doc::HoleDatum::Origin)
    {
        let offset = match &r.circle {
            Some(o) => [length(&o.x)?, length(&o.y)?],
            None => [0.0, 0.0],
        };
        return solidcraft_engine::doc::hole_reference::origin_frame(&st, at, dir, frame, &scope).ok()?.place(offset).ok();
    }
    let distances: Option<Vec<f64>> = refs.iter().map(|r| length(&r.distance)).collect();
    let lines = solidcraft_engine::doc::hole_reference::line_refs(refs, names, frame);
    solidcraft_engine::doc::hole_reference::reference_frame_in(&st, at, dir, &lines, false, &scope).ok()?.place(at, &distances?).ok()
}

/// Whether two placements are the same point, within rounding.
pub(crate) fn same_place(a: Vec3, b: Vec3) -> bool {
    a.is_finite() && b.is_finite() && !cad_geom::constraint::values::distinct_points(a, b, 1e-9)
}

/// The names saved with the kept references, one per reference (empty where none is known).
fn kept_names(refs: &Refs, n: usize) -> Vec<String> {
    if refs.kept_names.len() == n { refs.kept_names.clone() } else { vec![String::new(); n] }
}

/// The kept references measured again from the placement, when it moved away from where they put
/// the hole: the origin's offset, or each axis's and edge's distance, as numbers. Unmoved, they
/// keep their expressions, and once the design changed (a parameter they name) the placement
/// goes where they put the hole now, which is where OK puts it (#34880 review).
fn keep_up(s: &Session, d: &mut Dialog) {
    let Some(p) = place(d) else { return };
    let drill = drill_input(d);
    let Some(refs) = refs(d) else { return };
    if d.editing.is_none() || refs.kept.is_empty() {
        return;
    }
    let unmoved = refs.kept_at.is_some_and(|q| same_place(q, p));
    if unmoved && refs.kept_revision == Some(s.revision) && refs.kept_drill == drill {
        return;
    }
    let Some(dir) = direction(s, d, p) else { return };
    // each edge's point taken where its edge is now, found by its name, as the restore takes it: the
    // saved point of an edge a parameter moved would name another edge when sent (#34880 review)
    let names = kept_names(refs, refs.kept.len());
    let frame = datum_world(s, component_of(s, d), &refs.kept);
    let scope = origin_scope(s, d);
    let (sent, world) = (refs.kept.clone(), refs.kept_world.clone());
    let mut looked_up = sent.clone();
    for (r, at) in looked_up.iter_mut().zip(&world) {
        r.edge.0 = *at;
    }
    let kept = references_now(s, p, Some(dir), &looked_up, &names, frame.as_ref(), &scope);
    let shown = p;
    // What OK sends of `found`: an edge still where it was is sent as before. Pinned by
    // `a_kept_edge_without_its_name_follows_a_parameter_on_a_moved_part`.
    let keep = |refs: &mut Refs, mut found: Vec<HoleReference>| {
        refs.kept_world = found.iter().map(|r| r.edge.0).collect();
        for ((r, was), sent) in found.iter_mut().zip(&world).zip(&sent) {
            if r.edge.0 == *was {
                r.edge = sent.edge;
            }
        }
        refs.kept = found;
    };
    if unmoved {
        // the marker taken onto the face where it is now, as opening the editor takes it
        // (`hole_start`): a parameter that moved the face would leave it at the old height,
        // inside or above the part (#34880 review)
        let p = match d.editing.and_then(|(id, _)| s.doc.features.iter().find(|f| f.id == id)) {
            Some(f) if matches!(f.kind, solidcraft_engine::doc::FeatureKind::Hole { .. }) => {
                solidcraft_engine::doc::hole_start(&crate::open_meshing::session_world(s), f, p, dir)
            }
            _ => p,
        };
        let now = datum_place(s, p, dir, &kept, &names, frame.as_ref(), &scope);
        if let Some(q) = now {
            set_place(d, q);
        }
        if let Some(refs) = refs_mut(d) {
            keep(refs, kept);
            // the point the marker shows: unplaced, it stays where it was, and the next sync
            // tries the placement again rather than measuring a new offset from it (#34880 review)
            refs.kept_at = now.or(Some(shown));
            refs.kept_revision = now.map(|_| s.revision);
            refs.kept_drill = drill;
        }
        return;
    }
    let st = crate::open_meshing::session_world(s);
    let scope = solidcraft_engine::doc::scope_bodies(&st, &scope);
    let mut kept = kept;
    if let [r] = kept.as_mut_slice()
        && r.datum == Some(solidcraft_engine::doc::HoleDatum::Origin)
    {
        let Ok(origin) = solidcraft_engine::doc::hole_reference::origin_frame(&st, p, dir, frame.as_ref(), &scope) else { return };
        let [x, y] = origin.offset_of(p);
        // measured in mm: written with its unit, so a design in inches reads it as measured
        let (x, y) = (crate::length_input::model(&s.doc, x), crate::length_input::model(&s.doc, y));
        r.circle = Some(solidcraft_engine::doc::CircleOffset { x: x.into(), y: y.into() });
    } else {
        let lines = solidcraft_engine::doc::hole_reference::line_refs(&kept, &names, frame.as_ref());
        let Ok(found) = solidcraft_engine::doc::hole_reference::reference_frame_in(&st, p, dir, &lines, false, &scope) else { return };
        let ds = found.distances(p);
        for (r, d) in kept.iter_mut().zip(ds) {
            r.distance = crate::length_input::model(&s.doc, d).into();
        }
    }
    if let Some(refs) = refs_mut(d) {
        keep(refs, kept);
        refs.kept_at = Some(p);
        refs.kept_revision = Some(s.revision);
        refs.kept_drill = drill;
    }
}

/// A saved reference as `solid.hole` (or `solid.cylinder`) takes it: the origin with its offset,
/// an axis with its distance, a circle with its offset, else an edge (a point on it) with its
/// distance.
///
/// A saved bare number is a length in millimetres, as the feature reads it; it is written with
/// `mm`, so a design in other units does not read it in its own unit when the command checks it
/// (#34880 review). An expression is sent as saved.
pub(crate) fn reference_param(r: &HoleReference) -> Value {
    let mm = |e: &str| {
        if solidcraft_engine::doc::expr::is_bare_number(e) { format!("{} mm", e.trim()) } else { e.to_string() }
    };
    let offset = |o: &solidcraft_engine::doc::CircleOffset| json!([mm(o.x.as_ref()), mm(o.y.as_ref())]);
    let p = r.edge.0;
    match (r.datum, &r.circle) {
        (Some(solidcraft_engine::doc::HoleDatum::Origin), Some(o)) => json!({"origin": true, "offset": offset(o)}),
        (Some(solidcraft_engine::doc::HoleDatum::Origin), None) => json!({"origin": true}),
        (Some(datum), _) => {
            let axis = match datum {
                solidcraft_engine::doc::HoleDatum::X => "x",
                solidcraft_engine::doc::HoleDatum::Y => "y",
                _ => "z",
            };
            json!({"axis": axis, "distance": mm(r.distance.as_ref())})
        }
        (None, Some(o)) => json!({"circle": [p.x, p.y, p.z], "offset": offset(o)}),
        (None, None) => json!({"edge": [p.x, p.y, p.z], "distance": mm(r.distance.as_ref())}),
    }
}

/// Editing a hole (or a cylinder) with reference edges: the edges picked again where they are
/// now, their distances, and the place where those distances put it now.
///
/// `f` is the edited feature: the dialog's `editing` and its Target Bodies are set only after
/// the restore, so its component and the bodies it measures on are read from `f`.
pub(crate) fn restore(s: &Session, d: &mut Dialog, f: &solidcraft_engine::doc::Feature, references: &[HoleReference], decimals: u8) {
    if references.is_empty() {
        return;
    }
    let names = f.edge_names.as_slice();
    let st = crate::open_meshing::session_world(s);
    let scope = solidcraft_engine::doc::hole_reference::reference_scope(&st, f);
    let on = match d.inputs.first().and_then(|i| i.items.first()) {
        Some(Sel::Face { body, .. }) => Some(body.as_str()),
        _ => None,
    };
    let shown = shown(s, f, on, references);
    if references.iter().any(|r| r.datum.is_some()) {
        // an edge selected before the edit fills the reference inputs, and a picked edge would
        // be sent in place of the saved references: it is no pick of this edit (#34880 review)
        for label in REFERENCES {
            if let Some(inp) = d.inputs.iter_mut().find(|i| i.label == label) {
                inp.items.clear();
            }
        }
        let at = place(d);
        let dir = at.and_then(|at| direction(s, d, at));
        let frame = datum_world(s, f.component, references);
        let found = match (at, dir) {
            (Some(at), dir) => references_now(s, at, dir, &shown, names, frame.as_ref(), &scope),
            (None, _) => shown.clone(),
        };
        // the marker goes where the references put the hole now (an offset's expression may
        // have changed since it was saved), as an edge's restore does (#34880 review)
        let now = at.zip(dir).and_then(|(at, dir)| datum_place(s, at, dir, &found, names, frame.as_ref(), &scope));
        if let Some(p) = now {
            set_place(d, p);
        }
        let world = found.iter().map(|r| r.edge.0).collect();
        let kept = as_saved(f, found, &shown, references);
        let drill = drill_input(d);
        if let Some(refs) = refs_mut(d) {
            refs.kept = kept;
            refs.kept_world = world;
            refs.kept_at = now.or(at);
            refs.kept_revision = now.map(|_| s.revision);
            refs.kept_drill = drill;
            refs.kept_names = names.to_vec();
        }
        return;
    }
    let Some(at) = place(d) else { return };
    if let [r] = references
        && let Some(o) = &r.circle
    {
        let edge = shown.first().map_or(r.edge.0, |r| r.edge.0);
        restore_circle(s, d, (edge, r.edge.0), o, names.first().map(String::as_str), &scope, decimals);
        return;
    }
    let lines = solidcraft_engine::doc::hole_reference::line_refs(&shown, names, None);
    let found = direction(s, d, at).and_then(|dir| reference_frame_in(&st, at, dir, &lines, false, &scope).ok());
    let mesh = found.as_ref().and_then(|f| st.body(&f.body)).map(|b| b.mesh());
    for (k, r) in references.iter().enumerate().take(REFERENCES.len()) {
        // Where the edge is now, else where it was picked.
        let sel = found.as_ref().zip(mesh.as_ref()).and_then(|(f, m)| {
            let index = *f.edges.get(k)?;
            let point = crate::selection::polyline_mid(m.edges.get(index)?);
            Some(Sel::Edge { body: f.body.clone(), index, point })
        });
        let sel = sel.or_else(|| {
            let edge = shown.get(k)?.edge.0;
            let hole = matches!(f.kind, solidcraft_engine::doc::FeatureKind::Hole { .. });
            nearest_edge(s, at, edge, if hole { edge } else { r.edge.0 })
        });
        if let (Some(label), Some(sel)) = (REFERENCES.get(k), sel)
            && let Some(inp) = d.inputs.iter_mut().find(|inp| inp.label == *label)
        {
            inp.items = vec![sel];
        }
        if let Some(refs) = refs_mut(d)
            && let Some(slot) = refs.distance.get_mut(k)
        {
            // A literal distance shows at the document's precision; its exact value stays for the
            // model. An expression stays as written, since rounding it would break its parameters.
            let exact = r.distance.to_string();
            let literal = if solidcraft_engine::doc::expr::is_literal(&exact) { s.doc.eval(&exact, ValueKind::Length).ok() } else { None };
            match literal {
                Some(value) => {
                    let shown = crate::prefs::format_length(value, &s.doc.units, decimals);
                    refs.exact[k] = Some(exact);
                    refs.shown[k] = Some(shown.clone());
                    *slot = shown;
                }
                None => {
                    *slot = exact;
                    refs.exact[k] = None;
                    refs.shown[k] = None;
                }
            }
        }
    }
    // The hole where its distances put it now (the part may have changed since it was placed).
    let mut to = at;
    if let Some(f) = &found
        && let Some(refs) = refs(d)
    {
        let values: Option<Vec<f64>> = (0..f.lines.len()).map(|k| distance_value(s, refs, k)).collect();
        if let Some(c) = values.and_then(|v| f.place(at, &v).ok()).filter(|c| on_reference_face(&st, f, *c)) {
            to = c;
        }
    }
    set_place(d, to);
    let edges = self::edges(d);
    if let Some(refs) = refs_mut(d) {
        let seen = || Seen { place: to, edges, distance: refs.distance.clone() };
        let found = edges.iter().flatten().count() == references.len();
        (refs.seen, refs.saved) = (Some(seen()), found.then(seen));
    }
}

/// What [`base_now`] last found, and what for: the model state (held weakly: a closed design's is
/// freed), the feature, its base and axis, and the distances.
type BaseNow = (std::sync::Weak<solidcraft_engine::doc::ModelState>, u64, [Vec3; 2], Vec<f64>, Option<Vec3>);

thread_local! {
    static BASE_NOW: std::cell::RefCell<Option<BaseNow>> = const { std::cell::RefCell::new(None) };
}

/// Where the saved reference edges of the cylinder (or cone) `f` put its base now, as the model
/// places it: for a window that does not show it on their face, so has none of them picked. `at`
/// and `axis` are in the world, and `frame` takes what the feature saved there. `at` for one
/// without references; `None` when they place it nowhere.
pub(crate) fn base_now(s: &Session, f: &solidcraft_engine::doc::Feature, frame: &solidcraft_engine::doc::Mat, at: Vec3, axis: Vec3) -> Option<Vec3> {
    use solidcraft_engine::doc::{FeatureKind, apply_point, apply_vector};
    let (FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. }) = &f.kind else { return Some(at) };
    if references.is_empty() {
        return Some(at);
    }
    let circle = references.first().and_then(|r| r.circle.as_ref());
    let texts = match circle {
        Some(o) => vec![&o.x, &o.y],
        None => references.iter().map(|r| &r.distance).collect(),
    };
    let distances = texts.into_iter().map(|e| s.doc.eval_as_built(e.as_ref(), ValueKind::Length).ok()).collect::<Option<Vec<f64>>>()?;
    let st = crate::open_meshing::session_world(s);
    let known = BASE_NOW.with_borrow(|known| {
        let (of, id, from, by, to) = known.as_ref()?;
        (std::ptr::eq(of.as_ptr(), std::sync::Arc::as_ptr(&st)) && *id == f.id && *from == [at, axis] && *by == distances).then_some(*to)
    });
    if let Some(to) = known {
        return to;
    }
    let edges: Vec<(Vec3, Option<&str>)> =
        references.iter().enumerate().map(|(k, r)| (apply_point(frame, r.edge.0), f.edge_names.get(k).map(String::as_str))).collect();
    let scope = solidcraft_engine::doc::hole_reference::reference_scope(&st, f);
    let to = match (circle, distances.as_slice(), edges.first()) {
        // The origin and the axes are no edges of the model: placed as the window places them.
        _ if references.iter().any(|r| r.datum.is_some()) => {
            let datums = datum_world(s, f.component, references);
            datum_place(s, at, -axis, &shown(s, f, None, references), &f.edge_names, datums.as_ref(), &scope)
        }
        // A circle's offset runs along its component's axes: in a turned one the world's differ.
        (Some(_), [x, y], Some(edge)) => {
            let turned = [Vec3::X, Vec3::Y, Vec3::Z].iter().any(|a| apply_vector(frame, *a).dist(*a) > 1e-9);
            (!turned || (*x == 0.0 && *y == 0.0)).then(|| circle_frame_in(&st, at, -axis, *edge, false, &scope).ok()?.place([*x, *y]).ok()).flatten()
        }
        _ => {
            let lines: Vec<LineRef> = edges.iter().map(|&(p, name)| LineRef::Edge(p, name)).collect();
            reference_frame_in(&st, at, -axis, &lines, false, &scope).ok().and_then(|found| found.place(at, &distances).ok())
        }
    };
    BASE_NOW.set(Some((std::sync::Arc::downgrade(&st), f.id, [at, axis], distances, to)));
    to
}

/// Editing a hole (or a cylinder) on a reference circle (#18047): the circle picked again where it
/// is now, its offsets, and the place where they put it now. `edge` is its point where the window
/// shows it ([`shown`]), then as saved.
fn restore_circle(
    s: &Session,
    d: &mut Dialog,
    (edge, saved): (Vec3, Vec3),
    offset: &solidcraft_engine::doc::CircleOffset,
    name: Option<&str>,
    scope: &[String],
    decimals: u8,
) {
    let Some(at) = place(d) else { return };
    let st = crate::open_meshing::session_world(s);
    let found = direction(s, d, at).and_then(|dir| circle_frame_in(&st, at, dir, (edge, name), false, scope).ok());
    let sel = found.as_ref().and_then(|c| {
        let m = st.body(&c.body)?.mesh();
        let index = c.edge?;
        let point = crate::selection::polyline_mid(m.edges.get(index)?);
        Some(Sel::Edge { body: c.body.clone(), index, point })
    });
    let sel = sel.or_else(|| nearest_edge(s, at, edge, saved));
    let picked = match &sel {
        Some(Sel::Edge { point, .. }) => Some(*point),
        _ => None,
    };
    if let Some(sel) = sel
        && let Some(inp) = d.inputs.iter_mut().find(|inp| inp.label == REFERENCES[0])
    {
        inp.items = vec![sel];
    }
    let Some(refs) = refs_mut(d) else { return };
    // A literal offset shows at the document's precision; its exact value stays for the model.
    // An expression stays as written, since rounding it would break its parameters.
    for (k, e) in [&offset.x, &offset.y].into_iter().enumerate() {
        let t = e.to_string();
        match solidcraft_engine::doc::expr::is_literal(&t).then(|| s.doc.eval(&t, ValueKind::Length).ok()).flatten() {
            Some(v) => set_offset(s, refs, k, t, v, decimals),
            None => {
                refs.offset[k] = t;
                refs.offset_exact[k] = None;
                refs.offset_shown[k] = None;
            }
        }
    }
    let to = found.as_ref().and_then(|c| offset_values(s, refs).and_then(|o| c.place(o).ok())).unwrap_or(at);
    if let Some(edge) = picked {
        refs.circled = None;
        refs.seen_circle = Some(SeenCircle { place: to, edge, offset: refs.offset.clone() });
    }
    set_place(d, to);
}

/// The edge of the body under `at` nearest `p`, picked at `kept`, the point the design keeps (a
/// reference edge that is not found as it was made: OK then reports why).
fn nearest_edge(s: &Session, at: Vec3, p: Vec3, kept: Vec3) -> Option<Sel> {
    let Some(Sel::Face { body, .. }) = crate::dialogs::face_sel(s, at) else { return None };
    let st = crate::open_meshing::session_world(s);
    let m = st.body(&body)?.mesh();
    let to = |e: &Vec<Vec3>| e.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
    let index = m.edges.iter().enumerate().map(|(i, e)| (to(e), i)).filter(|(d, _)| d.is_finite()).min_by(|a, b| a.0.total_cmp(&b.0))?.1;
    Some(Sel::Edge { body, index, point: kept })
}

/// The reference distances on the canvas: a dimension from each edge to the hole's centre, and a
/// box beside it to type the distance in. Whether a box took the keyboard (a newly picked edge's),
/// which the dialog's main value then leaves to it.
pub(crate) fn canvas(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    box_place: crate::canvas::BoxPlace<'_>,
) -> bool {
    if !takes(d) {
        return false;
    }
    let Some(at) = place(d) else { return false };
    let t = Tokens::get();
    let px = 2.0 * app.cam.half_height() / f64::from(proj.rect.height().max(1.0));
    // A reference circle: a mark on its centre, and a dimension to the hole when it is offset.
    if let Some(c) = circle(&app.session, d) {
        if let Some(m) = proj.to_screen(c.centre) {
            let arm = 7.0;
            painter.line_segment([m - vec2(arm, 0.0), m + vec2(arm, 0.0)], Stroke::new(1.2, t.dimension));
            painter.line_segment([m - vec2(0.0, arm), m + vec2(0.0, arm)], Stroke::new(1.2, t.dimension));
            // Drawn once the hole is two pixels off the centre on screen.
            if let Some(b) = proj.to_screen(at).filter(|b| (*b - m).length() > 2.0) {
                dimension(painter, m, b, t.dimension);
            }
        }
        return false;
    }
    let Some((f, picked)) = frame(&app.session, d) else { return false };
    let mut took = false;
    let centre = f.onto_plane(at);
    for (line, k) in f.lines.iter().zip(&picked) {
        let foot = line.foot(centre);
        let (Some(a), Some(b)) = (proj.to_screen(foot), proj.to_screen(centre)) else { continue };
        // The reference edge's line on either side of where the dimension leaves it.
        let reach = line.along * (14.0 * px);
        if let (Some(e0), Some(e1)) = (proj.to_screen(foot - reach), proj.to_screen(foot + reach)) {
            painter.line_segment([e0, e1], Stroke::new(1.2, t.dimension));
        }
        dimension(painter, a, b, t.dimension);
        let (Some(label), Some(refs)) = (DISTANCES.get(*k), refs_mut(d)) else { continue };
        // Without boxes in the view, the distance's row in the command window takes it (#9479).
        let focus = refs.focus == Some(*k) && crate::canvas::boxes_shown(ui.ctx());
        if focus {
            refs.focus = None;
            took = true;
        }
        let Some(value) = refs.distance.get_mut(*k) else { continue };
        let ids = (egui::Id::unique(("sc_hole_ref_area", *k)), egui::Id::unique(("sc_hole_ref", *k)));
        let (at, pivot) = box_beyond(a, b);
        let size = crate::canvas::box_size(ui, ids.0, label, None);
        let offset = pivot.pos_in_rect(&egui::Rect::from_min_size(Pos2::ZERO, size)).to_vec2();
        let rect = egui::Rect::from_min_size(at - offset, size);
        let rect = crate::place_gizmo::yield_box_in(ui, ids.0, b, rect);
        let r = crate::canvas::value_box_in(ui, ids, label, value, (rect.min + offset, pivot), focus, false, box_place);
        if let Some(r) = r {
            crate::scenario::publish_handle(&format!("canvas:{label}"), r.center());
        }
    }
    took
}

/// Where a distance's box goes: just past its edge (at `a`, the hole's centre at `b`), on the side
/// away from the hole, so it stays clear of the hole's own value box at its centre. The box's side
/// toward the edge sits there.
fn box_beyond(a: Pos2, b: Pos2) -> (Pos2, egui::Align2) {
    const GAP: f32 = 10.0;
    let v = a - b;
    let out = if v.length() < 1.0 { vec2(1.0, 0.0) } else { v / v.length() };
    if out.x.abs() >= out.y.abs() {
        if out.x > 0.0 { (a + vec2(GAP, 0.0), egui::Align2::LEFT_CENTER) } else { (a - vec2(GAP, 0.0), egui::Align2::RIGHT_CENTER) }
    } else if out.y > 0.0 {
        (a + vec2(0.0, GAP), egui::Align2::CENTER_TOP)
    } else {
        (a - vec2(0.0, GAP), egui::Align2::CENTER_BOTTOM)
    }
}

/// A dimension line from `a` to `b`, an arrowhead at each end.
fn dimension(painter: &egui::Painter, a: Pos2, b: Pos2, col: Color32) {
    let v = b - a;
    let l = v.length();
    if l < 1.0 {
        return;
    }
    let u = v / l;
    let n = vec2(-u.y, u.x);
    painter.line_segment([a, b], Stroke::new(1.2, col));
    let head = 8.0f32.min(l * 0.4);
    for (tip, out) in [(a, -u), (b, u)] {
        painter.add(egui::Shape::convex_polygon(
            vec![tip, tip - out * head + n * head * 0.35, tip - out * head - n * head * 0.35],
            col,
            Stroke::NONE,
        ));
    }
}
