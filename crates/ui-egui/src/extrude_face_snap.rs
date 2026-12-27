//! Extrude's distance arrow stops at faces (#2398). While the arrow is dragged, a flat face
//! parallel to the profile takes the distance once the arrow's tip comes within a few screen
//! points of its plane: the distance becomes exactly the face's, and the face is outlined. A
//! cut dragged through a block so stops at the block's far side, and the outline shows it got
//! there. Only faces over the profile's footprint count (seen along the arrow), so faces off to
//! the side of the profile don't catch the arrow. Holding Alt or Ctrl (the free drag) turns
//! this off with the round steps. Preferences › Tools › `extrude_arrow_face_stops` (on by
//! default) turns it off for good: the arrow then moves in round steps only, as before.
//!
//! The distance stays a distance: the face is not stored with the extrude (To Object does that).

use solidcraft_engine::geom::SliceSort as _;
use std::cell::RefCell;
use std::sync::{Arc, Weak};

use cad_values::{Plane, Vec2, Vec3};
use egui::{Pos2, Stroke};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::geom::{Aabb3, Mesh, prelude::*};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

/// How near (screen points) the arrow's tip must come to a face's plane to stop there.
pub const SNAP_PX: f32 = 8.0;
/// How closely (cosine) a face's normal must follow the arrow to count as parallel.
const PARALLEL: f64 = 1.0 - 1e-6;
/// The most faces looked at in one model, and the most points kept of each.
const MAX_FACES: usize = 20_000;
const MAX_POINTS: usize = 4_096;

/// A face the arrow can stop at: `distance` along the arrow from its base to the face's plane.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub body: String,
    pub face: usize,
    pub distance: f64,
}

/// A flat face of a body: a point on it, its unit normal and its corners' bounds.
#[derive(Clone, Debug)]
struct FlatFace {
    body: String,
    face: usize,
    point: Vec3,
    normal: Vec3,
    points: Vec<Vec3>,
}

/// What is known of the bodies of the last model state looked at (held weakly: a closed design's
/// is freed), by body: its mesh's box and its flat faces, each worked out when first asked.
#[derive(Default)]
struct Known {
    state: Weak<ModelState>,
    boxes: Vec<Option<Option<Aabb3>>>,
    faces: Vec<Option<Arc<Vec<FlatFace>>>>,
}

impl Known {
    /// What is known of `st`'s bodies: forgotten when the state is another.
    fn of(&mut self, st: &Arc<ModelState>) -> &mut Self {
        if !std::ptr::eq(self.state.as_ptr(), Arc::as_ptr(st)) {
            *self = Known { state: Arc::downgrade(st), boxes: vec![None; st.bodies.len()], faces: vec![None; st.bodies.len()] };
        }
        self
    }

    /// The flat faces of body `i`.
    fn faces(&mut self, st: &ModelState, i: usize) -> Arc<Vec<FlatFace>> {
        let (Some(slot), Some(b)) = (self.faces.get_mut(i), st.bodies.get(i)) else { return Arc::default() };
        #[cfg(test)]
        if slot.is_none() {
            BODIES_FACED.with(|n| n.borrow_mut().push(b.name.clone()));
        }
        slot.get_or_insert_with(|| Arc::new(flat_faces_of(&b.name, &b.mesh()))).clone()
    }

    /// The box of body `i`'s mesh, which holds every point of its faces; None when a corner is
    /// not a finite number, and the body's faces are then all looked at.
    fn bounds(&mut self, st: &ModelState, i: usize) -> Option<Aabb3> {
        let (Some(slot), Some(b)) = (self.boxes.get_mut(i), st.bodies.get(i)) else { return None };
        *slot.get_or_insert_with(|| {
            let bx = b.mesh().bounds();
            [bx.min, bx.max].iter().all(|c| c.is_finite()).then_some(bx)
        })
    }
}

thread_local! {
    /// The face the arrow stopped at this frame (for the outline, scenarios and tests).
    static CURRENT: RefCell<Option<Stop>> = const { RefCell::new(None) };
    /// The boxes and flat faces of the last model state's bodies.
    static KNOWN: RefCell<Known> = RefCell::new(Known::default());
}

#[cfg(test)]
thread_local! {
    static BODIES_FACED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The bodies whose flat faces were worked out on this thread, in turn (tests).
#[cfg(test)]
pub(crate) fn bodies_faced() -> Vec<String> {
    BODIES_FACED.with(|n| n.borrow().clone())
}

/// The face the arrow stopped at in the last frame drawn, if any.
#[cfg(test)]
pub fn current() -> Option<Stop> {
    CURRENT.with(|c| c.borrow().clone())
}

pub(crate) fn set(stop: Option<Stop>) {
    CURRENT.with(|c| *c.borrow_mut() = stop);
}

/// The flat faces of a mesh: per face, the plane its triangles lie in (within a tolerance
/// scaled to the mesh) and its points.
fn flat_faces_of(body: &str, m: &Mesh) -> Vec<FlatFace> {
    let mut by_face: Vec<(Vec3, Vec<Vec3>)> = Vec::new();
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let f = *f as usize;
        if f >= MAX_FACES {
            continue;
        }
        let Some([a, b, c]) = m.tri(t) else { continue };
        if by_face.len() <= f {
            by_face.resize_with(f + 1, || (Vec3::ZERO, Vec::new()));
        }
        let Some((n, pts)) = by_face.get_mut(f) else { continue };
        *n += (b - a).cross(c - a);
        if pts.len() + 3 <= MAX_POINTS {
            pts.extend([a, b, c]);
        }
    }
    let tol = (m.bounds().diagonal() * 1e-6).max(1e-7) * 10.0;
    by_face
        .into_iter()
        .enumerate()
        .filter_map(|(face, (n, points))| {
            let normal = n.normalized()?;
            let point = *points.first()?;
            let flat = points.iter().all(|p| (*p - point).dot(normal).abs() <= tol);
            (flat && normal.is_finite()).then(|| FlatFace { body: body.to_string(), face, point, normal, points })
        })
        .collect()
}

/// The bounds, in the plane's own coordinates, of `points` seen along the plane's normal.
fn bounds_2d(plane: &Plane, points: impl IntoIterator<Item = Vec3>) -> Option<(Vec2, Vec2)> {
    let mut out: Option<(Vec2, Vec2)> = None;
    for p in points {
        let q = plane.to_local(p);
        if !(q.x.is_finite() && q.y.is_finite()) {
            continue;
        }
        out = Some(match out {
            None => (q, q),
            Some((lo, hi)) => (Vec2::new(lo.x.min(q.x), lo.y.min(q.y)), Vec2::new(hi.x.max(q.x), hi.y.max(q.y))),
        });
    }
    out
}

/// What the extrude starts from, as world points: its profiles' outlines, or its faces' points.
fn footprint(app: &SolveApp, d: &Dialog, st: &ModelState, known: &mut Known) -> Vec<Vec3> {
    let mut out = Vec::new();
    for item in d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default() {
        match item {
            Sel::Profile { sketch, index } => {
                let (Some(ss), Some(plane)) = (st.sketch(*sketch), crate::canvas::profile_plane(app, *sketch)) else { continue };
                if let Some(p) = ss.profiles.get(*index) {
                    out.extend(p.region.outer.polyline(1e-2).into_iter().take(MAX_POINTS).map(|q| plane.to_world(q)));
                }
            }
            Sel::Face { body, index, .. } => {
                // The first body of that name with that flat face, in the model's order.
                let face = (0..st.bodies.len())
                    .filter(|i| st.bodies.get(*i).is_some_and(|b| b.name == *body))
                    .find_map(|i| known.faces(st, i).iter().find(|f| f.face == *index).cloned());
                if let Some(f) = face {
                    out.extend(f.points.iter().copied());
                }
            }
            _ => {}
        }
    }
    out
}

/// The faces the open extrude's arrow (from `base` along `n`) can stop at: flat faces of shown
/// bodies, parallel to the arrow, off the base's own plane, over the footprint.
pub(crate) fn stops(app: &SolveApp, d: &Dialog, base: Vec3, n: Vec3) -> Vec<Stop> {
    if !app.preferences.extrude_arrow_face_stops || !matches!(d.kind, Kind::Extrude { .. }) {
        return Vec::new();
    }
    let Some(plane) = Plane::from_normal(base, n) else { return Vec::new() };
    let Ok(st) = app.session.world_state() else { return Vec::new() };
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        let known = known.of(&st);
        let Some((lo, hi)) = bounds_2d(&plane, footprint(app, d, &st, known)) else { return Vec::new() };
        let size = lo.dist(hi).max(1.0);
        let tol = size * 1e-6;
        let over = |(flo, fhi): (Vec2, Vec2), margin: f64| {
            flo.x <= hi.x + tol + margin && fhi.x >= lo.x - tol - margin && flo.y <= hi.y + tol + margin && fhi.y >= lo.y - tol - margin
        };
        let mut out = Vec::new();
        for (i, b) in st.bodies.iter().enumerate() {
            if !app.body_visible(&b.name) {
                continue;
            }
            // Every point of a body's faces is in its box, so a body whose box, seen along the
            // arrow, misses the footprint has no face over it: its faces are not worked out. A
            // design of thousands of bodies took a tenth of a second to find every flat face of
            // every body when the arrow was first pressed. The box is taken a little wider, for
            // the rounding of points projected one by one.
            if let Some(bx) = known.bounds(&st, i)
                && let Some(seen) = bounds_2d(&plane, box_corners(&bx))
                && !over(seen, (seen.0.x.abs().max(seen.0.y.abs()).max(seen.1.x.abs()).max(seen.1.y.abs()) * 1e-9).max(tol))
            {
                continue;
            }
            for f in known.faces(&st, i).iter().filter(|f| f.normal.dot(n).abs() >= PARALLEL) {
                let distance = (f.point - base).dot(n);
                if !distance.is_finite() || distance.abs() <= tol {
                    continue;
                }
                if bounds_2d(&plane, f.points.iter().copied()).is_some_and(|seen| over(seen, 0.0)) {
                    out.push(Stop { body: f.body.clone(), face: f.face, distance });
                }
            }
        }
        out.sort_by_erased(|a, b| a.distance.total_cmp(&b.distance));
        out
    })
}

/// The eight corners of a box.
fn box_corners(b: &Aabb3) -> [Vec3; 8] {
    let (lo, hi) = (b.min, b.max);
    [
        Vec3::new(lo.x, lo.y, lo.z),
        Vec3::new(hi.x, lo.y, lo.z),
        Vec3::new(lo.x, hi.y, lo.z),
        Vec3::new(hi.x, hi.y, lo.z),
        Vec3::new(lo.x, lo.y, hi.z),
        Vec3::new(hi.x, lo.y, hi.z),
        Vec3::new(lo.x, hi.y, hi.z),
        Vec3::new(hi.x, hi.y, hi.z),
    ]
}

/// The stop nearest the arrow's tip on screen when the tip is at `along` (from `base` along
/// `n`), if one is within [`SNAP_PX`].
pub(crate) fn nearest<'a>(proj: &Proj, base: Vec3, n: Vec3, along: f64, stops: &'a [Stop]) -> Option<&'a Stop> {
    let tip = proj.to_screen(base + n * along)?;
    stops
        .iter()
        .filter_map(|s| Some((s, proj.to_screen(base + n * s.distance)?.distance(tip))))
        .filter(|(_, px)| *px <= SNAP_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, _)| s)
}

/// Outlines the face the arrow stopped at, as a hovered face's edges are drawn.
pub(crate) fn outline(app: &SolveApp, painter: &egui::Painter, proj: &Proj, stop: &Stop) {
    let Ok(st) = app.session.world_state() else { return };
    let Some(b) = st.body(&stop.body) else { return };
    let m = b.mesh();
    let t = Tokens::get();
    let Ok(face) = u32::try_from(stop.face) else { return };
    for e in m.face_edges(face) {
        let Some(pts) = m.edges.get(e) else { continue };
        let screen: Vec<Pos2> = pts.iter().filter_map(|p| proj.to_screen(*p)).collect();
        if screen.len() < 2 {
            continue;
        }
        painter.add(egui::Shape::line(screen.clone(), Stroke::new(5.0, t.hover_edge_halo)));
        painter.add(egui::Shape::line(screen, Stroke::new(2.5, t.hover_edge)));
    }
}
