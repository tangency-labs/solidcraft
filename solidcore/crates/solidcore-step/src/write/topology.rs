//! A schema 4 record ([`solidcore_record::brep`]) as ISO 10303-42 topology, the inverse of
//! [`crate::topology`]. Each bounded material region becomes a MANIFOLD_SOLID_BREP, or a
//! BREP_WITH_VOIDS when voids lie inside it (each void's CLOSED_SHELL through an
//! ORIENTED_CLOSED_SHELL); the open shells become one SHELL_BASED_SURFACE_MODEL. Faces are ADVANCED_FACEs on their
//! exact surface, bounded by a FACE_OUTER_BOUND (the loop that runs counter-clockwise in (u, v))
//! and FACE_BOUNDs of EDGE_LOOPs of ORIENTED_EDGEs, or of VERTEX_LOOPs. Each EDGE_CURVE runs on
//! its exact curve from the record edge's start vertex (interval min) to its end (max), its
//! same_sense .T.; an edge one or two faces use is a SURFACE_CURVE (SEAM_CURVE when one face
//! uses it twice) carrying the PCURVEs of its uses: the record's exact pcurves, in the STEP
//! surface's parameters. Nothing is approximated, but for one entity STEP lacks: a face on a
//! procedural sweep is written as the sweep's net (its B-spline, within the record's certified
//! bound of the sweep), and an edge on the sweep as the side of that net it runs along. What
//! else STEP cannot state exactly is refused ("not supported yet: …").
//!
//! Parameters: every record curve keeps its parameter in STEP (a line's runs from its start to
//! its end as the record's does), except an ellipse with `radii[0] < radii[1]`, which is turned a
//! quarter turn about its normal so `semi_axis_1 >= semi_axis_2` while keeping its 3D curve and
//! direction. A record surface's (u, v) is an affine image of its STEP surface's ([`Map`]): a
//! plane is written on the orthonormal frame of its axes, a cone that narrows along its axis
//! (negative half angle) with its axis turned over, a revolution with the angle first (and any
//! quarter-turn shift of an elliptic profile carried in `Map::t`); pcurves go through the same
//! map. Where the map reverses orientation, the record's natural normal is STEP's reversed, and
//! the faces' same_sense says so.
//!
//! Sides: every face's normal points out of the material, as the record's shells have them (a
//! void's faces into the void, its ORIENTED_CLOSED_SHELL orientation .T.). A face is written with
//! the side its first use needs (its same_sense, and its loops run counter-clockwise about that
//! side's normal); a later use of the other side refers to it through an ORIENTED_FACE.

use crate::vec::Vec3Geom as _;
use std::borrow::Cow;
use std::sync::Arc;

use solidcore::surface::face_surface::analytic_label;
use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::sweep::NurbsSurfaceRecord;
use solidcore_record::brep::{Brep, Curve as BCurve, Curve2, Edge, Face, Frame, Loop, Shell, Surface as BSurface};

use super::{GeomWriter, boolean, list, r, s};
use crate::geom::{
    Associated, Axis1, BSplineCurve, BSplineSurface, Curve, CurveForm, KnotSpec, Logical, P3, Pcurve, Placement, PreferredRep, Surface,
    SurfaceCurveKind, SurfaceForm, cross, dot, norm, scale, sub,
};
use crate::p21::Param;
use crate::read::R;

/// Points of each use's pcurve the loops' (u, v) areas are taken over.
const AREA_SAMPLES: usize = 16;
/// How far (relative to its scales) a revolution's placement may be from one that keeps it a
/// revolution, or from a similarity.
const SIMILAR: f64 = 1e-9;

fn unsupported(what: impl std::fmt::Display) -> String {
    format!("not supported yet: STEP export of {what}")
}

/// The record's surface parameters as the STEP surface's: `(u', v') = m · (u, v) + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map {
    pub m: [[f64; 2]; 2],
    pub t: [f64; 2],
}

impl Map {
    pub const IDENTITY: Map = Map { m: [[1.0, 0.0], [0.0, 1.0]], t: [0.0, 0.0] };

    fn linear(m: [[f64; 2]; 2]) -> Self {
        Self { m, t: [0.0, 0.0] }
    }

    pub fn apply(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        let [a, b] = self.m;
        [a[0] * u + a[1] * v + self.t[0], b[0] * u + b[1] * v + self.t[1]]
    }

    /// The record's natural normal is the STEP surface's (both are ∂S/∂u × ∂S/∂v, so they differ
    /// by the sign of the map's determinant).
    pub fn keeps_normal(&self) -> bool {
        let [a, b] = self.m;
        a[0] * b[1] - a[1] * b[0] > 0.0
    }
}

fn placement(f: &Frame) -> Placement {
    Placement { origin: f.origin, axis: cross(f.x_axis, f.y_axis), ref_direction: f.x_axis }
}

fn unit(a: P3, what: &str) -> R<P3> {
    let n = norm(a);
    if n.is_finite() && n > 0.0 { Ok(scale(a, 1.0 / n)) } else { Err(format!("a degenerate {what}")) }
}

/// Full knots (each repeated by its multiplicity) as STEP's distinct knots and multiplicities.
fn knots_of(full: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let (mut knots, mut mults) = (Vec::new(), Vec::<usize>::new());
    for &k in full {
        match (knots.last(), mults.last_mut()) {
            (Some(last), Some(m)) if *last == k => *m += 1,
            _ => {
                knots.push(k);
                mults.push(1);
            }
        }
    }
    (knots, mults)
}

fn degree(knots: &[f64], count: usize) -> R<usize> {
    knots.len().checked_sub(count + 1).filter(|d| *d >= 1).ok_or_else(|| "a B-spline whose knots do not fit its points".to_string())
}

fn bspline_curve(full: &[f64], points: Vec<P3>, weights: Option<Vec<f64>>) -> R<Curve> {
    let degree = degree(full, points.len())?;
    let (knots, multiplicities) = knots_of(full);
    let (closed, self_intersect) = known_flags(full, degree, &points);
    Ok(Curve::BSpline(Box::new(BSplineCurve {
        degree,
        points,
        weights,
        knots,
        multiplicities,
        form: CurveForm::Unspecified,
        closed,
        self_intersect,
        knot_spec: KnotSpec::Unspecified,
    })))
}

/// What the curve says of itself, to write rather than `.U.`: `closed_curve` where the knots are
/// clamped (the curve starts at its first control point and ends at its last), whether those
/// meet; `self_intersect` for a straight segment (a degree-1 spline of two points), which never
/// crosses itself. Anything else is not known without searching the curve, and stays unknown.
fn known_flags(full: &[f64], degree: usize, points: &[P3]) -> (Logical, Logical) {
    let flag = |b: bool| if b { Logical::True } else { Logical::False };
    let clamped = |ends: &[f64]| ends.len() > degree && ends.first().is_some_and(|f| ends.iter().all(|k| k == f));
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return (Logical::Unknown, Logical::Unknown) };
    let (head, tail) = (full.get(..=degree).unwrap_or_default(), full.get(full.len().saturating_sub(degree + 1)..).unwrap_or_default());
    let closed = if clamped(head) && clamped(tail) {
        let size = points.iter().flatten().fold(1.0_f64, |m, x| m.max(x.abs()));
        flag(norm(sub(*first, *last)) <= 1e-12 * size)
    } else {
        Logical::Unknown
    };
    let straight = degree == 1 && points.len() == 2;
    (closed, if straight { Logical::False } else { Logical::Unknown })
}

/// Homogeneous `[x w, y w, z w, w]` as the point and its weight.
fn rational(h: &[f64; 4]) -> R<(P3, f64)> {
    let w = h[3];
    if w > 0.0 { Ok(([h[0] / w, h[1] / w, h[2] / w], w)) } else { Err("a non-positive rational weight".into()) }
}

/// A record curve as the STEP curve, and the parameter shift `t_step - t_record` (non-zero only
/// for an ellipse with `radii[0] < radii[1]`, which is turned a quarter turn about its normal so
/// `semi_axis_1 >= semi_axis_2` while keeping its 3D points and direction).
fn curve_with_shift(c: &BCurve) -> R<(Curve, f64)> {
    Ok(match c {
        BCurve::Line { start, end } => {
            let d = sub(*end, *start);
            (Curve::Line { origin: *start, direction: unit(d, "line")?, magnitude: norm(d) }, 0.0)
        }
        BCurve::Circle { frame, radius } => (Curve::Circle { position: placement(frame), radius: *radius }, 0.0),
        BCurve::Ellipse { frame, radii } => {
            let [a, b] = *radii;
            if a < b {
                // `o + a cos t x + b sin t y` is `o + b cos s y + a sin s (-x)` at `s = t - pi/2`:
                // the major axis along y, the frame turned a quarter turn about `x × y`, keeping
                // the curve and its direction so `EDGE_CURVE.same_sense` stays unchanged.
                let position = Placement { origin: frame.origin, axis: cross(frame.x_axis, frame.y_axis), ref_direction: frame.y_axis };
                (Curve::Ellipse { position, semi_axis_1: b, semi_axis_2: a }, -std::f64::consts::FRAC_PI_2)
            } else {
                (Curve::Ellipse { position: placement(frame), semi_axis_1: a, semi_axis_2: b }, 0.0)
            }
        }
        BCurve::Polyline { points } => (Curve::Polyline(points.clone()), 0.0),
        BCurve::Spline { knots, points } => (bspline_curve(knots, points.clone(), None)?, 0.0),
        BCurve::RationalSpline { knots, homogeneous } => {
            let (points, weights): (Vec<P3>, Vec<f64>) = homogeneous.iter().map(rational).collect::<R<Vec<_>>>()?.into_iter().unzip();
            (bspline_curve(knots, points, Some(weights))?, 0.0)
        }
        BCurve::SurfaceIntersection { .. } => return Err(unsupported("a traced intersection curve")),
        BCurve::OnSurface { .. } | BCurve::OnSurfaceRef { .. } => return Err(unsupported("a curve on a procedural sweep")),
    })
}

/// A record curve as the STEP curve, with ellipses oriented so `semi_axis_1 >= semi_axis_2`.
pub fn curve(c: &BCurve) -> R<Curve> {
    Ok(curve_with_shift(c)?.0)
}

fn bspline_surface(u_knots: &[f64], v_knots: &[f64], points: Vec<Vec<P3>>, weights: Option<Vec<Vec<f64>>>) -> R<Surface> {
    let (u_degree, v_degree) = (degree(u_knots, points.len())?, degree(v_knots, points.first().map_or(0, Vec::len))?);
    let ((u_knots, u_multiplicities), (v_knots, v_multiplicities)) = (knots_of(u_knots), knots_of(v_knots));
    Ok(Surface::BSpline(Box::new(BSplineSurface {
        u_degree,
        v_degree,
        points,
        weights,
        u_knots,
        u_multiplicities,
        v_knots,
        v_multiplicities,
        form: SurfaceForm::Unspecified,
        u_closed: Logical::Unknown,
        v_closed: Logical::Unknown,
        self_intersect: Logical::Unknown,
        knot_spec: KnotSpec::Unspecified,
    })))
}

/// The plane `origin + u a + v b` on the orthonormal frame of `a` and the normal `a × b`: the
/// record's (u, v) map linearly onto STEP's, keeping the normal.
fn plane(origin: P3, a: P3, b: P3) -> R<(Surface, Map)> {
    let x = unit(a, "plane")?;
    let z = unit(cross(a, b), "plane")?;
    let y = cross(z, x);
    let m = [[dot(a, x), dot(b, x)], [dot(a, y), dot(b, y)]];
    Ok((Surface::Plane { position: Placement { origin, axis: z, ref_direction: x } }, Map::linear(m)))
}

/// A column-major affine matrix as its linear part (columns) and translation.
type Affine = ([P3; 3], P3);

fn affine(m: &[[f64; 4]; 4]) -> Affine {
    let col = |c: &[f64; 4]| [c[0], c[1], c[2]];
    let [c0, c1, c2, c3] = m;
    ([col(c0), col(c1), col(c2)], col(c3))
}

fn linear(l: &[P3; 3], p: P3) -> P3 {
    let [a, b, c] = l;
    let mut out = [0.0; 3];
    for (((o, a), b), c) in out.iter_mut().zip(a).zip(b).zip(c) {
        *o = a * p[0] + b * p[1] + c * p[2];
    }
    out
}

fn moved((l, t): &Affine, p: P3) -> P3 {
    let q = linear(l, p);
    [q[0] + t[0], q[1] + t[1], q[2] + t[2]]
}

/// A record curve mapped by an affine map: the same kind of curve on the same parameter. A
/// circle or ellipse stays one only under a similarity (`similarity`: its scale).
fn placed_curve(c: &BCurve, a: &Affine, similarity: Option<f64>) -> R<BCurve> {
    let (l, _) = a;
    let conic = |f: &Frame| -> R<(Frame, f64)> {
        let k = similarity.ok_or_else(|| unsupported("a revolution of a conic under a non-uniform placement"))?;
        Ok((Frame { origin: moved(a, f.origin), x_axis: unit(linear(l, f.x_axis), "frame")?, y_axis: unit(linear(l, f.y_axis), "frame")? }, k))
    };
    Ok(match c {
        BCurve::Line { start, end } => BCurve::Line { start: moved(a, *start), end: moved(a, *end) },
        BCurve::Circle { frame, radius } => {
            let (frame, k) = conic(frame)?;
            BCurve::Circle { frame, radius: radius * k }
        }
        BCurve::Ellipse { frame, radii } => {
            let (frame, k) = conic(frame)?;
            BCurve::Ellipse { frame, radii: radii.map(|r| r * k) }
        }
        BCurve::Polyline { points } => BCurve::Polyline { points: points.iter().map(|p| moved(a, *p)).collect() },
        BCurve::Spline { knots, points } => BCurve::Spline { knots: knots.clone(), points: points.iter().map(|p| moved(a, *p)).collect() },
        BCurve::RationalSpline { knots, homogeneous } => BCurve::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous
                .iter()
                .map(|h| {
                    let (p, w) = rational(h)?;
                    let q = moved(a, p);
                    Ok([q[0] * w, q[1] * w, q[2] * w, w])
                })
                .collect::<R<_>>()?,
        },
        BCurve::SurfaceIntersection { .. } => return Err(unsupported("a revolution of a traced intersection curve")),
        BCurve::OnSurface { .. } | BCurve::OnSurfaceRef { .. } => return Err(unsupported("a revolution of a curve on a procedural sweep")),
    })
}

/// `profile` revolved about `origin` and `axis`, then placed by `matrix`, as a
/// SURFACE_OF_REVOLUTION. Exact when the placement maps revolutions about the axis onto
/// revolutions: a rotation (or reflection, which turns the angle back) after one scale across
/// the axis and another along it. STEP's u is the angle, v the profile's parameter.
fn revolution(profile: &BCurve, origin: P3, axis: P3, matrix: &[[f64; 4]; 4], forward: bool) -> R<(Surface, Map)> {
    let a = affine(matrix);
    let l = &a.0;
    let k = unit(axis, "revolution axis")?;
    // An orthonormal frame (e1, e2, k): the placement scales e1 and e2 alike, keeps them
    // orthogonal to each other and to the image of k.
    let e1 = unit(if k[0].abs() < 0.9 { cross(k, [1.0, 0.0, 0.0]) } else { cross(k, [0.0, 1.0, 0.0]) }, "revolution axis")?;
    let e2 = cross(k, e1);
    let (le1, le2, lk) = (linear(l, e1), linear(l, e2), linear(l, k));
    let (across, along) = (norm(le1), norm(lk));
    let near = |x: f64, y: f64| (x - y).abs() <= SIMILAR * across.max(along);
    let keeps_revolutions = across > 0.0
        && along > 0.0
        && near(norm(le2), across)
        && [dot(le1, le2), dot(le1, lk), dot(le2, lk)].iter().all(|d| near(*d / across.max(along), 0.0));
    if !keeps_revolutions {
        return Err(unsupported("a revolution under a placement that does not keep it one"));
    }
    let turn = if dot(cross(l[0], l[1]), l[2]) > 0.0 { 1.0 } else { -1.0 };
    let similarity = near(across, along).then_some(across);
    let (profile, shift) = curve_with_shift(&placed_curve(profile, &a, similarity)?)?;
    let axis = Axis1 { origin: moved(&a, origin), direction: scale(lk, 1.0 / along) };
    // Record (u, v) is (profile, angle) when `forward`, else (angle, profile).
    let m = if forward { [[0.0, turn], [1.0, 0.0]] } else { [[turn, 0.0], [0.0, 1.0]] };
    Ok((Surface::Revolution { profile: Arc::new(profile), axis }, Map { m, t: [0.0, shift] }))
}

/// A record surface as a STEP surface, and how the record's (u, v) map onto STEP's.
pub fn surface(s: &BSurface) -> R<(Surface, Map)> {
    Ok(match s {
        BSurface::Plane { origin, u_axis, v_axis } => plane(*origin, *u_axis, *v_axis)?,
        BSurface::PlaneThrough { origin, u_point, v_point } => plane(*origin, sub(*u_point, *origin), sub(*v_point, *origin))?,
        BSurface::Cylinder { frame, radius } => (Surface::Cylinder { position: placement(frame), radius: *radius }, Map::IDENTITY),
        BSurface::Cone { frame, radius_at_origin, half_angle } if *half_angle == 0.0 => {
            // A cone of no angle (a round's straight edge) is the cylinder over its section, in the
            // same (u, v), as the CADIR reader reads it; STEP's semi-angle must be above 0.
            if !(*radius_at_origin > 0.0) {
                return Err(unsupported("a cone of no angle and no radius"));
            }
            (Surface::Cylinder { position: placement(frame), radius: *radius_at_origin }, Map::IDENTITY)
        }
        BSurface::Cone { frame, radius_at_origin, half_angle } => {
            // STEP's semi-angle is positive: a cone narrowing along z is the one widening along −z,
            // its frame turned over about x, (u, v) → (−u, −v).
            let k = half_angle.signum();
            let mut position = placement(frame);
            position.axis = scale(position.axis, k);
            (Surface::Cone { position, radius: *radius_at_origin, semi_angle: half_angle.abs() }, Map::linear([[k, 0.0], [0.0, k]]))
        }
        BSurface::Sphere { frame, radius } => (Surface::Sphere { position: placement(frame), radius: *radius }, Map::IDENTITY),
        BSurface::Torus { frame, major_radius, minor_radius, .. } => {
            if singular_torus(s, 0.0) {
                return Err(unsupported("a singular torus without its NURBS form"));
            }
            (Surface::Torus { position: placement(frame), major_radius: *major_radius, minor_radius: *minor_radius }, Map::IDENTITY)
        }
        BSurface::Spline { u_knots, v_knots, points } => (bspline_surface(u_knots, v_knots, points.clone(), None)?, Map::IDENTITY),
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let mut points = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for row in homogeneous {
                let (p, w): (Vec<P3>, Vec<f64>) = row.iter().map(rational).collect::<R<Vec<_>>>()?.into_iter().unzip();
                points.push(p);
                weights.push(w);
            }
            (bspline_surface(u_knots, v_knots, points, Some(weights))?, Map::IDENTITY)
        }
        BSurface::PlacedRevolution { profile, origin, axis, matrix, forward } => revolution(profile, *origin, *axis, matrix, *forward)?,
        BSurface::BallPatch { .. } => return Err("a ball patch's label (its face is written as its NURBS form)".into()),
        BSurface::Blend { .. } => return Err("a blend's label (its face is written as its NURBS form)".into()),
        // STEP has no helicoid: a screw sweep is written as its net, with its pcurves.
        BSurface::Sweep { .. } => return Err("a sweep's label (its face is written as its NURBS form)".into()),
        // STEP has no entity for the exact sweep: its net, the B-spline the face's (u, v) are
        // on and within the record's certified bound of the sweep, is written in its place.
        BSurface::ProceduralSweep(sweep) => (net(&sweep.net)?, Map::IDENTITY),
    })
}

/// A procedural sweep's net as the B-spline surface it is: its rows along u, each stored
/// coefficient (weighted when rational) back over its weight.
fn net(n: &NurbsSurfaceRecord) -> R<Surface> {
    let (nu, nv) = net_counts(n)?;
    let mut points = Vec::new();
    let mut weights = n.weights.as_ref().map(|_| Vec::new());
    for i in 0..nu {
        let mut row = Vec::new();
        let mut row_weights = Vec::new();
        for j in 0..nv {
            let (p, w) = net_point(n, i, j, nv)?;
            row.push(p);
            row_weights.push(w);
        }
        points.push(row);
        if let Some(rows) = &mut weights {
            rows.push(row_weights);
        }
    }
    bspline_surface(&n.u_knots, &n.v_knots, points, weights)
}

/// The net's control counts along u and v, checked against its coefficients.
fn net_counts(n: &NurbsSurfaceRecord) -> R<(usize, usize)> {
    let bad = || "a procedural sweep's net does not hold its counts".to_string();
    let (nu, nv) = (usize::try_from(n.u_count).map_err(|_| bad())?, usize::try_from(n.v_count).map_err(|_| bad())?);
    if nu == 0 || nv == 0 || nu.checked_mul(nv) != Some(n.points.len()) || n.weights.as_ref().is_some_and(|w| w.len() != n.points.len()) {
        return Err(bad());
    }
    Ok((nu, nv))
}

/// The net's control point `(i, j)` and its weight (1 for a polynomial net).
fn net_point(n: &NurbsSurfaceRecord, i: usize, j: usize, nv: usize) -> R<(P3, f64)> {
    let bad = || "a procedural sweep's net does not hold its counts".to_string();
    let k = i.checked_mul(nv).and_then(|k| k.checked_add(j)).ok_or_else(bad)?;
    let p = n.points.get(k).copied().ok_or_else(bad)?;
    match &n.weights {
        Some(w) => rational(&[p[0], p[1], p[2], w.get(k).copied().ok_or_else(bad)?]),
        None => Ok((p, 1.0)),
    }
}

/// An edge on a procedural sweep (`c`, its record curve, on `b`'s screw owners) as the B-spline
/// its (u, v) line traces on the sweep's net, in the edge's own parameter: a line holding u at
/// the net's first or last u knot is that row of control points, the net's B-spline along v
/// there, read through the line's affine map from the edge's parameter to v (a line holding v
/// likewise). The curve lies on the net the face is written as, so the pcurves of the edge's
/// uses stay its pcurves. Any other curve on a sweep is not supported yet.
fn sweep_edge(b: &Brep, c: &BCurve) -> R<Curve> {
    let (n, uv) = match c {
        BCurve::OnSurface { surface, uv_curve, .. } => match surface.as_ref() {
            BSurface::ProceduralSweep(s) => (&s.net, uv_curve),
            _ => return Err(unsupported("a curve on a surface that is no procedural sweep")),
        },
        BCurve::OnSurfaceRef { owner, uv_curve, .. } => {
            let s = b.screw_owners.get(*owner as usize).ok_or_else(|| "a curve on a screw owner the record does not hold".to_string())?;
            (&s.net, uv_curve)
        }
        other => return curve(other),
    };
    let not_side = || unsupported("a curve on a procedural sweep that is not a side of its net");
    // The line's ends and its parameter interval: a degree-1 spline of two points (a rational
    // one with equal weights is the same line).
    let (ends, knots) = match uv {
        Curve2::Spline { knots, points } => match points.as_slice() {
            [a, b] => ([*a, *b], knots),
            _ => return Err(not_side()),
        },
        Curve2::RationalSpline { knots, homogeneous } => match homogeneous.as_slice() {
            [a, b] if a[2] > 0.0 && a[2] == b[2] => ([[a[0] / a[2], a[1] / a[2]], [b[0] / b[2], b[1] / b[2]]], knots),
            _ => return Err(not_side()),
        },
    };
    let [s0, s1] = match knots.as_slice() {
        [a, b, c, d] if a == b && c == d && a < c => [*a, *c],
        _ => return Err(not_side()),
    };
    let (nu, nv) = net_counts(n)?;
    // Which end of `knots` the parameter `x` is: the first or the last row.
    let end = |knots: &[f64], count: usize, x: f64| {
        if knots.first() == Some(&x) {
            Some(0)
        } else if knots.last() == Some(&x) {
            count.checked_sub(1)
        } else {
            None
        }
    };
    let [a, z] = ends;
    let (row, along, from, to): (Vec<(usize, usize)>, &[f64], f64, f64) = if a[0] == z[0] && a[1] != z[1] {
        let i = end(&n.u_knots, nu, a[0]).ok_or_else(not_side)?;
        ((0..nv).map(|j| (i, j)).collect(), &n.v_knots, a[1], z[1])
    } else if a[1] == z[1] && a[0] != z[0] {
        let j = end(&n.v_knots, nv, a[1]).ok_or_else(not_side)?;
        ((0..nu).map(|i| (i, j)).collect(), &n.u_knots, a[0], z[0])
    } else {
        return Err(not_side());
    };
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (i, j) in row {
        let (p, w) = net_point(n, i, j, nv)?;
        points.push(p);
        weights.push(w);
    }
    // The net's parameter x along the side is the edge's s = s0 + (x - from) (s1 - s0) / (to -
    // from): the same where the line runs from s0 to s1 (the knots kept as they are), the
    // knots mapped and the side reversed where it runs the other way.
    let edge_knots: Vec<f64> = if from == s0 && to == s1 {
        along.to_vec()
    } else {
        let scale = (s1 - s0) / (to - from);
        if !scale.is_finite() || scale == 0.0 {
            return Err(not_side());
        }
        let mut mapped: Vec<f64> = along.iter().map(|x| s0 + (x - from) * scale).collect();
        if scale < 0.0 {
            mapped.reverse();
            points.reverse();
            weights.reverse();
        }
        mapped
    };
    bspline_curve(&edge_knots, points, n.weights.as_ref().map(|_| weights))
}

/// A ring torus needs a positive clearance between its tube and axis resolved at the
/// record's intersection tolerance. Use the same classification for stored and newly
/// proved labels; keeping the NURBS changes no geometry when the clearance is unresolved.
fn singular_torus(surface: &BSurface, tolerance: f64) -> bool {
    matches!(surface, BSurface::Torus { major_radius, minor_radius, .. } if major_radius - minor_radius <= tolerance)
}

/// Whether a face keeps its NURBS parameters and pcurves: a procedural definition or a
/// singular torus cannot be written as an ordinary analytic STEP surface. The CADIR writer makes
/// the same choice, as its own policy: CADIR's torus takes equal radii, but the face is kept on
/// its NURBS form there too.
pub fn as_form(face: &Face, tolerance: f64) -> bool {
    face.nurbs.is_some()
        && (matches!(face.surface, BSurface::BallPatch { .. } | BSurface::Blend { .. } | BSurface::Sweep { .. } | BSurface::ProceduralSweep(_))
            || singular_torus(&face.surface, tolerance))
}

/// A record pcurve in the STEP surface's parameters: its control points through `map` (an affine
/// map, exact on a B-spline and on a NURBS's de-homogenised control points).
pub fn pcurve(c: &Curve2, map: Map) -> R<Curve> {
    let lift = |p: [f64; 2]| {
        let [u, v] = map.apply(p);
        [u, v, 0.0]
    };
    match c {
        Curve2::Spline { knots, points } => bspline_curve(knots, points.iter().map(|p| lift(*p)).collect(), None),
        Curve2::RationalSpline { knots, homogeneous } => {
            let mut points = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for h in homogeneous {
                let w = h[2];
                if !(w > 0.0) {
                    return Err("a pcurve with a non-positive rational weight".into());
                }
                points.push(lift([h[0] / w, h[1] / w]));
                weights.push(w);
            }
            bspline_curve(knots, points, Some(weights))
        }
    }
}

/// The STEP items a record became.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// The MANIFOLD_SOLID_BREP or BREP_WITH_VOIDS of each material region, in region order.
    pub solids: Vec<u64>,
    /// The SHELL_BASED_SURFACE_MODEL of the open shells, if there are any.
    pub sheets: Option<u64>,
    /// The ADVANCED_FACE of each record face, in the record's face order (0 for a face no shell
    /// lists, which a valid record has none of).
    pub faces: Vec<u64>,
}

/// A solid of a record: the outer shell of a material region and the shells of the voids inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct SolidShells {
    pub outer: u32,
    pub voids: Vec<u32>,
}

/// How a record's shells make up exchange items: a solid per material region, in region order,
/// and the open shells (sheets), in shell order. Wire and vertex shells, and material regions
/// that meet across a shell, have no exchange form here and are refused.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub solids: Vec<SolidShells>,
    pub sheets: Vec<u32>,
}

/// The record's [`Layout`].
pub fn layout(b: &Brep) -> R<Layout> {
    // The bounded region each closed shell is the outer shell of.
    let mut outer_of: Vec<Option<usize>> = vec![None; b.shells.len()];
    for (ri, region) in b.regions.iter().enumerate().skip(1) {
        if let Some(slot) = region.shells.first().and_then(|s| outer_of.get_mut(*s as usize)) {
            *slot = Some(ri);
        }
    }
    let mut out = Layout::default();
    for region in b.regions.iter().skip(1).filter(|r| !r.void) {
        let (Some(&outer), inner) = (region.shells.first(), region.shells.get(1..).unwrap_or(&[])) else { continue };
        let mut voids = Vec::new();
        for &shell in inner {
            match outer_of.get(shell as usize).copied().flatten() {
                Some(v) if b.regions.get(v).is_some_and(|r| r.void) => voids.push(shell),
                Some(_) => return Err(unsupported("material regions that meet across a shell")),
                // An open shell inside the material: one of the sheets.
                None => {}
            }
        }
        out.solids.push(SolidShells { outer, voids });
    }
    for (si, shell) in b.shells.iter().enumerate() {
        match shell {
            Shell::Faces { .. } if outer_of.get(si).copied().flatten().is_none() => out.sheets.push(index(si)?),
            Shell::Faces { .. } => {}
            Shell::Wire { .. } | Shell::Vertex { .. } => return Err(unsupported("wire and vertex shells")),
        }
    }
    Ok(out)
}

/// `b` with each face that is a rational NURBS, or a round of an exact class held as a blend by
/// its definition, labelled as the cylinder, cone, sphere or torus its NURBS form proves, holding
/// that form: a cylinder's rim rounded is a torus, and STEP has the surface where the record has
/// its rational net, which a reader measures a little off (volume, bounding box). The proof is
/// the kernel's ([`analytic_label`]: the form lies on the surface and the surface evaluates as
/// the form). A form with no proved kind, or a horn or spindle torus whose pole topology must
/// remain a spline, keeps its NURBS. The record itself is not changed, `b` borrowed where no
/// face is such a form.
fn analytic_rounds(b: &Brep) -> R<Cow<'_, Brep>> {
    let candidate = |f: &Face| match (&f.surface, &f.nurbs) {
        (BSurface::RationalSpline { .. }, None) => true,
        (BSurface::Blend { definition }, Some(_)) => matches!(**definition, BlendDefinition::ExactRound(_)),
        _ => false,
    };
    if !b.faces.iter().any(candidate) {
        return Ok(Cow::Borrowed(b));
    }
    // the kernel the application's solids were built with: its fixes decide what is proved on a form
    let mut k = solidcore::kernel::Kernel::new(&solidcore::kernel::KernelOptions::default());
    for name in solidcore_ops::session::fixes() {
        if let Some(on) = k.fixes.flag_mut(name) {
            *on = true;
        }
    }
    let mut out = b.clone();
    for face in out.faces.iter_mut().filter(|f| candidate(f)) {
        let invalid = |e: solidcore_record::brep::Invalid| format!("a round's analytic surface: {}", e.0);
        let form = face.nurbs.as_ref().unwrap_or(&face.surface);
        let net = solidcore_convert::surface(form).map_err(invalid)?;
        if let Some(label) = analytic_label(&k, &net, face.domain).map_err(|e| format!("a round's analytic surface: {e}"))? {
            let label = solidcore_convert::record_surface(label).map_err(invalid)?;
            // A horn or spindle has a singular circle parametrisation on the axis.
            // Keep its NURBS and pole topology instead of promoting it to a ring torus.
            if singular_torus(&label, b.tolerance) {
                continue;
            }
            let form = face.nurbs.take().unwrap_or_else(|| face.surface.clone());
            face.surface = label;
            face.nurbs = Some(form);
        }
    }
    Ok(Cow::Owned(out))
}

/// Write `b`'s solids and sheets, each item named `name`.
pub fn brep(g: &mut GeomWriter<'_>, b: &Brep, name: &str) -> R<Written> {
    brep_with_forms(g, b, name, |_| false)
}

/// As [`brep`], but keep the parameter surface of faces whose analytic label the target
/// format cannot express. Do this after analytic recognition, before orienting any trims.
pub fn brep_with_forms(g: &mut GeomWriter<'_>, b: &Brep, name: &str, use_form: fn(&BSurface) -> bool) -> R<Written> {
    let mut record = analytic_rounds(b)?;
    if record.faces.iter().any(|face| use_form(&face.surface)) {
        for face in record.to_mut().faces.iter_mut().filter(|face| use_form(&face.surface)) {
            face.surface = face.nurbs.take().ok_or_else(|| unsupported("analytic face without its parameter surface"))?;
        }
    }
    let b = record.as_ref();
    let layout = layout(b)?;
    let mut w = BrepWriter {
        g,
        b,
        surfaces: vec![None; b.faces.len()],
        vertices: vec![None; b.vertices.len()],
        edges: vec![None; b.edges.len()],
        faces: vec![None; b.faces.len()],
    };
    let item_name = Param::Str(name.to_string());
    let mut out = Written::default();
    for solid in &layout.solids {
        let shell = w.shell(solid.outer, true)?;
        let mut voids = Vec::with_capacity(solid.voids.len());
        for &v in &solid.voids {
            let void = w.shell(v, true)?;
            voids.push(r(w.g.w.add_distinct("ORIENTED_CLOSED_SHELL", &[s(), Param::Derived, r(void), boolean(true)])));
        }
        out.solids.push(if voids.is_empty() {
            w.g.w.add_distinct("MANIFOLD_SOLID_BREP", &[item_name.clone(), r(shell)])
        } else {
            w.g.w.add_distinct("BREP_WITH_VOIDS", &[item_name.clone(), r(shell), list(voids)])
        });
    }
    let mut sheets = Vec::with_capacity(layout.sheets.len());
    for &si in &layout.sheets {
        sheets.push(r(w.shell(si, false)?));
    }
    if !sheets.is_empty() {
        out.sheets = Some(w.g.w.add_distinct("SHELL_BASED_SURFACE_MODEL", &[item_name, list(sheets)]));
    }
    out.faces = w.faces.iter().map(|f| f.map_or(0, |(id, _)| id)).collect();
    Ok(out)
}

/// The face's outer loop: the one edge loop whose pcurves run counter-clockwise in (u, v) about
/// the natural normal (the record's loop convention); `None` when no single loop does.
pub fn outer_loop(b: &Brep, face: &Face) -> Option<usize> {
    let mut ccw = face.loops.iter().enumerate().filter_map(|(li, l)| match l {
        Loop::Edges { edges } => {
            let mut ring = Vec::new();
            for u in edges {
                let [t0, t1] = edge_of(b, u.edge).ok()?.interval;
                for k in 0..AREA_SAMPLES {
                    let f = k as f64 / AREA_SAMPLES as f64;
                    ring.push(solidcore_ops::pcurve::eval(&u.pcurve, if u.forward { t0 + (t1 - t0) * f } else { t1 - (t1 - t0) * f })?);
                }
            }
            (signed_area(&ring) > 0.0).then_some(li)
        }
        Loop::Vertex { .. } => None,
    });
    let first = ccw.next();
    if ccw.next().is_some() { None } else { first }
}

fn index(i: usize) -> R<u32> {
    u32::try_from(i).map_err(|_| "too many items".to_string())
}

struct BrepWriter<'g, 'w, 'b> {
    g: &'g mut GeomWriter<'w>,
    b: &'b Brep,
    /// Each face's STEP surface and parameter map, once worked out.
    surfaces: Vec<Option<(Arc<Surface>, Map)>>,
    vertices: Vec<Option<u64>>,
    edges: Vec<Option<u64>>,
    /// Each face's ADVANCED_FACE and the side it was written with (true: the natural normal).
    faces: Vec<Option<(u64, bool)>>,
}

fn face_of(b: &Brep, f: u32) -> R<&Face> {
    b.faces.get(f as usize).ok_or_else(|| format!("face {f}: no such face"))
}

fn edge_of(b: &Brep, e: u32) -> R<&Edge> {
    b.edges.get(e as usize).ok_or_else(|| format!("edge {e}: no such edge"))
}

impl BrepWriter<'_, '_, '_> {
    fn surface(&mut self, f: u32) -> R<(Arc<Surface>, Map)> {
        if let Some(Some(s)) = self.surfaces.get(f as usize) {
            return Ok(s.clone());
        }
        let face = face_of(self.b, f)?;
        if as_form(face, self.b.tolerance) {
            let s = (Arc::new(surface(face.parameters()).map_err(|m| format!("face {f}: {m}"))?.0), Map::IDENTITY);
            if let Some(slot) = self.surfaces.get_mut(f as usize) {
                *slot = Some(s.clone());
            }
            return Ok(s);
        }
        let (s, map) = surface(&face.surface).map_err(|m| format!("face {f}: {m}"))?;
        // A face on its NURBS form is written as the analytic surface it is, with no pcurves
        // (STEP's are in the angle); only which way its normal points carries over.
        let map = match &face.nurbs {
            Some(n) => form_map(&face.surface, n, face.domain, map).ok_or_else(|| format!("face {f}: its NURBS form has no normal"))?,
            // STEP's torus has no tube start: its pcurves would be off by it.
            None if matches!(face.surface, BSurface::Torus { tube_start, .. } if tube_start != 0.0) => {
                return Err(format!("face {f}: a torus with a tube start and no NURBS form"));
            }
            None => map,
        };
        let s = (Arc::new(s), map);
        if let Some(slot) = self.surfaces.get_mut(f as usize) {
            *slot = Some(s.clone());
        }
        Ok(s)
    }

    fn vertex(&mut self, v: u32) -> R<u64> {
        if let Some(Some(id)) = self.vertices.get(v as usize) {
            return Ok(*id);
        }
        let point = self.b.vertices.get(v as usize).ok_or_else(|| format!("vertex {v}: no such vertex"))?.point;
        let p = self.g.point(point);
        let id = self.g.w.add_distinct("VERTEX_POINT", &[s(), r(p)]);
        if let Some(slot) = self.vertices.get_mut(v as usize) {
            *slot = Some(id);
        }
        Ok(id)
    }

    fn edge(&mut self, e: u32) -> R<u64> {
        if let Some(Some(id)) = self.edges.get(e as usize) {
            return Ok(*id);
        }
        let edge = edge_of(self.b, e)?;
        let (start, end) = (self.vertex(edge.vertices[0])?, self.vertex(edge.vertices[1])?);
        let geometry = self.edge_geometry(edge).map_err(|m| format!("edge {e}: {m}"))?;
        let id = self.g.w.add_distinct("EDGE_CURVE", &[s(), r(start), r(end), r(geometry), boolean(true)]);
        if let Some(slot) = self.edges.get_mut(e as usize) {
            *slot = Some(id);
        }
        Ok(id)
    }

    /// The edge's curve, with the pcurves of its uses when it has one or two (a SURFACE_CURVE
    /// holds at most two).
    fn edge_geometry(&mut self, edge: &Edge) -> R<u64> {
        let curve_3d = sweep_edge(self.b, &edge.curve)?;
        if !(1..=2).contains(&edge.uses.len()) {
            return Ok(self.g.curve(&curve_3d));
        }
        let b = self.b;
        let mut associated = Vec::with_capacity(edge.uses.len());
        for u in &edge.uses {
            let face = face_of(b, u.face)?;
            if face.nurbs.is_some() && !as_form(face, b.tolerance) {
                continue;
            }
            let Some(Loop::Edges { edges }) = face.loops.get(u.r#loop as usize) else {
                return Err(format!("face {}: loop {} is no edge loop", u.face, u.r#loop));
            };
            let used = edges.get(u.position as usize).ok_or_else(|| format!("face {}: no use at {}", u.face, u.position))?;
            let (surface, map) = self.surface(u.face)?;
            associated.push(Associated::Pcurve(Pcurve { surface, curve: Arc::new(pcurve(&used.pcurve, map)?) }));
        }
        if associated.is_empty() {
            return Ok(self.g.curve(&curve_3d));
        }
        let seam = associated.len() == 2 && matches!(edge.uses.as_slice(), [a, b] if a.face == b.face);
        let kind = if seam { SurfaceCurveKind::Seam } else { SurfaceCurveKind::Surface };
        Ok(self.g.curve(&Curve::SurfaceCurve { kind, curve_3d: Arc::new(curve_3d), associated, master: PreferredRep::Curve3d }))
    }

    /// The face as a shell uses it, `side` true where its normal there is its surface's natural
    /// normal: its ADVANCED_FACE, or an ORIENTED_FACE of the other side of it.
    fn face(&mut self, f: u32, side: bool) -> R<u64> {
        if let Some(Some((id, written))) = self.faces.get(f as usize).copied() {
            return Ok(if written == side { id } else { self.g.w.add_distinct("ORIENTED_FACE", &[s(), Param::Derived, r(id), boolean(false)]) });
        }
        let face = face_of(self.b, f)?;
        let (surface, map) = self.surface(f)?;
        let geometry = self.g.surface(&surface);
        let outer = outer_loop(self.b, face);
        let mut bounds = Vec::with_capacity(face.loops.len());
        for (li, l) in face.loops.iter().enumerate() {
            let lp = match l {
                Loop::Edges { edges } => {
                    // Counter-clockwise about the side's normal: the record's order on the natural
                    // side, reversed on the other.
                    let mut oriented = Vec::with_capacity(edges.len());
                    let uses: Box<dyn Iterator<Item = _>> = if side { Box::new(edges.iter()) } else { Box::new(edges.iter().rev()) };
                    for u in uses {
                        let e = self.edge(u.edge)?;
                        let along = boolean(u.forward == side);
                        oriented.push(r(self.g.w.add_distinct("ORIENTED_EDGE", &[s(), Param::Derived, Param::Derived, r(e), along])));
                    }
                    self.g.w.add_distinct("EDGE_LOOP", &[s(), list(oriented)])
                }
                Loop::Vertex { vertex } => {
                    let v = self.vertex(*vertex)?;
                    self.g.w.add_distinct("VERTEX_LOOP", &[s(), r(v)])
                }
            };
            let kind = if outer == Some(li) { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            bounds.push(r(self.g.w.add_distinct(kind, &[s(), r(lp), boolean(true)])));
        }
        let same_sense = side == map.keeps_normal();
        let id = self.g.w.add_distinct("ADVANCED_FACE", &[s(), list(bounds), r(geometry), boolean(same_sense)]);
        if let Some(slot) = self.faces.get_mut(f as usize) {
            *slot = Some((id, side));
        }
        Ok(id)
    }

    /// A face shell: CLOSED_SHELL when it bounds a region, else OPEN_SHELL.
    fn shell(&mut self, si: u32, closed: bool) -> R<u64> {
        let b = self.b;
        let Some(Shell::Faces { faces, wires }) = b.shells.get(si as usize) else {
            return Err(format!("shell {si}: not a face shell"));
        };
        if !wires.is_empty() {
            return Err(unsupported("wire edges inside a face shell"));
        }
        let mut entries = Vec::with_capacity(faces.len());
        for of in faces {
            entries.push(r(self.face(of.face, of.forward)?));
        }
        let kind = if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" };
        Ok(self.g.w.add_distinct(kind, &[s(), list(entries)]))
    }
}

/// Signed area of a closed polygon in (u, v): positive counter-clockwise.
fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let n = ring.len();
    0.5 * (0..n).filter_map(|i| Some((ring.get(i)?, ring.get((i + 1) % n)?))).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>()
}

/// The map of a face on its NURBS form `n`: no pcurve goes through it, so it only says whether
/// the face's natural normal (the NURBS's, which the loops follow) is the STEP surface's. The
/// record's cylinder, cone, sphere and torus have their natural normal pointing away from the
/// axis (the sphere's centre, the torus's centre circle); `None` when the NURBS has no normal at
/// its domain's centre.
pub fn form_map(analytic: &BSurface, n: &BSurface, domain: [[f64; 2]; 2], map: Map) -> Option<Map> {
    let eval = crate::kernel::SurfaceEval::new(n).ok()?;
    let (p, su, sv) = eval.derivs(0.5 * (domain[0][0] + domain[0][1]), 0.5 * (domain[1][0] + domain[1][1]))?;
    let normal = su.cross(sv);
    let away = |f: &Frame| {
        let o = solidcore_record::Vec3::new(f.origin[0], f.origin[1], f.origin[2]);
        let z = solidcore_record::Vec3::new(f.x_axis[0], f.x_axis[1], f.x_axis[2]).cross(solidcore_record::Vec3::new(
            f.y_axis[0],
            f.y_axis[1],
            f.y_axis[2],
        ));
        let d = p - o;
        (o, z, d - z * d.dot(z))
    };
    let outward = match analytic {
        BSurface::Cylinder { frame, .. } | BSurface::Cone { frame, .. } => away(frame).2,
        BSurface::Sphere { frame, .. } => p - away(frame).0,
        BSurface::Torus { frame, major_radius, .. } => {
            let (o, _, radial) = away(frame);
            p - (o + radial.normalized()? * *major_radius)
        }
        _ => return None,
    };
    let along = normal.dot(outward);
    if !(along.abs() > 0.0) {
        return None;
    }
    let keeps = (along > 0.0) == map.keeps_normal();
    Some(Map::linear([[1.0, 0.0], [0.0, if keeps { 1.0 } else { -1.0 }]]))
}
