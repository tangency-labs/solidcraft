//! Which face of a part a point lies on, by formula
//! where the part is made of planes and cylinders alone.
//!
//! The kernel answers the same question exactly, but one question at a time to a body (it holds
//! the body's lock and takes a snapshot of it for each), and finding a frame joint's edges asks
//! hundreds: 1.5 s on Test_Frame, on however many threads. Here a point is measured to each
//! face's own surface, and whether it lies within the face is counted along a line to the face's
//! rims. A point too near a rim to tell, and any part with another kind of face, is the kernel's
//! to answer.

use cad_geom::about_line::{lean, off_line};
use cad_geom::det::DetMath;
use cad_geom::space_points::{slanting, spoke};
use std::sync::OnceLock;

use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

/// Steps a curved rim is read in, along its parameter.
const STEPS: u32 = 256;
/// A rim whose curve bows further than this (mm) off the steps it is read in is not read: the
/// kernel answers for the part.
const BOW: f64 = 0.1;
/// Room (mm) kept round a rim besides its bow and the reach asked for.
const SPARE: f64 = 0.01;
/// A rim's end nearer than this to the line counted along may be counted twice or not at all.
const GRAZE: f64 = 1e-6;

/// A part that can be asked which of its faces a point lies on. Read the first time a point
/// needs it, and kept.
pub(crate) struct Touch<'a> {
    body: &'a Body,
    read: OnceLock<Option<Read>>,
}

struct Read {
    faces: Vec<Face>,
    /// How far the rims' curves bow off the steps they are read in, at the most.
    bow: f64,
}

struct Face {
    surface: FaceSurface,
    rims: Vec<Rim>,
}

#[derive(Clone)]
struct Rim {
    points: Vec<Vec3>,
    /// The face lies on one side only. (A seam has it on both: crossing one leads nowhere.)
    edge: bool,
}

impl<'a> Touch<'a> {
    pub(crate) fn new(body: &'a Body) -> Self {
        Touch { body, read: OnceLock::new() }
    }

    /// What [`Body::face_and_dist_at`] answers: the nearest face within `reach` of `p`, and how
    /// far it is.
    pub(crate) fn near(&self, p: Vec3, reach: f64) -> Option<(f64, usize)> {
        // (no face is nearer than the part's box: a part clear of the point is not read, on a frame
        // nearly all of them, W108)
        let room = reach + SPARE;
        let clear = self.body.exact_bounds().is_ok_and(|b| {
            let d = (p - b.min).min(b.max - p);
            d.x < -room || d.y < -room || d.z < -room
        });
        if clear {
            return None;
        }
        self.told(p, reach).unwrap_or_else(|| self.body.face_and_dist_at(p, reach))
    }

    /// [`Touch::near`] by formula; `None` where only the kernel can tell.
    pub(crate) fn told(&self, p: Vec3, reach: f64) -> Option<Option<(f64, usize)>> {
        let read = self.read.get_or_init(|| read(self.body)).as_ref()?;
        if !p.is_finite() {
            return None;
        }
        let mut best: Option<(f64, usize)> = None;
        for (f, face) in read.faces.iter().enumerate() {
            let Some((off, foot)) = foot(&face.surface, p) else { continue };
            // the face lies on its surface, so it is no nearer than that
            if off > reach {
                continue;
            }
            if face.holds(foot, reach + read.bow + SPARE)? && best.is_none_or(|(d, _)| off < d) {
                best = Some((off, f));
            }
        }
        Some(best)
    }
}

/// The part's faces and their rims; `None` for a part with a face that is neither a plane nor a
/// cylinder, or a rim that cannot be read.
fn read(body: &Body) -> Option<Read> {
    let mut faces: Vec<Face> = (0..body.face_count())
        .map(|f| match face_surface(body, f)? {
            surface @ (FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }) => Some(Face { surface, rims: Vec::new() }),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let mut bow = 0.0_f64;
    for (e, (on, _)) in body.edge_faces_and_points().into_iter().enumerate() {
        let curve = body.edge_curve(e)?;
        let [a, b] = curve.interval();
        let steps = if matches!(curve.kind(), EdgeCurveKind::Line) { 2 } else { STEPS };
        let points: Vec<Vec3> = (0..=steps).map(|k| curve.point(a + (b - a) * f64::from(k) / f64::from(steps))).collect::<Option<_>>()?;
        // how far every other point stands off the line between its neighbours: four times what
        // the curve bows between two points next to each other
        bow = points.windows(3).step_by(2).map(|w| w[1].dist_to_segment(w[0], w[2])).fold(bow, f64::max);
        // An edge of one face alone is a cylinder's seam, along its axis; any other is the open
        // border of a sheet, and no part this can tell about.
        if on.len() != 2
            && !(steps == 2 && on.iter().all(|&f| faces.get(f as usize).is_some_and(|f| matches!(f.surface, FaceSurface::Cylinder { .. }))))
        {
            return None;
        }
        let rim = Rim { points, edge: on.len() == 2 };
        for f in on {
            faces.get_mut(f as usize)?.rims.push(rim.clone());
        }
    }
    (bow <= BOW && faces.iter().all(|f| !f.rims.is_empty())).then_some(Read { faces, bow })
}

/// How far `p` stands off a surface, and the surface's point nearest it.
fn foot(surface: &FaceSurface, p: Vec3) -> Option<(f64, Vec3)> {
    match surface {
        FaceSurface::Plane { normal, point } => {
            let off = lean(p - *point, normal.vec());
            Some((off.abs(), p - normal.vec() * off))
        }
        FaceSurface::Cylinder { origin, axis, radius } => {
            let v = p - *origin;
            let along = axis.vec() * lean(v, axis.vec());
            let out = v - along;
            let far = out.len();
            // (on the axis every side is as near, and none nearer than the radius)
            (far > 1e-9).then(|| ((far - radius).abs(), *origin + along + out * (radius / far)))
        }
        _ => None,
    }
}

impl Face {
    /// Whether the surface's point `p` lies within the face; `None` within `band` of a rim.
    fn holds(&self, p: Vec3, band: f64) -> Option<bool> {
        // Where a rim's point lies beside the line counted along, and how far on: on a plane any
        // line will do (a slanting one meets few corners), on a cylinder one along its axis.
        let (round, ahead, side) = match &self.surface {
            FaceSurface::Plane { normal, .. } => {
                let [ahead, side] = slanting(normal.vec(), [0.743_1, 0.669_2])?;
                (None, ahead, side)
            }
            FaceSurface::Cylinder { origin, axis, .. } => {
                let (o, a) = (*origin, axis.vec());
                let [out, side] = spoke(off_line(p, o, a), a)?;
                (Some((o, out)), a, side)
            }
            _ => return None,
        };
        let place = |q: Vec3| match round {
            None => (lean(q - p, side), lean(q - p, ahead)),
            Some((o, out)) => (lean(q - o, side).det_atan2(lean(q - o, out)), lean(q - p, ahead)),
        };
        let mut inside = false;
        for rim in &self.rims {
            if rim.points.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) <= band) {
                return None;
            }
            if !rim.edge {
                continue;
            }
            let places: Vec<(f64, f64)> = rim.points.iter().map(|q| place(*q)).collect();
            if [places.first(), places.last()].into_iter().flatten().any(|(beside, _)| beside.abs() < GRAZE) {
                return None;
            }
            for w in places.windows(2) {
                let ((a, from), (b, to)) = (w[0], w[1]);
                // (round a cylinder, a step across its far side changes sign too)
                if (a > 0.0) == (b > 0.0) || (round.is_some() && (a - b).abs() > std::f64::consts::PI) {
                    continue;
                }
                if from + (to - from) * (a / (a - b)) > 0.0 {
                    inside = !inside;
                }
            }
        }
        Some(inside)
    }
}

/// Every answer by formula beside the kernel's, for the points a joint's reading asks about: along
/// each edge of each part, and a little off it, on every other part whose box it is in. Gives how
/// many were asked, how many the formula answered, and each answer that differs.
#[doc(hidden)]
pub fn touch_check(parts: &[(&str, &Body)], reach: f64) -> (usize, usize, Vec<String>) {
    let touches: Vec<Touch<'_>> = parts.iter().map(|p| Touch::new(p.1)).collect();
    let (mut asked, mut told, mut wrong) = (0, 0, Vec::new());
    for (k, (name, body)) in parts.iter().enumerate() {
        let curves: Vec<_> = (0..body.edge_count()).filter_map(|e| body.edge_curve(e)).collect();
        for p in curves.iter().flat_map(|c| {
            [0.0625, 0.25, 0.5, 0.75, 0.9375].into_iter().filter_map(move |s| c.point(c.interval()[0] + s * (c.interval()[1] - c.interval()[0])))
        }) {
            for q in [p, p + Vec3::new(0.03, 0.0, 0.0), p + Vec3::new(0.0, 0.5, 0.0), p + Vec3::new(0.0, 0.0, 0.5)] {
                for (j, touch) in touches.iter().enumerate().filter(|(j, _)| *j != k) {
                    let boxed = touch.body.exact_bounds().is_ok_and(|b| {
                        let d = (q - b.min).min(b.max - q);
                        d.x > -reach && d.y > -reach && d.z > -reach
                    });
                    if !boxed {
                        continue;
                    }
                    asked += 1;
                    let Some(ours) = touch.told(q, reach) else { continue };
                    told += 1;
                    let theirs = touch.body.face_and_dist_at(q, reach);
                    // (a point as near to two faces may be given to either)
                    let same = match (ours, theirs) {
                        (None, None) => true,
                        (Some((a, _)), Some((b, _))) => (a - b).abs() < 1e-6,
                        _ => false,
                    };
                    if !same {
                        wrong.push(format!(
                            "a point of {name} at [{:.3}, {:.3}, {:.3}] on {}: {ours:?} by formula, {theirs:?} from the kernel",
                            q.x,
                            q.y,
                            q.z,
                            parts.get(j).map_or("?", |p| p.0)
                        ));
                    }
                }
            }
        }
    }
    (asked, told, wrong)
}
