//! The axes of a body's round features that a view sees from the side, for its automatic centre
//! lines (#27227). A round feature is the body's cylinder and cone faces on one axis line (a stepped
//! shaft, a counterbored hole, a chamfered pin) that together go more than half a turn round it, so
//! a fillet's quarter round, a bend or a slot's end has none. Read from the faces' own surfaces and
//! the edges' own curves, as the body gives them ([`RoundBody`]), so no mesh decides it. The caller
//! names the rims and draws.

use cad_geom::det::DetMath;
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;
use solidcraft_kernel_api::EdgeExact;
use solidcraft_kernel_api::record::brep::{Curve, Frame, Surface};
use solidcraft_math::prelude::*;

/// The most faces a body may have to be scanned (hole stacks' bound).
pub const MAX_FACES: usize = 20_000;
/// The most cylinder and cone faces a body may have: grouping them costs faces x axes.
pub const MAX_ROUND_FACES: usize = 4096;
/// The most curve points read from one body.
const MAX_POINTS: usize = 1_000_000;
/// A view sees an axis from the side when the cosine between them is at most this (the drawing
/// dimensions' "edge-on").
pub const EDGE_ON: f64 = 1e-6;
/// Two axes are parallel past this cosine (the dimensions' "same way").
const SAME_WAY: f64 = 1.0 - 1e-9;
/// How far past half a turn the faces must go: a slot's end is exactly half a turn.
const OVER_HALF: f64 = 1e-6;

/// The body doesn't give what was asked of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotGiven;

/// What the scan asks of a body. Its faces and edges go by the body's own numbers.
pub trait RoundBody {
    /// How many faces it has.
    fn face_count(&self) -> usize;
    /// How far apart two of its points may be and still be one (mm).
    fn tolerance(&self) -> f64;
    /// The axis of face `face` when it is a cylinder or a cone ([`round_axis`]).
    fn axis(&self, face: usize) -> Result<Option<(Vec3, Vec3)>, NotGiven>;
    /// The edges round face `face`, each as often as its loops use it.
    fn face_edges(&self, face: usize) -> Result<Vec<u32>, NotGiven>;
    /// Edge `edge`: its curve and both its ends.
    fn edge(&self, edge: u32) -> Result<RoundEdge, NotGiven>;
}

/// An edge as the scan reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundEdge {
    /// Its two vertices, the same one twice when it is closed.
    pub ends: [Vec3; 2],
    pub shape: EdgeShape,
}

/// How an edge runs between its ends.
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeShape {
    /// Straight: its ends say it all.
    Line,
    /// Along a circle or an ellipse.
    Conic {
        centre: Vec3,
        /// Its semi-axis vectors.
        semi: [Vec3; 2],
        /// The unit normal of a circle's plane; `None` for an ellipse.
        circle: Option<Vec3>,
        /// Points inside the arc's sector, so the angle it covers round an axis is known.
        inside: Vec<Vec3>,
    },
    /// Along another curve, within `pad` of the hull of `points`.
    Hull { points: Vec<Vec3>, pad: f64 },
}

impl EdgeShape {
    /// The shape of `edge`'s curve. An intersection curve is within its own tolerance of the leader
    /// it was traced from.
    pub fn of(edge: &EdgeExact) -> EdgeShape {
        let conic = |frame: &Frame, radii: [f64; 2], circle: Option<Vec3>| {
            let (centre, x, y) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis) * radii[0], Vec3::from(frame.y_axis) * radii[1]);
            EdgeShape::Conic { centre, semi: [x, y], circle, inside: inside_arc(edge, centre, x, y) }
        };
        match &edge.curve {
            Curve::Line { .. } => EdgeShape::Line,
            Curve::Circle { frame, radius } => conic(frame, [*radius; 2], axis_of(frame).map(|(_, normal)| normal)),
            Curve::Ellipse { frame, radii } => conic(frame, *radii, None),
            Curve::SurfaceIntersection { leader, tolerance, .. } => EdgeShape::Hull { points: hull(leader), pad: *tolerance },
            curve => EdgeShape::Hull { points: hull(curve), pad: 0.0 },
        }
    }
}

/// One round feature's axis.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundAxis {
    /// The axis from the faces' lowest reach along it to their highest, in the body's frame.
    pub ends: [Vec3; 2],
    /// The body's faces on the axis, ascending.
    pub faces: Vec<usize>,
    /// Their edges that are circles round the axis, ascending: the rims a side view sees edge-on.
    pub rims: Vec<usize>,
}

/// A body the scan refuses, in its words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("automatic centre lines: {0}")]
pub struct Refused(pub &'static str);

/// The round features of `body` whose axes a view looking along `view_normal` sees from the
/// side, in the order of their first faces. A face whose surface or curves are not finite is left
/// out; the bounds above are refused. Where the body doesn't give one of a feature's edges, that
/// feature is left out, and where it doesn't give a face's surface, every feature is: a line might end
/// short.
///
/// The ends are exact where the faces end on circles square to the axis or on straight sides, and
/// a bound (the control points' hull) where they end on a spline.
pub fn side_on_axes(body: &dyn RoundBody, view_normal: Vec3) -> Result<Vec<RoundAxis>, Refused> {
    let face_count = body.face_count();
    if face_count > MAX_FACES {
        return Err(Refused("a body of more than 20000 faces"));
    }
    let normal = view_normal.normalized().filter(|n| n.is_finite()).ok_or(Refused("the view's direction is zero or not finite"))?;
    let tolerance = body.tolerance();
    let tol = if tolerance.is_finite() && tolerance > 0.0 { tolerance.clamp(1e-9, 1e-3) * 10.0 } else { 1e-5 };
    let mut rounds = 0;
    // Each axis line: a point on it, its unit direction, and its faces in the body's order.
    let mut groups: Vec<(Vec3, Vec3, Vec<usize>)> = Vec::new();
    for face in 0..face_count {
        let Ok(found) = body.axis(face) else { return Ok(Vec::new()) };
        let Some((point, axis)) = found else { continue };
        rounds += 1;
        if rounds > MAX_ROUND_FACES {
            return Err(Refused("a body of more than 4096 cylinder and cone faces"));
        }
        match groups.iter_mut().find(|(p, a, _)| a.dot(axis).abs() > SAME_WAY && off_line(point, *p, *a) <= tol) {
            Some((_, _, faces)) => faces.push(face),
            None => groups.push((point, axis, vec![face])),
        }
    }
    let mut budget = MAX_POINTS;
    // Two faces of a feature may share an edge: each is asked for once.
    let mut edges = BTreeMap::new();
    let mut out = Vec::new();
    for (point, axis, faces) in groups {
        if axis.dot(normal).abs() <= EDGE_ON
            && let Some(found) = reach(body, &mut edges, (point, axis), faces, tol, &mut budget)?
        {
            out.push(found);
        }
    }
    Ok(out)
}

/// The axis of a cylinder or cone `surface`: a point on it and its unit direction. `None` for another
/// surface, or one that isn't finite.
pub fn round_axis(surface: &Surface) -> Option<(Vec3, Vec3)> {
    match surface {
        Surface::Cylinder { frame, radius } if radius.is_finite() && *radius > 0.0 => axis_of(frame),
        Surface::Cone { frame, radius_at_origin, half_angle } if radius_at_origin.is_finite() && half_angle.is_finite() => axis_of(frame),
        _ => None,
    }
}

/// A frame's axis: its origin and its unit z, when both are finite.
fn axis_of(frame: &Frame) -> Option<(Vec3, Vec3)> {
    let point = Vec3::from(frame.origin);
    let axis = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
    (point.is_finite() && axis.is_finite()).then_some((point, axis))
}

/// How far `p` lies from the line through `q` along the unit `axis`.
fn off_line(p: Vec3, q: Vec3, axis: Vec3) -> f64 {
    let d = p - q;
    (d - axis * d.dot(axis)).len()
}

/// The round feature `faces` make on the axis through `point` along `axis`: none when together
/// they go no more than half a turn round it, reach no length along it, or have an edge the body
/// doesn't give. `edges` keeps the edges asked for so far.
fn reach(
    body: &dyn RoundBody,
    edges: &mut BTreeMap<u32, Result<RoundEdge, NotGiven>>,
    (point, axis): (Vec3, Vec3),
    faces: Vec<usize>,
    tol: f64,
    budget: &mut usize,
) -> Result<Option<RoundAxis>, Refused> {
    let Some(x) = axis.any_perp().normalized() else { return Ok(None) };
    let y = axis.cross(x);
    let mut seen = Seen { point, axis, x, y, tol, span: (f64::INFINITY, f64::NEG_INFINITY), angles: Vec::new(), budget };
    let mut whole = false;
    let mut rims = Vec::new();
    for &face in &faces {
        let Ok(used) = body.face_edges(face) else { return Ok(None) };
        let mut uses: BTreeMap<u32, usize> = BTreeMap::new();
        for e in used {
            *uses.entry(e).or_insert(0) += 1;
        }
        // A seam, used twice by the face's loops, closes it round the axis.
        whole |= uses.values().any(|n| *n >= 2);
        for &e in uses.keys() {
            let Ok(edge) = edges.entry(e).or_insert_with(|| body.edge(e)) else { return Ok(None) };
            for end in edge.ends.into_iter().filter(|p| p.is_finite()) {
                seen.at(end, true)?;
            }
            match &edge.shape {
                EdgeShape::Line => {}
                EdgeShape::Conic { centre, semi, circle, inside } => {
                    seen.conic(*centre, *semi);
                    if circle.is_some_and(|n| n.dot(axis).abs() > SAME_WAY) && off_line(*centre, point, axis) <= tol {
                        rims.push(e as usize);
                    }
                    for p in inside {
                        seen.at(*p, false)?;
                    }
                }
                EdgeShape::Hull { points, pad } => {
                    for p in points {
                        seen.at(*p, true)?;
                    }
                    if pad.is_finite() && *pad > 0.0 {
                        seen.span = (seen.span.0 - pad, seen.span.1 + pad);
                    }
                }
            }
        }
    }
    if !whole && !past_half_turn(&mut seen.angles) {
        return Ok(None);
    }
    let (low, high) = seen.span;
    if !(low.is_finite() && high.is_finite() && high - low > tol) {
        return Ok(None);
    }
    rims.sort_unstable();
    rims.dedup();
    Ok(Some(RoundAxis { ends: [point + axis * low, point + axis * high], faces, rims }))
}

/// What the boundary of one axis's faces shows: how far along the axis it reaches, and the angles
/// round it of its points off the axis.
struct Seen<'a> {
    point: Vec3,
    axis: Vec3,
    x: Vec3,
    y: Vec3,
    tol: f64,
    span: (f64, f64),
    angles: Vec<f64>,
    budget: &'a mut usize,
}

impl Seen<'_> {
    /// A boundary point: its angle, if off the axis, and its reach along it when `along`.
    fn at(&mut self, p: Vec3, along: bool) -> Result<(), Refused> {
        *self.budget = self.budget.checked_sub(1).ok_or(Refused("a body with more curve points than a scan reads"))?;
        let d = p - self.point;
        let t = d.dot(self.axis);
        if along {
            self.span = (self.span.0.min(t), self.span.1.max(t));
        }
        if (d - self.axis * t).len() > self.tol {
            self.angles.push(d.dot(self.y).det_atan2(d.dot(self.x)));
        }
        Ok(())
    }

    /// A circle or ellipse at `centre` with the semi-axis vectors `semi`: its reach along the axis
    /// is its centre's plus or minus `|(semi[0]·axis, semi[1]·axis)|`, exactly, whatever part of
    /// it the edge is.
    fn conic(&mut self, centre: Vec3, semi: [Vec3; 2]) {
        let mid = (centre - self.point).dot(self.axis);
        let half = semi[0].dot(self.axis).det_hypot(semi[1].dot(self.axis));
        if mid.is_finite() && half.is_finite() {
            self.span = (self.span.0.min(mid - half), self.span.1.max(mid + half));
        }
    }
}

/// Points on a circle or ellipse edge strictly inside its arc, so the angle it covers round an axis
/// is known: three, at its quarters, on its own parameter (the angle); or the control points of the
/// NURBS form it is held on, which lie within the arc's sector.
fn inside_arc(edge: &EdgeExact, centre: Vec3, x: Vec3, y: Vec3) -> Vec<Vec3> {
    if let Some(form) = &edge.form {
        return hull(form);
    }
    let [t0, t1] = edge.interval;
    if !(t0.is_finite() && t1.is_finite()) {
        return Vec::new();
    }
    (1..4).map(|k| t0 + (t1 - t0) * f64::from(k) / 4.0).map(|t| centre + x * t.det_cos() + y * t.det_sin()).collect()
}

/// The points whose hull holds `curve`: a polyline's or spline's points, a rational spline's with a
/// positive weight. None for a line (its ends are the edge's vertices) or a conic.
fn hull(curve: &Curve) -> Vec<Vec3> {
    match curve {
        Curve::Polyline { points } | Curve::Spline { points, .. } => points.iter().map(|p| Vec3::from(*p)).filter(|p| p.is_finite()).collect(),
        Curve::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .filter(|h| h[3].is_finite() && h[3] > 0.0)
            .map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))
            .filter(|p| p.is_finite())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether boundary points at `angles` (radians round an axis) go more than half a turn round it:
/// the turn less the widest gap between neighbours. Points inside every arc are among them, so a
/// part of a turn is never read as more than it is, and more than half a turn always reads as more.
fn past_half_turn(angles: &mut [f64]) -> bool {
    angles.sort_by(f64::total_cmp);
    let (Some(first), Some(last)) = (angles.first(), angles.last()) else { return false };
    let wrap = first + TAU - last;
    let widest = angles.windows(2).filter_map(|w| if let [a, b] = w { Some(b - a) } else { None }).fold(wrap, f64::max);
    TAU - widest > PI + OVER_HALF
}

#[cfg(test)]
#[path = "round_axes_tests.rs"]
mod tests;
