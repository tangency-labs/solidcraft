//! Snapping while a part is dragged in Assemble mode (#28099): the dragged part's points (its
//! faces' corners, the middles of their straight edges, their centres and the centres of round
//! edges, a cylinder's end centres) land on the same kinds of points of the other parts when the pointer
//! brings them within a few pixels: centre to centre, centre to middle, corner to corner. A
//! centre whose round edge or face has an axis also slides onto another part's parallel axis
//! (a pin over a hole). The points are the ones point inputs already snap to
//! (`solidcraft_engine::snap`), so a hole's centre is the same point here as in Move or Measure.
//!
//! A flat face of the dragged part also comes flush against a flat face of another part that it
//! faces, when the gap closes to within a few pixels and the two overlap
//! (`solidcraft_viewport::point_snap::snap_faces`): the part goes on along that face's normal until
//! the two lie in one plane, and both faces light up. The faces' planes come from their exact
//! outlines, as their points do.
//!
//! Only the drag's translation changes: the frame still runs `occurrence.drag`, so a snapped drop
//! is captured in the drag's one undo step. The snap bar (the mode's options panel) turns each
//! kind on or off for the session. This is the one place that decides a snap, so it can move onto
//! Align's picks later without the drag changing.

use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Mat, ModelBody, apply_point, mat_inverse};
use solidcraft_engine::snap::{SnapKind, snap_points_from};
use solidcraft_math::plane_geom::{FlatOutline, FlushTarget, flush_gap};
use solidcraft_values::Vec3;
use solidcraft_viewport::point_snap::{FaceGap, SnapPoint, snap_faces, snap_points};

use crate::SolveApp;
use crate::viewport::Proj;

/// How close on screen (points) a dragged point comes to another before it snaps.
pub const REACH: f32 = 10.0;

/// Most faces of the other parts read for points when a drag starts: a large assembly snaps to
/// the parts read first rather than stall the press. Forms' Snap to points reads as many.
pub(crate) const MAX_FACES: usize = 1500;

/// Most faces of the dragged part read for points (after the grabbed one).
const MAX_OWN_FACES: usize = 300;

/// Which snaps are on. All of them by default; the snap bar turns them off and on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kinds {
    /// Centres of holes, circles, cylinders' ends and flat faces.
    pub centres: bool,
    /// Middles of straight edges.
    pub middles: bool,
    /// Corners.
    pub corners: bool,
    /// A centre onto a parallel axis.
    pub axes: bool,
    /// A flat face flush onto a flat face it faces.
    pub faces: bool,
}

impl Default for Kinds {
    fn default() -> Self {
        Self { centres: true, middles: true, corners: true, axes: true, faces: true }
    }
}

impl Kinds {
    fn takes(self, kind: SnapKind) -> bool {
        match kind {
            SnapKind::Centre | SnapKind::FaceCentre => self.centres,
            SnapKind::Middle => self.middles,
            SnapKind::End | SnapKind::Vertex => self.corners,
        }
    }

    /// Whether any snap is on.
    pub fn any(self) -> bool {
        self.centres || self.middles || self.corners || self.axes || self.faces
    }
}

/// A point a snap can use: where it is, what it is and, for a centre, its axis.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub at: Vec3,
    pub kind: SnapKind,
    pub axis: Option<Vec3>,
}

/// What a drag snaps with: the dragged part's points and flat faces in its placement's own
/// coordinates, and the other parts' in the world, read once when the drag starts.
#[derive(Clone, Debug, Default)]
pub struct Points {
    pub own: Vec<Point>,
    pub targets: Vec<Point>,
    /// The dragged part's flat faces, and which face each is (body, index).
    pub own_faces: Vec<FlatOutline>,
    pub own_names: Vec<(String, usize)>,
    /// The other parts' flat faces, made ready once to be met flush, and which face each is.
    pub target_faces: Vec<FlushTarget>,
    pub target_names: Vec<(String, usize)>,
}

/// A face snap found for one frame: the move that puts the dragged part's face flush on the other
/// part's, and the two faces (body, index), lit while the drag lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct Flush {
    pub delta: Vec3,
    pub own: (String, usize),
    pub target: (String, usize),
}

/// A snap found for one frame: the move that puts the dragged point on the target, and the
/// target (where the marker is drawn).
#[derive(Clone, Copy, Debug)]
pub struct Snapped {
    pub delta: Vec3,
    pub at: Vec3,
    pub kind: SnapKind,
}

/// A flat face's exact outline from the snap points its exact edges give it (`snap_points_from` on
/// the face): its outward normal, its corners and edge middles, and each round edge as its centre
/// and a point on its rim. `None` for a face that is not flat (it has no face centre). The
/// face centre itself, found from the face's triangles, is left out.
pub(crate) fn flat_outline(found: &[(solidcraft_engine::snap::SnapPoint, solidcraft_engine::snap::SnapSource)]) -> Option<FlatOutline> {
    let normal = found.iter().find(|(p, _)| p.kind == SnapKind::FaceCentre).and_then(|(_, from)| from.normal)?;
    let mut outline = FlatOutline { normal, ..Default::default() };
    for (p, from) in found.iter().filter(|(_, from)| from.normal.is_some()) {
        match (p.kind, from.edge) {
            (SnapKind::FaceCentre, _) => {}
            (SnapKind::Centre, Some(rim)) => outline.circles.push((p.at, rim)),
            (SnapKind::Centre, None) => {}
            _ => outline.points.push(p.at),
        }
    }
    (!outline.points.is_empty() || !outline.circles.is_empty()).then_some(outline)
}

/// The points of the face `index` of `body` (world coordinates), with a centre's axis, and the
/// face's exact outline when it is flat ([`flat_outline`]).
fn face_points(app: &SolveApp, body: &str, index: usize, on: Vec3) -> (Vec<Point>, Option<FlatOutline>) {
    let face = Sel::Face { body: body.to_string(), index, point: on };
    let found = snap_points_from(&app.session, &face);
    let flat = flat_outline(&found);
    let points =
        found.into_iter().map(|(p, from)| Point { at: p.at, kind: p.kind, axis: from.normal.filter(|_| p.kind == SnapKind::Centre) }).collect();
    (points, flat)
}

/// Each face of `bodies`, body by body, while the budget the body draws on lasts: `budget` names
/// the entry of `left` a body draws on, or `None` to pass it by, and `visit` gets the body, that
/// entry and the face's index. The points of a face come from its exact shape (by
/// `solidcraft_engine::snap`), so a budget keeps a large model from stalling the press.
pub(crate) fn for_each_face(
    bodies: &[ModelBody],
    left: &mut [usize],
    budget: impl Fn(&ModelBody) -> Option<usize>,
    mut visit: impl FnMut(&ModelBody, usize, usize),
) {
    for b in bodies {
        let Some(drew) = budget(b) else { continue };
        let Some(left) = left.get_mut(drew) else { continue };
        let faces = b.body.face_count().min(*left);
        *left -= faces;
        for f in 0..faces {
            visit(b, drew, f);
        }
    }
}

/// The points a drag of the placement `path` snaps with: those of every face of its bodies, the
/// grabbed one (`body`'s face `face`, grabbed at `at`) first. The parts that move with it
/// (`group`, by placement path) offer none. Where nothing else is shown, as when a whole assembly is
/// dragged, there is nothing to snap to and no face is read (#35177).
pub fn gather(app: &SolveApp, path: &[u64], group: &[Vec<u64>], body: &str, face: usize, at: Vec3) -> Points {
    let Some(inv) = app.session.occurrence_placement(path).ok().and_then(|x| mat_inverse(&x.world)) else { return Points::default() };
    let world = crate::open_meshing::session_world(&app.session);
    // Each body's placement path: a body under `path` moves with the drag, as does one under a
    // member of `group`.
    let paths: std::collections::HashMap<String, Vec<u64>> =
        app.session.doc.body_frames(&app.session.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let placed = |name: &str| paths.get(name);
    // The dragged part's own bodies draw on the first budget, shown or not; the other shown
    // parts on the second.
    const OWN: usize = 0;
    let budget = |b: &ModelBody| {
        let place = placed(&b.name);
        if place.is_some_and(|p| p.starts_with(path)) {
            Some(OWN)
        } else if place.is_some_and(|p| group.iter().any(|g| p.starts_with(g))) || !crate::viewport::body_shown(app, &b.name) {
            None
        } else {
            Some(1)
        }
    };
    if !world.bodies.iter().any(|b| budget(b).is_some_and(|drew| drew != OWN)) {
        return Points::default();
    }
    let (mut own, grabbed) = face_points(app, body, face, at);
    let mut own_faces: Vec<(String, usize, FlatOutline)> = grabbed.into_iter().map(|f| (body.to_string(), face, f)).collect();
    let (mut targets, mut target_faces, mut target_names) = (Vec::new(), Vec::new(), Vec::new());
    for_each_face(&world.bodies, &mut [MAX_OWN_FACES, MAX_FACES], budget, |b, drew, f| {
        let mine = drew == OWN;
        if mine && b.name == body && f == face {
            return;
        }
        let (points, flat) = face_points(app, &b.name, f, Vec3::ZERO);
        if mine {
            own.extend(points);
            own_faces.extend(flat.map(|flat| (b.name.clone(), f, flat)));
        } else {
            targets.extend(points);
            // A target's plane and extent are worked out here, once, not on every frame.
            if let Some(target) = flat.as_ref().and_then(FlatOutline::flush_target) {
                target_faces.push(target);
                target_names.push((b.name.clone(), f));
            }
        }
    });
    let local = |p: Vec3| apply_point(&inv, p);
    let own = own.into_iter().map(|p| Point { at: local(p.at), kind: p.kind, axis: p.axis.map(|a| local(a) - local(Vec3::ZERO)) }).collect();
    let own_names = own_faces.iter().map(|(name, f, _)| (name.clone(), *f)).collect();
    let own_faces = own_faces.into_iter().map(|(_, _, flat)| placed_outline(&flat, local)).collect();
    Points { own, targets, own_faces, own_names, target_faces, target_names }
}

/// Faces whose normals are closer to opposite than this (1 + cos) face each other: within about
/// a degree.
const FACING: f64 = 2e-4;

/// How the flat face `moving`, moved on by `by`, comes flush on `target` (the face query
/// [`snap_faces`] asks): `None` unless the two face each other and overlap.
fn face_gap(moving: &FlatOutline, by: Vec3, target: &FlushTarget) -> Option<FaceGap> {
    let (gap, normal) = flush_gap(moving, by, target, FACING)?;
    Some(FaceGap { gap, normal, at: moving.anchor()? + by })
}

/// The face snap for a frame that would move the dragged placement (now at `world`) by `delta`,
/// seen through `proj` looking along `view`, when the snap bar has Faces on: a flat face of the
/// part flush on a flat face of another part it faces, within [`REACH`].
pub fn flush(points: &Points, kinds: Kinds, proj: &Proj, view: Vec3, world: &Mat, delta: Vec3) -> Option<Flush> {
    if !kinds.faces || points.own_faces.is_empty() {
        return None;
    }
    let moving: Vec<FlatOutline> = points.own_faces.iter().map(|f| placed_outline(f, |p| apply_point(world, p))).collect();
    let found = snap_faces(&moving, &points.target_faces, delta, view, REACH, |p| proj.to_screen(p).map(|s| (s.x, s.y)), face_gap)?;
    let (own, target) = (points.own_names.get(found.from)?, points.target_names.get(found.to)?);
    Some(Flush { delta: found.delta, own: own.clone(), target: target.clone() })
}

/// `flat` placed by the point map `place` (a placement's matrix or its inverse): its points, its
/// circles' centres and rims, and its normal as the difference of two placed points.
fn placed_outline(flat: &FlatOutline, place: impl Fn(Vec3) -> Vec3) -> FlatOutline {
    FlatOutline {
        normal: place(flat.normal) - place(Vec3::ZERO),
        points: flat.points.iter().map(|p| place(*p)).collect(),
        circles: flat.circles.iter().map(|(c, rim)| (place(*c), place(*rim))).collect(),
    }
}

/// The snap for a frame that would move the dragged placement (now at `world`) by `delta`, seen
/// through `proj` looking along `view`: the kinds the snap bar has on, picked on screen by
/// `solidcraft_viewport::point_snap` within [`REACH`].
pub fn snap(points: &Points, kinds: Kinds, proj: &Proj, view: Vec3, world: &Mat, delta: Vec3) -> Option<Snapped> {
    if !kinds.any() || points.own.is_empty() {
        return None;
    }
    let origin = apply_point(world, Vec3::ZERO);
    let taking = |p: &Point, at: Vec3, axis: Option<Vec3>| SnapPoint { at, point: kinds.takes(p.kind), axis: axis.filter(|_| kinds.axes) };
    let moving: Vec<SnapPoint> =
        points.own.iter().map(|p| taking(p, apply_point(world, p.at), p.axis.map(|a| apply_point(world, a) - origin))).collect();
    let fixed: Vec<SnapPoint> = points.targets.iter().map(|p| taking(p, p.at, p.axis)).collect();
    let found = snap_points(&moving, &fixed, delta, view, REACH, |p| proj.to_screen(p).map(|s| (s.x, s.y)))?;
    let kind = if found.on_axis { SnapKind::Centre } else { points.targets.get(found.to)?.kind };
    Some(Snapped { delta: found.delta, at: found.at, kind })
}

/// Whether the snap bar shows: in Assemble mode, with no sketch open.
pub fn bar_shown(app: &SolveApp) -> bool {
    app.session.assembling() && app.session.active_sketch.is_none()
}

/// The snap bar: one checkbox per kind of snap a dragged part takes, the rows of Assemble mode's
/// card (`environment::show_card`).
pub(crate) fn rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    let k = app.viewport.assemble_snap;
    let clicked = crate::ui_kit::section(ui, "assemble_snap", tr!("ui.assemble_snap"), true, |ui| {
        [
            crate::ui_kit::checkbox_row(ui, "assemble_snap_centres", tr!("ui.assemble_snap_centres"), k.centres),
            crate::ui_kit::checkbox_row(ui, "assemble_snap_middles", tr!("ui.assemble_snap_middles"), k.middles),
            crate::ui_kit::checkbox_row(ui, "assemble_snap_corners", tr!("ui.assemble_snap_corners"), k.corners),
            crate::ui_kit::checkbox_row(ui, "assemble_snap_axes", tr!("ui.assemble_snap_axes"), k.axes),
            crate::ui_kit::checkbox_row(ui, "assemble_snap_faces", tr!("ui.assemble_snap_faces"), k.faces),
        ]
    });
    let Some([centres, middles, corners, axes, faces]) = clicked else { return };
    let k = &mut app.viewport.assemble_snap;
    k.centres ^= centres;
    k.middles ^= middles;
    k.corners ^= corners;
    k.axes ^= axes;
    k.faces ^= faces;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The square 0..10 at `z` facing up or down, by its four corners.
    fn square(z: f64, up: bool) -> FlatOutline {
        let points = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| Vec3::new(x, y, z)).to_vec();
        FlatOutline { normal: Vec3::new(0.0, 0.0, if up { 1.0 } else { -1.0 }), points, circles: Vec::new() }
    }

    /// Seen from the side, one screen unit per model unit: x across, z up.
    fn side_on(p: Vec3) -> Option<(f32, f32)> {
        Some((p.x as f32, -p.z as f32))
    }

    /// A part's bottom face brought within reach of another's top face, overlapping it, lands
    /// flush on it through the faces' exact outlines: the move goes on along the top face's normal
    /// by exactly the gap. Facing the same way, or beside it with no overlap: nothing.
    #[test]
    fn a_bottom_face_lands_flush_on_the_top_face_it_overlaps() {
        let top = [square(10.0, true).flush_target().expect("a target")];
        let view = Vec3::new(0.0, -1.0, 0.0);
        let snap = |moving: &[FlatOutline], delta| snap_faces(moving, &top, delta, view, 3.0, side_on, face_gap).map(|f| f.delta);
        assert_eq!(snap(&[square(12.0, false)], Vec3::new(3.0, 0.0, -0.5)), Some(Vec3::new(3.0, 0.0, -2.0)));
        assert_eq!(snap(&[square(12.0, true)], Vec3::ZERO), None);
        assert_eq!(snap(&[square(12.0, false)], Vec3::new(20.0, 0.0, -1.0)), None);
    }
}
