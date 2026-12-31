//! Placing a Single hole on the canvas (#2171, #1047). A hole goes where it is clicked, and a second
//! pick on its face takes it out, unless one of the settings below says otherwise.
//!
//! The Hole's Options › Snap to drawn circles (`hole_in_circle`, on by default, #17222): a pick inside
//! a circle drawn on the face, or on its line, is taken at the circle's centre, and the hole follows
//! that centre as it does when the centre itself is picked. Ctrl or Alt held: no snap.
//!
//! Create Hole › Snap to face and edge centres (`hole_snaps`): the planar face under the cursor offers snap points, the
//! middle of the face and the centres of its round edges (a boss standing on it, a rounded
//! corner, a hole already in it). While the cursor is over the face they show as small marks; a
//! pick within reach of one, or on one of those round edges, is taken at that point, and the mark
//! it takes is named. Sketch points on the face (#657) still come first. Ctrl or Alt held: no snap.
//!
//! Create Hole › Move holes by clicking or dragging (`hole_moves`): every placed hole has a handle at its
//! centre that drags it across the model (snapping as a pick would) and takes it out when
//! clicked, and a pick elsewhere on a face that already has a hole moves the hole there. The handle
//! is the shared placement marker (`place_gizmo`, one per hole through `place_gizmo/hole.rs`, #6818);
//! this file keeps what is the hole's: its snaps, and the moves of its face places.
//!
//! Create Hole › Several holes on one face (`hole_several`): a pick elsewhere on a face that already
//! has a hole adds another hole there (rather than moving it), and a pick on a hole takes it out.
//! Create Hole › Group holes made together (`hole_group`): the holes one Hole dialog makes, two or
//! more, go into a feature folder in History, closed at first.

use solidcraft_engine::geom::prelude::*;
use std::cell::RefCell;
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::Session;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_engine::sketch::CurveKind;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_assembly::SnapKind;
use crate::selection::same_item;
use crate::viewport::{Hit, Proj};
use solidcraft_theme::Tokens;

/// How near (screen points) a pick must come to a snap point to take it.
pub(crate) const POINT_REACH: f32 = 10.0;
/// How near a pick must come to a round edge to take its centre.
pub(crate) const RIM_REACH: f32 = 6.0;
/// The most triangles of one face looked through for its snaps.
const MAX_TRIANGLES: usize = 1 << 18;

/// A place a hole may snap to on a planar face.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snap {
    pub at: Vec3,
    pub kind: SnapKind,
    /// The round edges whose centre it is (a rim split into pieces makes one snap).
    pub rims: Vec<Vec<Vec3>>,
}

thread_local! {
    /// The last face's snaps, with the mesh they were found on (held weakly, so a new mesh at the
    /// same address can't pass for it, and a closed design's is freed).
    static CACHE: RefCell<Option<(Weak<Mesh>, usize, Arc<Vec<Snap>>)>> = const { RefCell::new(None) };
}

/// The snaps of face `face` of mesh `m`: none unless the face is planar.
pub(crate) fn face_snaps(m: &Arc<Mesh>, face: usize) -> Arc<Vec<Snap>> {
    let cached =
        CACHE.with(|c| c.borrow().as_ref().filter(|(mm, f, _)| std::ptr::eq(mm.as_ptr(), Arc::as_ptr(m)) && *f == face).map(|(_, _, s)| s.clone()));
    if let Some(snaps) = cached {
        return snaps;
    }
    let snaps = Arc::new(find_snaps(m, face));
    CACHE.with(|c| *c.borrow_mut() = Some((Arc::downgrade(m), face, snaps.clone())));
    snaps
}

/// The centres of the face's round edges that lie in its plane, and the middle of the face (the
/// centre of its extent, when that is on the face and no round edge's centre is there already).
fn find_snaps(m: &Mesh, face: usize) -> Vec<Snap> {
    let tris: Vec<[Vec3; 3]> =
        m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| **f as usize == face).filter_map(|(t, _)| m.tri(t)).take(MAX_TRIANGLES).collect();
    let Some(&[a, _, _]) = tris.first() else { return Vec::new() };
    // The plane: the triangles' summed normals (counter-clockwise from outside), through a corner.
    let Some(n) = tris.iter().fold(Vec3::ZERO, |s, [p, q, r]| s + (*q - *p).cross(*r - *p)).normalized() else { return Vec::new() };
    let mut bounds = Aabb3::EMPTY;
    tris.iter().flatten().for_each(|p| bounds.add(*p));
    let tol = (bounds.diagonal() * 1e-6).max(1e-7);
    if tris.iter().flatten().any(|p| (*p - a).dot(n).abs() > tol * 10.0) {
        return Vec::new();
    }
    let same = |p: Vec3, q: Vec3| p.dist(q) <= tol * 100.0;
    let mut snaps: Vec<Snap> = Vec::new();
    for e in m.face_edges(face as u32) {
        let Some(pts) = m.edges.get(e) else { continue };
        let Some((c, axis)) = crate::dialogs_assembly::circle_of(pts) else { continue };
        // A circle or an arc in the face's plane (a seam or a slanted rim is no place for a hole).
        if (c - a).dot(n).abs() > tol * 100.0 || axis.dot(n).abs() < 1.0 - 1e-6 {
            continue;
        }
        match snaps.iter_mut().find(|s| same(s.at, c)) {
            Some(s) => s.rims.push(pts.clone()),
            None => snaps.push(Snap { at: c, kind: SnapKind::CircleCenter, rims: vec![pts.clone()] }),
        }
    }
    let c = bounds.center();
    let c = c - n * (c - a).dot(n);
    if on_face(c, n, &tris, tol) && !snaps.iter().any(|s| same(s.at, c)) {
        snaps.insert(0, Snap { at: c, kind: SnapKind::FaceCenter, rims: Vec::new() });
    }
    snaps
}

/// Does `p` (in the plane of normal `n`) lie on one of the triangles?
fn on_face(p: Vec3, n: Vec3, tris: &[[Vec3; 3]], tol: f64) -> bool {
    tris.iter().any(|[a, b, c]| [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (**v - **u).cross(p - **u).dot(n) >= -tol * (**v - **u).len()))
}

/// Is a Single hole being placed: the Hole dialog open on its face input?
pub(crate) fn placing(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| {
        d.active == 0
            && matches!(&d.kind, Kind::Hole { opts, .. } if !opts.multiple)
            && d.active_input().is_some_and(|i| crate::dialogs::snaps_to_points(i.accept))
    })
}

/// Does a Single hole's pick near a sketch point off the picked face take the point, where it lands
/// on the face (the option `hole_off_face_points` of the Hole dialog is on, #34771)?
pub(crate) fn drops_off_face(app: &SolveApp) -> bool {
    app.preferences.hole_off_face_points
}

/// Do picks snap while a Single hole is placed (either setting is on)?
pub(crate) fn snapping(app: &SolveApp) -> bool {
    (app.preferences.hole_snaps || app.preferences.hole_in_circle) && placing(app)
}

/// The distance on screen from `p` to the segment from `a` to `b`.
fn to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let v = b - a;
    let t = if v.length_sq() > 0.0 { ((p - a).dot(v) / v.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + v * t)
}

/// The snap a pick at `pos` takes among `snaps`: the nearest snap point within [`POINT_REACH`],
/// else the centre of the nearest round edge within [`RIM_REACH`].
fn nearest(proj: &Proj, pos: Pos2, snaps: &[Snap]) -> Option<Snap> {
    let point = snaps
        .iter()
        .filter_map(|s| Some((proj.to_screen(s.at)?.distance(pos), s)))
        .filter(|(d, _)| *d <= POINT_REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, s)) = point {
        return Some(s.clone());
    }
    snaps
        .iter()
        .filter_map(|s| {
            let d = s
                .rims
                .iter()
                .flat_map(|r| r.windows(2))
                .filter_map(|w| Some(to_segment(pos, proj.to_screen(*w.first()?)?, proj.to_screen(*w.get(1)?)?)))
                .fold(f32::INFINITY, f32::min);
            (d <= RIM_REACH).then_some((d, s))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| s.clone())
}

/// A pick for a Single hole's face place: taken at a snap of the face under the cursor
/// ([`snap_to_face`]), else at the centre of the drawn circle it is in ([`snap_to_circle`]).
pub(crate) fn snap_hits(app: &SolveApp, proj: &Proj, pos: Pos2, hits: &mut Vec<Hit>) {
    if !snapping(app) || crate::drag_snap::suppressed() {
        return;
    }
    if !(app.preferences.hole_snaps && snap_to_face(app, proj, pos, hits)) && app.preferences.hole_in_circle {
        snap_to_circle(app, proj, pos, hits);
    }
}

/// A pick on a planar face, inside a circle drawn on it or on the circle's line, reaches the
/// circle's centre first: the smallest such circle whose centre is on the face. The centre comes as
/// the sketch point it is, as under a pick near it, so the hole keeps that very point, also where
/// two circles share a centre. Construction and projected circles don't count (a bolt circle, or
/// the outline of the face itself, says nothing about a hole in its middle), nor do circles whose
/// centre their sketch doesn't show.
fn snap_to_circle(app: &SolveApp, proj: &Proj, pos: Pos2, hits: &mut Vec<Hit>) {
    let Some(i) = hits.iter().position(|h| matches!(h, Hit::Face { .. })) else { return };
    let Some(Hit::Face { body, index, point }) = hits.get(i) else { return };
    let st = crate::open_meshing::session_world(&app.session);
    // Every circle the pick is in: its radius, its centre in the world and as a pick, and its
    // sketch's normal.
    let mut around: Vec<(f64, Vec3, Hit, Vec3)> = Vec::new();
    for (sketch, ss) in crate::viewport::visible_sketches(app).into_iter().filter_map(|id| Some((id, st.sketch(id)?))) {
        let at = ss.plane.to_local(*point);
        let shown = crate::dialogs::SnapPoints::of(&ss.sketch);
        for curve in ss.sketch.curves.iter().filter(|c| !c.construction && !c.centerline && c.link.is_none()) {
            let CurveKind::Circle { c, r } = curve.kind else { continue };
            let Some(p) = ss.sketch.points.get(c).filter(|p| shown.takes(p)) else { continue };
            let within = cad_geom::sketch::apart_along(p.pos, at, None).0 <= r;
            let (line, _) = cad_geom::sketch::circle_edge_from_point(p.pos, r, at, false, None);
            if within || proj.to_screen(ss.plane.to_world(line)).is_some_and(|s| s.distance_sq(pos) <= RIM_REACH * RIM_REACH) {
                around.push((r, ss.plane.to_world(p.pos), Hit::SketchPoint { sketch, id: p.id.clone(), at: p.pos }, ss.plane.normal()));
            }
        }
    }
    if around.is_empty() {
        return;
    }
    around.sort_by(|a, b| a.0.total_cmp(&b.0));
    let centres: Vec<Vec3> = around.iter().map(|(_, c, ..)| *c).collect();
    let face = crate::dialogs::FaceSnap::new(&app.session, body, *index, &centres, false);
    let Some((_, _, centre, _)) = around.into_iter().find(|(_, c, _, n)| face.parallel(*n) && face.place_at(*c).is_some()) else { return };
    if !hits.iter().any(|h| crate::viewport::same_target(h, &centre)) {
        hits.insert(i, centre);
    }
}

/// Take the nearest face under the cursor at the snap within reach on it, or at the centre of a
/// round edge the cursor is on (the edge lies between the face and a hole's or a boss's wall, so
/// the face under the cursor may be the wall). Whether there was one.
fn snap_to_face(app: &SolveApp, proj: &Proj, pos: Pos2, hits: &mut Vec<Hit>) -> bool {
    let st = crate::open_meshing::session_world(&app.session);
    let face = hits.iter().position(|h| matches!(h, Hit::Face { .. }));
    let at_face = face.and_then(|i| match hits.get(i) {
        Some(Hit::Face { body, index, .. }) => {
            let m = st.body(body)?.mesh();
            nearest(proj, pos, &face_snaps(&m, *index)).map(|s| (body.clone(), *index, s.at))
        }
        _ => None,
    });
    let on_rim = || {
        hits.iter().find_map(|h| {
            let Hit::Edge { body, index, .. } = h else { return None };
            let m = st.body(body)?.mesh();
            let pts = m.edges.get(*index)?;
            m.edge_faces.get(*index)?.iter().find_map(|f| {
                let snaps = face_snaps(&m, *f as usize);
                snaps.iter().find(|s| s.rims.iter().any(|r| r == pts)).map(|s| (body.clone(), *f as usize, s.at))
            })
        })
    };
    let Some((body, index, point)) = at_face.or_else(on_rim) else { return false };
    let hit = Hit::Face { body, index, point };
    match face {
        Some(i) => {
            if let Some(h) = hits.get_mut(i) {
                *h = hit;
            }
        }
        None => hits.push(hit),
    }
    true
}

/// The snap a face place sits on, if any.
fn snap_under(app: &SolveApp, body: &str, index: usize, point: Vec3) -> (Arc<Vec<Snap>>, Option<Snap>) {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(b) = st.body(body) else { return (Arc::new(Vec::new()), None) };
    let snaps = face_snaps(&b.mesh(), index);
    let on = snaps.iter().find(|s| s.at.dist(point) <= 1e-9 * (1.0 + s.at.len())).cloned();
    (snaps, on)
}

/// The holes placed so far: the index of each one's face place, and where it is. A round face
/// split at its seam is picked as both halves, the one picked first where the hole goes.
pub(crate) fn places(s: &Session, d: &Dialog) -> Vec<(usize, Vec3)> {
    let Some(inp) = d.inputs.first() else { return Vec::new() };
    let mut taken: Vec<Sel> = Vec::new();
    let mut out = Vec::new();
    for (i, x) in inp.items.iter().enumerate() {
        let Sel::Face { point, .. } = x else { continue };
        if taken.iter().any(|t| same_item(t, x)) {
            continue;
        }
        taken.extend(crate::viewport::grouped_selection(s, x));
        out.push((i, *point));
    }
    out
}

/// Move the hole placed by item `i` of the face input to the face place `to`. The place (with the
/// other half of a round face split at its seam) gives way to `to` (with its own). Not onto a face
/// another hole holds: a face takes one Single hole, so that would lose the other one.
pub(crate) fn move_place(d: &mut Dialog, s: &Session, i: usize, to: Sel) -> bool {
    let group = crate::viewport::grouped_selection(s, &to);
    let Some(inp) = d.inputs.first_mut() else { return false };
    let Some(old) = inp.items.get(i).cloned() else { return false };
    let own = crate::viewport::grouped_selection(s, &old);
    let mine = |x: &Sel| own.iter().any(|g| same_item(x, g));
    if inp.items.iter().any(|x| !mine(x) && group.iter().any(|g| same_item(x, g))) {
        return false;
    }
    let at = inp.items.iter().position(&mine).unwrap_or(i);
    inp.items.retain(|x| !mine(x));
    let at = at.min(inp.items.len());
    for (k, x) in group.into_iter().enumerate() {
        inp.items.insert(at + k, x);
    }
    d.error = None;
    true
}

/// What a pick on a face with a hole did to that hole (see [`pick_moves`]).
pub(crate) enum PickMove {
    /// Not a move: the pick goes to the dialog as any pick does.
    No,
    Moved,
    /// Spent, the hole left where it is (the dialog already says why, if anything does).
    Spent,
    /// Spent, the hole left where it is, and why.
    Refused(&'static str),
}

/// Why a pick did not move a hole one reference edge holds: its line leaves the face first.
pub(crate) const HELD_OFF_ITS_LINE: &str = "The reference edge holds this hole on a line that leaves the face before the picked point. Pick where the line crosses the face, or take the edge out to move the hole freely.";

/// A Single hole's face place picked on a face that already has a hole moves that hole there
/// (true), when holes move by clicking. A pick on the hole itself (within its radius) is left to
/// take it out, as before. A hole held along one reference edge goes along it only, and the pick
/// is spent either way (it never takes the hole out instead): when the line leaves the face before
/// the pick, it is refused with why.
pub(crate) fn pick_moves(d: &mut Dialog, s: &Session, sel: &Sel) -> PickMove {
    let Kind::Hole { opts, diameter, .. } = &d.kind else { return PickMove::No };
    let Sel::Face { point, .. } = sel else { return PickMove::No };
    if opts.multiple || d.active != 0 {
        return PickMove::No;
    }
    let radius = s.doc.eval(diameter, ValueKind::Length).ok().filter(|v| v.is_finite() && *v > 0.0).map_or(0.0, |v| v / 2.0);
    let group = crate::viewport::grouped_selection(s, sel);
    let Some(inp) = d.inputs.first() else { return PickMove::No };
    let Some(i) = inp.items.iter().position(|x| group.iter().any(|g| same_item(x, g))) else { return PickMove::No };
    let Some(Sel::Face { point: was, .. }) = inp.items.get(i) else { return PickMove::No };
    if was.dist(*point) <= radius {
        return PickMove::No;
    }
    match crate::hole_refs::freedom(s, d, i) {
        crate::place_gizmo::Freedom::Plane if move_place(d, s, i, sel.clone()) => PickMove::Moved,
        crate::place_gizmo::Freedom::Plane => PickMove::No,
        crate::place_gizmo::Freedom::Line(_) => match crate::hole_refs::drag_to(s, d, i, *point) {
            Ok(()) => PickMove::Moved,
            Err(crate::hole_refs::Stuck::OffFace) => PickMove::Refused(HELD_OFF_ITS_LINE),
            // A distance that does not evaluate shows its own error.
            Err(crate::hole_refs::Stuck::Not) => PickMove::Spent,
        },
    }
}

/// Whether this dialog's faces take several Single holes (Preferences): a new Hole in Single
/// placement. Editing a Hole keeps its one place.
pub(crate) fn several(app: &SolveApp, d: &Dialog) -> bool {
    app.preferences.hole_several && d.editing.is_none() && matches!(&d.kind, Kind::Hole { opts, .. } if !opts.multiple)
}

/// The items of the face input that are holes when a face takes several: each pick, but not the
/// other pieces of a round face split at its seam that a pick brought in with it (nor the same
/// pick twice).
pub(crate) fn several_places(s: &Session, items: &[Sel]) -> Vec<usize> {
    let mut pieces: Vec<Sel> = Vec::new();
    let mut out = Vec::new();
    for (i, x) in items.iter().enumerate() {
        if !matches!(x, Sel::Face { .. }) || pieces.contains(x) {
            continue;
        }
        pieces.extend(crate::viewport::grouped_selection(s, x));
        out.push(i);
    }
    out
}

/// Set the face input to the holes `places`, in order, each with the other pieces of its surface
/// (once), and the input's other items after them.
fn set_places(s: &Session, d: &mut Dialog, places: Vec<Sel>) {
    let Some(inp) = d.inputs.first_mut() else { return };
    let others: Vec<Sel> = inp.items.iter().filter(|x| !matches!(x, Sel::Face { .. })).cloned().collect();
    let mut items: Vec<Sel> = Vec::new();
    for p in places {
        for x in crate::viewport::grouped_selection(s, &p) {
            if !items.contains(&x) {
                items.push(x);
            }
        }
    }
    items.extend(others);
    inp.items = items;
    d.error = None;
}

/// The holes of the face input when a face takes several, in order.
fn several_list(s: &Session, d: &Dialog) -> Vec<Sel> {
    let items = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    several_places(s, items).into_iter().filter_map(|i| items.get(i).cloned()).collect()
}

/// Move hole `n` (of `several_list`) to `to`, or take it out.
fn several_change(s: &Session, d: &mut Dialog, n: usize, to: Option<Sel>) {
    let mut places = several_list(s, d);
    if n >= places.len() {
        return;
    }
    match to {
        Some(to) => places[n] = to,
        None => {
            places.remove(n);
        }
    }
    set_places(s, d, places);
}

/// Move the hole placed by item `i` of the face input to `to`, or take it out, when a face takes
/// several: the placement marker names a hole by its item (see `place_gizmo/hole.rs`). False when
/// item `i` places no hole.
pub(crate) fn several_change_item(s: &Session, d: &mut Dialog, i: usize, to: Option<Sel>) -> bool {
    let items = d.inputs.first().map(|inp| inp.items.as_slice()).unwrap_or_default();
    let Some(n) = several_places(s, items).iter().position(|&k| k == i) else { return false };
    several_change(s, d, n, to);
    true
}

/// When a face takes several Single holes (Preferences), a face pick adds a hole there, or takes
/// out the hole it lands on (within its radius). True when the pick was taken so.
pub(crate) fn pick_several(app: &SolveApp, d: &mut Dialog, sel: &Sel) -> bool {
    if !several(app, d) || d.active != 0 {
        return false;
    }
    let Kind::Hole { diameter, .. } = &d.kind else { return false };
    let Sel::Face { point, .. } = sel else { return false };
    let s = &app.session;
    let radius = s.doc.eval(diameter, ValueKind::Length).ok().filter(|v| v.is_finite() && *v > 0.0).map_or(0.0, |v| v / 2.0);
    let group = crate::viewport::grouped_selection(s, sel);
    let mut places = several_list(s, d);
    let on =
        places.iter().position(|p| matches!(p, Sel::Face { point: at, .. } if at.dist(*point) <= radius) && group.iter().any(|g| same_item(g, p)));
    match on {
        Some(n) => {
            places.remove(n);
        }
        None => places.push(sel.clone()),
    }
    set_places(s, d, places);
    true
}

/// The features the Hole commands among `replies` made, in order.
pub(crate) fn holes_made(replies: &[(String, serde_json::Value)]) -> Vec<u64> {
    replies.iter().filter(|(id, _)| id == "solid.hole").filter_map(|(_, reply)| reply.get("feature").and_then(serde_json::Value::as_u64)).collect()
}

/// With Group holes made together on (Preferences), the holes one Hole dialog made (two or more)
/// go into a feature folder in History, closed at first: opened, each hole is edited on its own.
/// The folder sits where the holes went (inside the folder they were added to, if any).
pub(crate) fn group_made(app: &mut SolveApp, d: &Dialog, made: Vec<u64>) {
    if !app.preferences.hole_group || d.editing.is_some() || !matches!(d.kind, Kind::Hole { .. }) || made.len() < 2 {
        return;
    }
    let parent = made.first().and_then(|first| app.session.doc.timeline_groups.iter().find(|g| g.features.contains(first))).map(|g| g.id);
    // With a parameter pulled in the window they are one step already.
    let made_count = if crate::hole_params::any(&d.kind) { 1 } else { made.len() };
    match app.run("timeline.group", serde_json::json!({"name": "Holes", "features": made, "parent": parent})) {
        Ok(reply) => {
            if let Some(id) = reply.get("group").and_then(solidcraft_engine::doc::ids::ObjectId::from_json) {
                crate::timeline_folders::set_open(app, id, false);
            }
            // Keep one Undo step for all holes from this dialog, with folder creation after it.
            let undo = &mut app.session.undo;
            let first_hole =
                undo.len().checked_sub(made_count + 1).filter(|&first| undo[first..undo.len() - 1].iter().all(|step| step.label == "Hole"));
            if let Some(first_hole) = first_hole {
                let folder_step = undo.pop();
                if let Some(folder_step) = folder_step {
                    drop(undo.drain(first_hole + 1..));
                    undo.push(folder_step);
                }
            }
        }
        // The holes stand; only the folder is missing.
        Err(error) => app.set_status(error, true),
    }
}

/// Take out the hole placed by item `i` of the face input (with the other half of a round face
/// split at its seam).
pub(crate) fn remove_place(d: &mut Dialog, s: &Session, i: usize) {
    let Some(inp) = d.inputs.first_mut() else { return };
    let Some(old) = inp.items.get(i).cloned() else { return };
    let own = crate::viewport::grouped_selection(s, &old);
    inp.items.retain(|x| !own.iter().any(|g| same_item(x, g)));
    d.error = None;
}

/// The snap points of the face under the cursor while a Single hole is placed, and the one a
/// pick there takes, named. Called by the canvas after the placement handles.
pub(crate) fn marks(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if !snapping(app) {
        return;
    }
    let t = Tokens::get();
    // The centre of a drawn circle, which a pick anywhere inside the circle takes.
    if app.preferences.hole_in_circle
        && let Some(Hit::SketchPoint { sketch, id, .. }) = &app.viewport.hover
        && let Some(ss) = crate::open_meshing::session_world(&app.session).sketch(*sketch)
        && let Some(at) = ss.sketch.points.iter().position(|p| p.id == *id)
        && ss.sketch.curves.iter().any(|c| !c.construction && matches!(c.kind, CurveKind::Circle { c, .. } if c == at))
        && let Some(c) = ss.sketch.points.get(at).and_then(|p| proj.to_screen(ss.plane.to_world(p.pos)))
    {
        let name = solidcraft_ui_text::tr_label(crate::dialogs_assembly::snap_name(SnapKind::CircleCenter));
        crate::icons::markers::snap(painter, c, None, SnapKind::CircleCenter, t.hover_profile_edge, Some(name));
    }
    let Some(Hit::Face { body, index, point }) = &app.viewport.hover else { return };
    if !app.preferences.hole_snaps {
        return;
    }
    let (snaps, on) = snap_under(app, body, *index, *point);
    for s in snaps.iter() {
        let Some(c) = proj.to_screen(s.at) else { continue };
        if on.as_ref().is_some_and(|o| o.at == s.at) {
            let name = solidcraft_ui_text::tr_label(crate::dialogs_assembly::snap_name(s.kind));
            crate::icons::markers::snap(painter, c, None, s.kind, t.hover_profile_edge, Some(name));
        } else {
            crate::icons::markers::snap_hint(painter, c, s.kind, t.manipulator);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::Vec3;

    /// A square face (two triangles) at z = 5 with a round edge about (2, 3) on it.
    fn mesh() -> Mesh {
        let p = |x: f64, y: f64| Vec3::new(x, y, 5.0);
        let rim: Vec<Vec3> = (0..=16).map(|k| f64::from(k) * std::f64::consts::TAU / 16.0).map(|a| p(2.0 + a.det_cos(), 3.0 + a.det_sin())).collect();
        Mesh {
            positions: vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            tri_face: vec![0, 0],
            edges: vec![vec![p(0.0, 0.0), p(10.0, 0.0)], rim],
            edge_faces: vec![vec![0], vec![0, 1]],
            ..Mesh::default()
        }
    }

    #[test]
    fn a_planar_face_snaps_to_its_middle_and_its_round_edges_centres() {
        let snaps = find_snaps(&mesh(), 0);
        let at: Vec<(SnapKind, Vec3)> = snaps.iter().map(|s| (s.kind, s.at)).collect();
        assert_eq!(at.len(), 2, "{at:?}");
        assert!(at[0].0 == SnapKind::FaceCenter && at[0].1.dist(Vec3::new(5.0, 5.0, 5.0)) < 1e-9, "{at:?}");
        assert!(at[1].0 == SnapKind::CircleCenter && at[1].1.dist(Vec3::new(2.0, 3.0, 5.0)) < 1e-9, "{at:?}");
        assert!(find_snaps(&mesh(), 7).is_empty(), "no triangles, no snaps");
    }

    #[test]
    fn a_curved_face_has_no_snaps() {
        let mut m = mesh();
        if let Some(p) = m.positions.get_mut(2) {
            p.z = 6.0;
        }
        assert!(find_snaps(&m, 0).is_empty());
    }
}
