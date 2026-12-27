//! The axes of a body's round features that a view sees from the side, for its automatic centre
//! lines (#27227). A round feature is the body's cylinder and cone faces on one axis line (a stepped
//! shaft, a counterbored hole, a chamfered pin) that together go more than half a turn round it, so
//! a fillet's quarter round, a bend or a slot's end has none. Read from the body record's analytic
//! labels and its edges' own curves, so no mesh decides it. The caller names the rims and draws.

use cad_geom::axis_geom::cone_radius_level_with;
use cad_geom::det::DetMath;
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;
use solidcraft_kernel_api::record::brep::{Brep, Curve, Edge, Frame, Loop, Surface};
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

/// One round feature's axis.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundAxis {
    /// The axis from the faces' lowest reach along it to their highest, in the record's frame.
    pub ends: [Vec3; 2],
    /// The record's faces on the axis, ascending.
    pub faces: Vec<usize>,
    /// Their edges that are circles round the axis, ascending: the rims a side view sees edge-on.
    pub rims: Vec<usize>,
    /// How far each of the faces reaches along the axis and how wide it is there, in their order.
    pub parts: Vec<RoundPart>,
}

/// One cylinder or cone face of a round feature: the stretch of the axis it goes round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundPart {
    /// The axis from the face's lowest reach along it to its highest, in the record's frame.
    pub ends: [Vec3; 2],
    /// The face's radius level with each end.
    pub radii: [f64; 2],
}

/// A body the scan refuses, in its words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("automatic centre lines: {0}")]
pub struct Refused(pub &'static str);

/// The round features of `record` whose axes a view looking along `view_normal` sees from the
/// side, in the order of their first faces. A face whose surface or curves are not finite is left
/// out; the bounds above are refused.
///
/// The ends are exact where the faces end on circles square to the axis or on straight sides, and
/// a bound (the control points' hull) where they end on a spline.
pub fn side_on_axes(record: &Brep, view_normal: Vec3) -> Result<Vec<RoundAxis>, Refused> {
    if record.faces.len() > MAX_FACES {
        return Err(Refused("a body of more than 20000 faces"));
    }
    let normal = view_normal.normalized().filter(|n| n.is_finite()).ok_or(Refused("the view's direction is zero or not finite"))?;
    let tol = if record.tolerance.is_finite() && record.tolerance > 0.0 { record.tolerance.clamp(1e-9, 1e-3) * 10.0 } else { 1e-5 };
    let mut rounds = 0;
    // Each axis line: a point on it, its unit direction, and its faces in record order.
    let mut groups: Vec<(Vec3, Vec3, Vec<usize>)> = Vec::new();
    for (face, f) in record.faces.iter().enumerate() {
        let frame = match &f.surface {
            Surface::Cylinder { frame, radius } if radius.is_finite() && *radius > 0.0 => frame,
            Surface::Cone { frame, radius_at_origin, half_angle } if radius_at_origin.is_finite() && half_angle.is_finite() => frame,
            _ => continue,
        };
        let Some((point, axis)) = axis_of(frame) else { continue };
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
    let mut out = Vec::new();
    for (point, axis, faces) in groups {
        if axis.dot(normal).abs() <= EDGE_ON
            && let Some(found) = reach(record, point, axis, faces, tol, &mut budget)?
        {
            out.push(found);
        }
    }
    Ok(out)
}

/// A frame's axis: its origin and its unit z, when both are finite.
fn axis_of(frame: &Frame) -> Option<(Vec3, Vec3)> {
    let point = Vec3::from(frame.origin);
    let axis = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
    (point.is_finite() && axis.is_finite()).then_some((point, axis))
}

/// The radius of the cylinder or cone `surface` level with each of `ends`, points of its axis.
fn radii(surface: &Surface, ends: [Vec3; 2]) -> Option<[f64; 2]> {
    match surface {
        Surface::Cylinder { radius, .. } => Some([*radius; 2]),
        Surface::Cone { frame, radius_at_origin, half_angle } => {
            let (origin, axis) = axis_of(frame)?;
            Some(ends.map(|end| cone_radius_level_with(origin, axis, *radius_at_origin, *half_angle, end)))
        }
        _ => None,
    }
}

/// How far `p` lies from the line through `q` along the unit `axis`.
fn off_line(p: Vec3, q: Vec3, axis: Vec3) -> f64 {
    let d = p - q;
    (d - axis * d.dot(axis)).len()
}

/// The round feature `faces` make on the axis through `point` along `axis`: none when together
/// they go no more than half a turn round it, or reach no length along it.
fn reach(record: &Brep, point: Vec3, axis: Vec3, faces: Vec<usize>, tol: f64, budget: &mut usize) -> Result<Option<RoundAxis>, Refused> {
    let Some(x) = axis.any_perp().normalized() else { return Ok(None) };
    let y = axis.cross(x);
    let mut seen = Seen { point, axis, x, y, tol, span: NOWHERE, face: NOWHERE, angles: Vec::new(), budget };
    let mut whole = false;
    let mut rims = Vec::new();
    let mut parts = Vec::new();
    for &face in &faces {
        let Some(f) = record.faces.get(face) else { continue };
        seen.face = NOWHERE;
        let mut uses: BTreeMap<u32, usize> = BTreeMap::new();
        for l in &f.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    *uses.entry(u.edge).or_insert(0) += 1;
                }
            }
        }
        // A seam, used twice by the face's loops, closes it round the axis.
        whole |= uses.values().any(|n| *n >= 2);
        for &e in uses.keys() {
            let Some(edge) = record.edges.get(e as usize) else { continue };
            for v in edge.vertices {
                if let Some(vertex) = record.vertices.get(v as usize).filter(|v| Vec3::from(v.point).is_finite()) {
                    seen.at(Vec3::from(vertex.point), true)?;
                }
            }
            match &edge.curve {
                Curve::Circle { frame, radius } => {
                    let (c, cx, cy) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
                    seen.conic(c, [cx * *radius, cy * *radius]);
                    if axis_of(frame).is_some_and(|(_, n)| n.dot(axis).abs() > SAME_WAY) && off_line(c, point, axis) <= tol {
                        rims.push(e as usize);
                    }
                    for p in inside_arc(edge, c, cx * *radius, cy * *radius) {
                        seen.at(p, false)?;
                    }
                }
                Curve::Ellipse { frame, radii } => {
                    let (c, cx, cy) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis) * radii[0], Vec3::from(frame.y_axis) * radii[1]);
                    seen.conic(c, [cx, cy]);
                    for p in inside_arc(edge, c, cx, cy) {
                        seen.at(p, false)?;
                    }
                }
                Curve::SurfaceIntersection { leader, tolerance, .. } => {
                    for p in hull(leader) {
                        seen.at(p, true)?;
                    }
                    if tolerance.is_finite() && *tolerance >= 0.0 {
                        seen.span = (seen.span.0 - tolerance, seen.span.1 + tolerance);
                        seen.face = (seen.face.0 - tolerance, seen.face.1 + tolerance);
                    }
                }
                curve => {
                    for p in hull(curve) {
                        seen.at(p, true)?;
                    }
                }
            }
        }
        let (low, high) = seen.face;
        if low.is_finite() && high.is_finite() {
            let ends = [point + axis * low, point + axis * high];
            parts.extend(radii(&f.surface, ends).map(|radii| RoundPart { ends, radii }));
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
    Ok(Some(RoundAxis { ends: [point + axis * low, point + axis * high], faces, rims, parts }))
}

/// The reach of nothing: any point widens it to itself.
const NOWHERE: (f64, f64) = (f64::INFINITY, f64::NEG_INFINITY);

/// What the boundary of one axis's faces shows: how far along the axis it reaches, and the angles
/// round it of its points off the axis.
struct Seen<'a> {
    point: Vec3,
    axis: Vec3,
    x: Vec3,
    y: Vec3,
    tol: f64,
    span: (f64, f64),
    /// How far along the axis the face being read reaches.
    face: (f64, f64),
    angles: Vec<f64>,
    budget: &'a mut usize,
}

impl Seen<'_> {
    /// The faces, and the one being read, reach along the axis from `low` to `high`.
    fn reaches(&mut self, low: f64, high: f64) {
        self.span = (self.span.0.min(low), self.span.1.max(high));
        self.face = (self.face.0.min(low), self.face.1.max(high));
    }

    /// A boundary point: its angle, if off the axis, and its reach along it when `along`.
    fn at(&mut self, p: Vec3, along: bool) -> Result<(), Refused> {
        *self.budget = self.budget.checked_sub(1).ok_or(Refused("a body with more curve points than a scan reads"))?;
        let d = p - self.point;
        let t = d.dot(self.axis);
        if along {
            self.reaches(t, t);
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
            self.reaches(mid - half, mid + half);
        }
    }
}

/// Points on a circle or ellipse edge strictly inside its arc, so the angle it covers round an axis
/// is known: three, at its quarters, on its own parameter (the angle); or the control points of the
/// NURBS form it is held on, which lie within the arc's sector.
fn inside_arc(edge: &Edge, centre: Vec3, x: Vec3, y: Vec3) -> Vec<Vec3> {
    if let Some(form) = &edge.nurbs {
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
