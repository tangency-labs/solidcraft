//! Print bridges: where a part, printed with its layers stacked along a direction, has a hole
//! whose first layer would hang in the air, so a one-layer floor there lets the slicer bridge it.
//!
//! This is SolidCraft's feature math, not a kernel operation: it reads a body's record (its
//! faces, edges and loops as data) and asks the kernel interface only for where an edge runs
//! ([`solidcraft_kernel::query::Query::edge_at`]). Two shapes are found, both from the record's
//! exact faces and never from a mesh:
//!
//! - **A step**: a planar face whose outward normal points against the print direction (so
//!   the material lies above it, over empty space) and that has a circular inner loop whose
//!   other side is a hole wall (a cylinder whose material lies outside it) coaxial with the
//!   print direction and standing on that loop, rising above the plane. That is a counterbore
//!   printed upside down, or a hole that opens onto a ledge above: the wide opening is bridged
//!   by the ledge, and the narrow hole above it has nothing under its first layer. The floor
//!   is a disc of the narrow hole's radius at the step plane. A planar face at the lowest
//!   height of the body (the print bed) is never a step.
//! - **A roof**: a hole wall (a cylinder whose material lies outside it) whose axis is square to
//!   the print direction and whose surface covers the direction's top point, so the round roof
//!   of a horizontal hole overhangs. The floor is a strip across the hole where the wall has
//!   turned 45 degrees from the vertical, the width of the chord there and the length of the
//!   wall; it leaves `room` of the radius above it for the strip's layer.
//!
//! Each finding names its faces by their index in the record, and says where its floor goes as a
//! plane (normal along the print direction) and the outline to extrude in it: the caller extrudes
//! one layer from the plane. Nothing here meshes the body.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use cad_geom::det::DetMath;
use solidcraft_kernel::api::record::brep::{Brep, Curve2, Face, Frame, Loop, Shell, Surface};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::query::Query;

/// Most faces one call reads.
const MAX_FACES: usize = 20_000;
/// Most edges one loop may have for the loop to be read as a circle.
const MAX_LOOP_EDGES: usize = 16;
/// How far from parallel (in the cosine) two directions may be to count as parallel.
const PARALLEL: f64 = 1.0 - 1e-6;
/// How far from square (in the cosine) a hole's axis may be to the print direction.
const SQUARE: f64 = 1e-4;
/// Heights closer than this, in mm, are one height.
const LEVEL: f64 = 1e-4;
/// How far a loop's points may sit from their circle, relative to `1 + radius`.
const ROUND: f64 = 1e-5;

/// A refusal: the call's input cannot be searched.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("print_bridges: {0}")]
pub struct Refused(pub &'static str);

/// What kind of overhang a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A downward planar step with a smaller hole continuing upward from it (a counterbore
    /// printed upside down, a hole opening onto a ledge above).
    Step,
    /// The round roof of a horizontal hole.
    Roof,
}

/// One place that wants a floor.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// What it is.
    pub kind: Kind,
    /// The face that names it, by its index in the body's record: the step's planar face, or
    /// the roof's hole wall.
    pub face: usize,
    /// The hole wall, by its index: the narrow hole's wall above a step, or the roof's wall.
    pub wall: usize,
    /// Where the floor starts: its normal is the print direction, and the floor is one layer
    /// extruded along it.
    pub plane: Plane,
    /// The floor's outline in `plane`: the narrow hole's circle, or the strip across the hole.
    pub profile: Region2,
    /// A step's disc radius, or the roof hole's radius, in mm.
    pub radius: f64,
    /// The thickest layer a roof's strip can have inside the hole, in mm; `None` for a step.
    pub room: Option<f64>,
}

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dist(a: V, b: V) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

fn finite(a: V) -> bool {
    a.iter().all(|x| x.is_finite())
}

/// `a` as a unit vector; `None` for a vector with no length or one that is not finite.
fn unit(a: V) -> Option<V> {
    let n = dot(a, a).sqrt();
    (n.is_finite() && n > 0.0 && finite(a)).then_some(scale(a, 1.0 / n))
}

fn vec3(a: V) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn arr(v: Vec3) -> V {
    [v.x, v.y, v.z]
}

/// The step and roof findings of `record` for printing along `direction` (any length; it is
/// normalised), in face order: a step with a smaller hole continuing upward from it, and the
/// round roof of a horizontal hole. Each says its faces by their index in the record, the plane
/// its floor starts in (normal along `direction`) and the outline to extrude one layer along it.
///
/// # Errors
/// [`Refused`] when `direction` is not a finite, non-zero vector, or the body has more than
/// 20000 faces.
pub fn print_bridges(record: &Brep, direction: [f64; 3]) -> Result<Vec<Finding>, Refused> {
    let Some(d) = unit(direction) else {
        return Err(Refused("the print direction must be a finite, non-zero vector"));
    };
    if record.faces.len() > MAX_FACES {
        return Err(Refused("a body of more than 20000 faces"));
    }
    let query = Query::new(record);
    let scan = Scan { record, query: &query, forward: face_senses(record), d, low: lowest(record, &query, d) };
    let mut out = Vec::new();
    for (index, face) in record.faces.iter().enumerate() {
        match &face.surface {
            Surface::Plane { .. } | Surface::PlaneThrough { .. } => scan.step(index, face, &mut out),
            Surface::Cylinder { frame, radius } if material_outside(scan.sense(index)) => {
                if let Some(f) = roof(index, face, frame, *radius, d) {
                    out.push(f);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// One search: the record, ready for queries, with what every face needs of it.
struct Scan<'a> {
    record: &'a Brep,
    query: &'a Query<'a>,
    /// Whether each face's shell reads it along its natural normal ([`face_senses`]).
    forward: Vec<Option<bool>>,
    /// The unit print direction.
    d: V,
    /// The lowest height along `d` of the body (the print bed).
    low: f64,
}

impl Scan<'_> {
    /// Whether face `index` is read along its natural normal by its shell.
    fn sense(&self, index: usize) -> Option<bool> {
        self.forward.get(index).copied().flatten()
    }

    /// The step findings of planar face `index`.
    fn step(&self, index: usize, face: &Face, out: &mut Vec<Finding>) {
        let (record, d) = (self.record, self.d);
        let Some((origin, n)) = outward(face, self.sense(index)) else {
            return;
        };
        if dot(n, d) > -PARALLEL {
            return;
        }
        let h = dot(origin, d);
        if h <= self.low + LEVEL {
            return; // on the bed
        }
        let Some((x, y)) = basis(d) else { return };
        for l in &face.loops {
            let Some((centre, radius, edge)) = circle_of(record, self.query, l) else {
                continue;
            };
            let Some(e) = record.edges.get(edge) else {
                continue;
            };
            for g in e.uses.iter().map(|u| u.face as usize) {
                if g == index {
                    continue;
                }
                let Some(wall) = record.faces.get(g) else {
                    continue;
                };
                let Surface::Cylinder { frame, radius: wr } = &wall.surface else {
                    continue;
                };
                if !material_outside(self.sense(g)) || (*wr - radius).abs() > ROUND * (1.0 + radius) {
                    continue;
                }
                let Some((point, axis)) = frame_axis(frame) else {
                    continue;
                };
                if dot(axis, d).abs() < PARALLEL {
                    continue;
                }
                let Some(t) = frame_extent(wall) else {
                    continue;
                };
                let (h0, h1) = (dot(add(point, scale(axis, t[0])), d), dot(add(point, scale(axis, t[1])), d));
                let (lo, hi) = (h0.min(h1), h0.max(h1));
                if (lo - h).abs() <= LEVEL && hi > h + LEVEL {
                    out.push(Finding {
                        kind: Kind::Step,
                        face: index,
                        wall: g,
                        plane: Plane { origin: vec3(centre), x: vec3(x), y: vec3(y) },
                        profile: Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() },
                        radius,
                        room: None,
                    });
                    break;
                }
            }
        }
    }
}

/// For each face, whether its shell reads it along its natural normal (`None` for a face no
/// shell lists).
fn face_senses(record: &Brep) -> Vec<Option<bool>> {
    let mut forward = vec![None; record.faces.len()];
    for shell in &record.shells {
        if let Shell::Faces { faces, .. } = shell {
            for of in faces {
                if let Some(slot) = forward.get_mut(of.face as usize) {
                    *slot = Some(of.forward);
                }
            }
        }
    }
    forward
}

/// Whether a face's material lies outside its surface: its shell then reads it against the
/// natural normal, which points away from the axis of a cylinder.
fn material_outside(forward: Option<bool>) -> bool {
    forward == Some(false)
}

/// The frame's axis: its origin, on the axis, and its unit z.
fn frame_axis(frame: &Frame) -> Option<(V, V)> {
    let axis = unit(cross(frame.x_axis, frame.y_axis))?;
    let point = frame.origin;
    (finite(point) && finite(axis)).then_some((point, axis))
}

/// The face's extent along its surface's axis: the `v` span of its loops. The `v` domain is a
/// rectangle around the loops, and a body rebuilt later in a design's timeline can hold it
/// looser than the face's own boundary, so the loops' pcurves' control points bound it too
/// (a spline or rational spline lies within its control points' `v`, held inside the domain):
/// the tighter of the two holds. A face with no loops takes its domain.
fn frame_extent(f: &Face) -> Option<[f64; 2]> {
    let (d0, d1) = (f.domain[1][0], f.domain[1][1]);
    if !(d0.is_finite() && d1.is_finite() && d0 < d1) {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    // A control point the hull cannot take (not finite, or a weight the convex-hull property
    // needs positive) leaves the loops' bound to the domain alone.
    let mut whole = true;
    for l in &f.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            let vs: Vec<Option<f64>> = match &u.pcurve {
                Curve2::Spline { points, .. } => points.iter().map(|p| Some(p[1])).collect(),
                Curve2::RationalSpline { homogeneous, .. } => {
                    homogeneous.iter().map(|h| (h[2].is_finite() && h[2] > 0.0).then(|| h[1] / h[2])).collect()
                }
            };
            for v in vs {
                let v = match v {
                    Some(v) if v.is_finite() => v,
                    _ => {
                        whole = false;
                        continue;
                    }
                };
                let v = v.clamp(d0, d1);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    // No loops at all, or one the hull cannot bound: the domain is all the face says about
    // its extent.
    let (lo, hi) = if whole && lo < hi { (d0.max(lo), d1.min(hi)) } else { (d0, d1) };
    (lo < hi).then_some([lo, hi])
}

/// The lowest height along `d` of any edge's ends and middle (the print bed), or infinity for a
/// body with no readable edge.
fn lowest(record: &Brep, query: &Query<'_>, d: V) -> f64 {
    let mut low = f64::INFINITY;
    for (i, e) in record.edges.iter().enumerate() {
        for t in [e.interval[0], e.interval[0] / 2.0 + e.interval[1] / 2.0, e.interval[1]] {
            if let Some(p) = query.edge_at(i, t).map(|(p, _)| arr(p)).filter(|p| finite(*p)) {
                low = low.min(dot(p, d));
            }
        }
    }
    low
}

/// A planar face's point and outward unit normal; `None` for a face no shell lists or a
/// degenerate plane.
fn outward(face: &Face, forward: Option<bool>) -> Option<(V, V)> {
    let (origin, u, v) = match &face.surface {
        Surface::Plane { origin, u_axis, v_axis } => (*origin, *u_axis, *v_axis),
        Surface::PlaneThrough { origin, u_point, v_point } => (*origin, sub(*u_point, *origin), sub(*v_point, *origin)),
        _ => return None,
    };
    let n = unit(cross(u, v))?;
    let n = if forward? { n } else { scale(n, -1.0) };
    finite(origin).then_some((origin, n))
}

/// The circle a loop is: its centre, radius and first edge; `None` for a vertex loop, a loop
/// of more than [`MAX_LOOP_EDGES`] edges, or points that are not round.
fn circle_of(record: &Brep, query: &Query<'_>, l: &Loop) -> Option<(V, f64, usize)> {
    let Loop::Edges { edges: uses } = l else { return None };
    if uses.is_empty() || uses.len() > MAX_LOOP_EDGES {
        return None;
    }
    let first = uses.first()?.edge as usize;
    let mut pts: Vec<V> = Vec::new();
    for u in uses {
        let e = record.edges.get(u.edge as usize)?;
        for k in 0..=4u8 {
            let t = e.interval[0] + (e.interval[1] - e.interval[0]) * f64::from(k) / 4.0;
            let p = arr(query.edge_at(u.edge as usize, t)?.0);
            if !finite(p) {
                return None;
            }
            pts.push(p);
        }
    }
    let n = pts.len();
    let a = *pts.get(1)?;
    let b = *pts.get(n / 2)?;
    let c = *pts.get(n.checked_sub(2)?)?;
    let (u, v) = (sub(b, a), sub(c, a));
    let w = cross(u, v);
    let w2 = dot(w, w);
    if w2.is_nan() || w2 <= 1e-18 {
        return None;
    }
    let toward = cross(sub(scale(v, dot(u, u)), scale(u, dot(v, v))), w);
    let centre = add(a, scale(toward, 1.0 / (2.0 * w2)));
    let radius = dist(a, centre);
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let tol = ROUND * (1.0 + radius);
    pts.iter().all(|p| (dist(*p, centre) - radius).abs() <= tol).then_some((centre, radius, first))
}

/// A unit pair `(x, y)` square to `d` with `x` cross `y` equal to `d`.
fn basis(d: V) -> Option<(V, V)> {
    let helper = if d[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let x = unit(cross(d, helper))?;
    let y = unit(cross(d, x))?;
    Some((x, y))
}

/// The roof finding of hole wall `index`, when its axis is square to `d` and the wall covers the
/// top of the hole.
fn roof(index: usize, face: &Face, frame: &Frame, radius: f64, d: V) -> Option<Finding> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let (point, axis) = frame_axis(frame)?;
    if dot(axis, d).abs() > SQUARE {
        return None;
    }
    let top = dot(d, frame.y_axis).det_atan2(dot(d, frame.x_axis));
    let [u0, u1] = face.domain[0];
    if !(u0.is_finite() && u1.is_finite() && u0 < u1) {
        return None;
    }
    let turn = std::f64::consts::TAU;
    let covers = u1 - u0 >= turn - 1e-6 || (top - u0).rem_euclid(turn) <= u1 - u0 + 1e-9;
    if !covers {
        return None;
    }
    let t = frame_extent(face)?;
    let length = t[1] - t[0];
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let level = radius * std::f64::consts::FRAC_1_SQRT_2;
    let mid = add(point, scale(axis, t[0] / 2.0 + t[1] / 2.0));
    let x = axis;
    let y = unit(cross(d, x))?;
    let width = 2.0 * (radius * radius - level * level).sqrt();
    Some(Finding {
        kind: Kind::Roof,
        face: index,
        wall: index,
        plane: Plane { origin: vec3(add(mid, scale(d, level))), x: vec3(x), y: vec3(y) },
        profile: strip(length, width),
        radius,
        room: Some(radius - level),
    })
}

/// The rectangle `length` by `width` centred on the plane's origin, counter-clockwise.
fn strip(length: f64, width: f64) -> Region2 {
    let (a, b) = (length / 2.0, width / 2.0);
    let line = |p: Vec2, q: Vec2| Seg2::Line { a: p, b: q };
    let (p0, p1, p2, p3) = (Vec2::new(-a, -b), Vec2::new(a, -b), Vec2::new(a, b), Vec2::new(-a, b));
    Region2 { outer: Loop2 { segs: vec![line(p0, p1), line(p1, p2), line(p2, p3), line(p3, p0)] }, holes: Vec::new() }
}

#[cfg(test)]
mod tests;
