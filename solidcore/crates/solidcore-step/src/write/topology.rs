//! A schema 4 record ([`solidcore_record::brep`]) as ISO 10303-42 topology, the inverse of
//! [`crate::topology`]. Each bounded material region becomes a MANIFOLD_SOLID_BREP, or a
//! BREP_WITH_VOIDS when voids lie inside it (each void's CLOSED_SHELL through an
//! ORIENTED_CLOSED_SHELL); the open shells become one SHELL_BASED_SURFACE_MODEL. Faces are ADVANCED_FACEs on their
//! exact surface, bounded by a FACE_OUTER_BOUND (the loop that runs counter-clockwise in (u, v))
//! and FACE_BOUNDs of EDGE_LOOPs of ORIENTED_EDGEs, or of VERTEX_LOOPs. A whole sphere's seam is
//! no edge of the solid: the loop out and back along it, where it is the face's only one, is
//! written as a VERTEX_LOOP at a pole ([`BrepWriter::sphere_pole`]). Each EDGE_CURVE runs on
//! its exact curve from the record edge's start vertex (interval min) to its end (max), its
//! same_sense .T.; an edge one or two faces use is a SURFACE_CURVE (SEAM_CURVE when one face
//! uses it twice) carrying the PCURVEs of its uses where representable, in the STEP
//! surface's parameters. For an oblique circle on a sphere held on its rational form, the
//! supplementary angular pcurve is a bounded cubic approximation of the exact 3D master.
//! In a STEP product its error is at most half the body's stated distance uncertainty.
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
use solidcore::math::det;
use solidcore::nurbs::math::gamma;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use solidcore::surface::face_surface::{analytic_label, wound_label};
use solidcore_record::brep::blend::BlendDefinition;

use solidcore_record::brep::{Brep, Curve as BCurve, Curve2, Edge, Face, Frame, Loop, Shell, Surface as BSurface};

use super::{GeomWriter, boolean, list, r, s};
use crate::geom::{
    Axis1, BSplineCurve, BSplineSurface, Curve, CurveForm, KnotSpec, Logical, P3, Placement, PreferredRep, Surface, SurfaceCurveKind, SurfaceForm,
    add, cross, dot, norm, scale, sub,
};
use crate::kernel::CurveEval;
use crate::p21::Param;
use crate::read::R;

/// Points of each use's pcurve the loops' (u, v) areas are taken over.
const AREA_SAMPLES: usize = 16;
/// How far (relative to its scales) a revolution's placement may be from one that keeps it a
/// revolution, or from a similarity.
const SIMILAR: f64 = 1e-9;
/// Spans of a sphere's seam its points are taken between, to tell a meridian from another curve
/// between the poles.
const MERIDIAN_SAMPLES: usize = 8;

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

/// A B-spline curve that says what it knows of itself rather than `.U.`: `closed_curve` whether its
/// ends meet within `tolerance`, to their rounding ([`BSplineCurve::closure`]);
/// `self_intersect` `.F.` for a straight segment (a degree-1 spline of two points), which never
/// crosses itself, and otherwise unknown without searching the curve.
fn bspline_curve(full: &[f64], points: Vec<P3>, weights: Option<Vec<f64>>, tolerance: f64) -> R<Curve> {
    let degree = degree(full, points.len())?;
    let (knots, multiplicities) = knots_of(full);
    let straight = degree == 1 && points.len() == 2;
    let mut curve = BSplineCurve {
        degree,
        points,
        weights,
        knots,
        multiplicities,
        form: CurveForm::Unspecified,
        closed: Logical::Unknown,
        self_intersect: if straight { Logical::False } else { Logical::Unknown },
        knot_spec: KnotSpec::Unspecified,
    };
    curve.closed = curve.closure(tolerance);
    Ok(Curve::BSpline(Box::new(curve)))
}

/// Homogeneous `[x w, y w, z w, w]` as the point and its weight.
fn rational(h: &[f64; 4]) -> R<(P3, f64)> {
    let w = h[3];
    if w > 0.0 { Ok(([h[0] / w, h[1] / w, h[2] / w], w)) } else { Err("a non-positive rational weight".into()) }
}

/// A record curve as the STEP curve, and the parameter shift `t_step - t_record` (non-zero only
/// for an ellipse with `radii[0] < radii[1]`, which is turned a quarter turn about its normal so
/// `semi_axis_1 >= semi_axis_2` while keeping its 3D points and direction).
fn curve_with_shift(c: &BCurve, tolerance: f64) -> R<(Curve, f64)> {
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
        BCurve::Spline { knots, points } => (bspline_curve(knots, points.clone(), None, tolerance)?, 0.0),
        BCurve::RationalSpline { knots, homogeneous } => {
            let (points, weights): (Vec<P3>, Vec<f64>) = homogeneous.iter().map(rational).collect::<R<Vec<_>>>()?.into_iter().unzip();
            (bspline_curve(knots, points, Some(weights), tolerance)?, 0.0)
        }
        BCurve::SurfaceIntersection { .. } => return Err(unsupported("a traced intersection curve")),
    })
}

/// A record curve as the STEP curve, with ellipses oriented so `semi_axis_1 >= semi_axis_2`; a
/// B-spline's `closed_curve` decided at `tolerance`, the model's (the record's
/// [`Brep::tolerance`]).
pub fn curve(c: &BCurve, tolerance: f64) -> R<Curve> {
    Ok(curve_with_shift(c, tolerance)?.0)
}

/// A B-spline surface with `u_closed` and `v_closed` decided at `tolerance` from the kernel's
/// certified boundary `gaps` ([`BSplineSurface::closure`]); `self_intersect` stays unknown.
fn bspline_surface(
    u_knots: &[f64],
    v_knots: &[f64],
    points: Vec<Vec<P3>>,
    weights: Option<Vec<Vec<f64>>>,
    tolerance: f64,
    gaps: [Option<f64>; 2],
) -> R<Surface> {
    let (u_degree, v_degree) = (degree(u_knots, points.len())?, degree(v_knots, points.first().map_or(0, Vec::len))?);
    let ((u_knots, u_multiplicities), (v_knots, v_multiplicities)) = (knots_of(u_knots), knots_of(v_knots));
    let mut surface = BSplineSurface {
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
    };
    [surface.u_closed, surface.v_closed] = surface.closure(tolerance, gaps);
    Ok(Surface::BSpline(Box::new(surface)))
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
    })
}

/// `profile` revolved about `origin` and `axis`, then placed by `matrix`, as a
/// SURFACE_OF_REVOLUTION. Exact when the placement maps revolutions about the axis onto
/// revolutions: a rotation (or reflection, which turns the angle back) after one scale across
/// the axis and another along it. STEP's u is the angle, v the profile's parameter.
fn revolution(profile: &BCurve, origin: P3, axis: P3, matrix: &[[f64; 4]; 4], forward: bool, tolerance: f64) -> R<(Surface, Map)> {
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
    let (profile, shift) = curve_with_shift(&placed_curve(profile, &a, similarity)?, tolerance)?;
    let axis = Axis1 { origin: moved(&a, origin), direction: scale(lk, 1.0 / along) };
    // Record (u, v) is (profile, angle) when `forward`, else (angle, profile).
    let m = if forward { [[0.0, turn], [1.0, 0.0]] } else { [[turn, 0.0], [0.0, 1.0]] };
    Ok((Surface::Revolution { profile: Arc::new(profile), axis }, Map { m, t: [0.0, shift] }))
}

/// A record surface as a STEP surface, and how the record's (u, v) map onto STEP's; a B-spline's
/// `u_closed` / `v_closed` (and a revolved B-spline profile's `closed_curve`) decided at
/// `tolerance`, the model's (the record's [`Brep::tolerance`]).
pub fn surface(s: &BSurface, tolerance: f64) -> R<(Surface, Map)> {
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
        BSurface::Spline { u_knots, v_knots, points } => {
            (bspline_surface(u_knots, v_knots, points.clone(), None, tolerance, crate::kernel::boundary_gaps(s))?, Map::IDENTITY)
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let mut points = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for row in homogeneous {
                let (p, w): (Vec<P3>, Vec<f64>) = row.iter().map(rational).collect::<R<Vec<_>>>()?.into_iter().unzip();
                points.push(p);
                weights.push(w);
            }
            (bspline_surface(u_knots, v_knots, points, Some(weights), tolerance, crate::kernel::boundary_gaps(s))?, Map::IDENTITY)
        }
        BSurface::PlacedRevolution { profile, origin, axis, matrix, forward } => revolution(profile, *origin, *axis, matrix, *forward, tolerance)?,
        BSurface::BallPatch { .. } => return Err("a ball patch's label (its face is written as its NURBS form)".into()),
        BSurface::Blend { .. } => return Err("a blend's label (its face is written as its NURBS form)".into()),
        // STEP has no helicoid: a screw sweep is written as its net, with its pcurves.
        BSurface::Sweep { .. } => return Err("a sweep's label (its face is written as its NURBS form)".into()),
    })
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
        && (matches!(face.surface, BSurface::BallPatch { .. } | BSurface::Blend { .. } | BSurface::Sweep { .. })
            || singular_torus(&face.surface, tolerance))
}

/// How far apart a pcurve's two ends may be and still be one point, for its `closed_curve`. The
/// model tolerance is a 3D distance, nothing in (u, v), so this comes from the control points
/// alone, the smaller of:
/// - [`PCURVE_ROUNDING`] of the largest coordinate: the rounding of points made at that size (a
///   full circle's last point, computed by a sine of a full turn, misses its first by about 1e-15
///   of it);
/// - [`PCURVE_GAP`] of the longer side of the control points' box, the curve's own range: a curve
///   short beside its distance from the origin is not closed by that distance.
fn pcurve_tolerance(points: &[P3]) -> f64 {
    let (mut size, mut range) = (0.0_f64, 0.0_f64);
    for axis in 0..3 {
        let (lo, hi) = points.iter().filter_map(|p| p.get(axis)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        size = size.max(lo.abs()).max(hi.abs());
        range = range.max(hi - lo);
    }
    (PCURVE_ROUNDING * size).min(PCURVE_GAP * range)
}

/// See [`pcurve_tolerance`].
const PCURVE_ROUNDING: f64 = 1e-12;
/// See [`pcurve_tolerance`].
const PCURVE_GAP: f64 = 1e-6;

/// A record pcurve in the STEP surface's parameters: its control points through `map` (an affine
/// map, exact on a B-spline and on a NURBS's de-homogenised control points). Its `closed_curve` is
/// decided at [`pcurve_tolerance`].
pub fn pcurve(c: &Curve2, map: Map) -> R<Curve> {
    let lift = |p: [f64; 2]| {
        let [u, v] = map.apply(p);
        [u, v, 0.0]
    };
    match c {
        Curve2::Spline { knots, points } => {
            let points: Vec<P3> = points.iter().map(|p| lift(*p)).collect();
            let tolerance = pcurve_tolerance(&points);
            bspline_curve(knots, points, None, tolerance)
        }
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
            let tolerance = pcurve_tolerance(&points);
            bspline_curve(knots, points, Some(weights), tolerance)
        }
    }
}

/// A circle on a sphere, in the sphere frame. STEP needs angular trims even
/// when the record has both the edge and the face in rational parameters.
/// Keep the 3D circle as master. Only the optional angle curve is fitted.
struct SphericalArc {
    centre: P3,
    x: P3,
    y: P3,
    radius: f64,
    sphere: f64,
    rounding: f64,
}

impl SphericalArc {
    fn point(&self, t: f64) -> (P3, P3) {
        let (s, c) = det::sin_cos(t);
        (add(self.centre, add(scale(self.x, c), scale(self.y, s))), sub(scale(self.y, c), scale(self.x, s)))
    }

    /// Longitude unwrapped about the previous endpoint, latitude and their
    /// derivatives in the STEP circle's parameter (radians).
    fn angles(&self, t: f64, previous: Option<f64>) -> (P3, P3) {
        let ([x, y, z], [dx, dy, dz]) = self.point(t);
        let rho = det::hypot(x, y);
        let u = det::atan2(y, x);
        let u = match previous {
            Some(last) => u + TAU * ((last - u) / TAU).round(),
            None if y.abs() <= self.rounding && x > 0.0 => u + if dy < 0.0 { TAU } else { 0.0 },
            None => u.rem_euclid(TAU),
        };
        let du = (x * dy - y * dx) / (rho * rho);
        let dv = (rho * dz - z * (x * dx + y * dy) / rho) / (rho * rho + z * z);
        ([u, det::atan2(z, rho), 0.0], [du, dv, 0.0])
    }

    /// Cubic Hermite error <= h^4 max|f''''| / 384 on a span of width h.
    /// Every positive-order derivative of a circle has length r, so the
    /// distance to the polar axis is at least rho(mid) - r h/2. For
    /// u = Im log(x+iy), differentiating four times gives the first
    /// polynomial in w = r / rho. For v = asin(z/R), use |z'| <= rho
    /// (the velocity is tangent to the sphere and r <= R) in the terms
    /// z''''/rho, z (4z'z''' + 3z''²)/rho³, 6(R² + 2z²) z'² z''/rho⁵
    /// and 3z(3R² + 2z²) z'⁴/rho⁷. The sphere map is R-Lipschitz.
    fn fits(&self, mid: f64, h: f64, budget: f64) -> bool {
        let ([x, y, _], _) = self.point(mid);
        let rho = det::hypot(x, y) - self.radius * h / 2.0 - self.rounding;
        if !(rho > 0.0) {
            return false;
        }
        let w = self.radius / rho;
        let q = self.sphere / rho;
        let u4 = w * (1.0 + w * (7.0 + w * (12.0 + 6.0 * w)));
        let v4 = w + 7.0 * q * w * w + 18.0 * q * q * w + 15.0 * q * q * q;
        // Keep adjacent longitudes less than half a turn apart. The
        // polar condition number also magnifies roundoff in the frame.
        h * w < PI && self.sphere * det::powi(h, 4) * (u4 + v4) / 384.0 + self.rounding * (1.0 + q) <= budget
    }

    /// Walk in increasing angle, so even a crossing of atan2's cut uses
    /// one continuous branch. A pole has no unique longitude. Leave the
    /// optional pcurve out if it cannot be bounded within the work limits.
    fn trim(&self, start: f64, stop: f64, budget: f64) -> Option<Curve2> {
        // Limit work and storage per optional curve. Running out of either
        // leaves the analytic edge alone, never a partially fitted trim.
        const MAX_DEPTH: u32 = 24;
        const MAX_SPANS: usize = 4096;
        let mut pending = vec![(start, stop, 0)];
        let mut points = Vec::new();
        let mut knots = vec![start];
        let mut last = None;
        while let Some((a, b, depth)) = pending.pop() {
            let mid = (a + b) / 2.0;
            let h = b - a;
            if !self.fits(mid, h, budget) {
                if depth >= MAX_DEPTH || !(a < mid && mid < b) {
                    return None;
                }
                pending.push((mid, b, depth + 1));
                pending.push((a, mid, depth + 1));
                continue;
            }
            if points.len() > 3 * MAX_SPANS {
                return None;
            }
            let (p, dp) = last.unwrap_or_else(|| self.angles(a, None));
            let (q, dq) = self.angles(b, Some(p[0]));
            if points.is_empty() {
                points.push(p);
            }
            points.extend([add(p, scale(dp, h / 3.0)), sub(q, scale(dq, h / 3.0)), q]);
            knots.extend([a, a, a]);
            last = Some((q, dq));
        }
        knots.extend([stop; 4]);
        if !points.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        Some(Curve2::Spline { knots, points: points.into_iter().map(|[u, v, _]| [u, v]).collect() })
    }
}

/// A circular arc of a hole can leave longitude zero and return to it.
/// A reader that supplies a new seam can then follow the other side of
/// the hole. Leave the entire loop to the reader, never just that arc.
/// Test the positive half-plane in millimetres, in the sphere's frame.
/// Ignore the seam itself and plane sections: the latter have the
/// plane's own trim to go with the sphere's, including an off-centre cap.
pub fn ambiguous_spherical_loop(b: &Brep, face: &Face, boundary: &Loop) -> bool {
    let (BSurface::Sphere { frame, .. }, Loop::Edges { edges }) = (&face.surface, boundary) else { return false };
    edges.iter().any(|u| {
        let Some(edge) = b.edges.get(u.edge as usize) else { return false };
        let [first, second] = edge.uses.as_slice() else { return false };
        if first.face == second.face || !matches!(edge.curve, BCurve::Circle { .. }) {
            return false;
        }
        let on_zero = |v: u32| {
            b.vertices.get(v as usize).is_some_and(|v| {
                let d = sub(v.point, frame.origin);
                dot(d, frame.x_axis) > 0.0 && dot(d, frame.y_axis).abs() <= edge.tolerance
            })
        };
        edge.vertices.into_iter().all(on_zero)
            && !edge
                .uses
                .iter()
                .any(|a| matches!(b.faces.get(a.face as usize).map(|f| &f.surface), Some(BSurface::Plane { .. } | BSurface::PlaneThrough { .. })))
    })
}

fn spherical_trim(b: &Brep, edge: &Edge, face: &Face, uncertainty: Option<f64>) -> R<Option<Curve>> {
    let (BSurface::Sphere { .. }, BCurve::Circle { frame: circle, .. }) = (&face.surface, &edge.curve) else {
        return Ok(None);
    };
    // STEP bounds the oriented circle by its vertices, not by the
    // record's edge.interval (which can be a rational spline parameter).
    let angle = |v: u32| {
        let d = sub(b.vertices.get(v as usize)?.point, circle.origin);
        let t = det::atan2(dot(d, circle.y_axis), dot(d, circle.x_axis));
        Some(if t.abs() <= gamma(16) { 0.0 } else { t.rem_euclid(TAU) })
    };
    let [first, last] = edge.vertices;
    let (Some(start), Some(end)) = (angle(first), angle(last)) else {
        return Ok(None);
    };
    let stop = if first == last {
        start + TAU
    } else if end < start {
        end + TAU
    } else {
        end
    };
    let trim = match uncertainty {
        Some(mm) => fit_spherical_pcurve(edge, face, [start, stop], mm / 2.0),
        None => spherical_pcurve(edge, face, [start, stop], b.tolerance),
    };
    trim.map(|c| pcurve(&c, Map::IDENTITY)).transpose()
}

/// An optional angular trim on a sphere, shared with CADIR. The interval
/// is the one written on the analytic circle, increasing in radians.
/// Omit meridian seams, polar singularities and fits outside tolerance.
/// Without a STEP representation context (including CADIR), retain the
/// stricter limit from the record, the edge and the kernel minimum.
pub fn spherical_pcurve(edge: &Edge, face: &Face, interval: [f64; 2], tolerance: f64) -> Option<Curve2> {
    if !tolerance.is_finite() {
        return None;
    }
    fit_spherical_pcurve(edge, face, interval, tolerance.min(edge.tolerance).min(crate::topology::MIN_TOLERANCE))
}

fn fit_spherical_pcurve(edge: &Edge, face: &Face, [start, stop]: [f64; 2], tolerance: f64) -> Option<Curve2> {
    if !(tolerance.is_finite() && edge.tolerance.is_finite() && start.is_finite() && start < stop && stop - start <= TAU + gamma(8) * TAU) {
        return None;
    }

    let (BSurface::Sphere { frame, radius: r }, BCurve::Circle { frame: circle, radius: cr }) = (&face.surface, &edge.curve) else {
        return None;
    };
    // Projection by dot products and the derivative bounds below need
    // unit, perpendicular axes. A record can carry a more general frame.
    for axes in [circle, frame] {
        if !((norm(axes.x_axis) - 1.0).abs() <= gamma(16)
            && (norm(axes.y_axis) - 1.0).abs() <= gamma(16)
            && dot(axes.x_axis, axes.y_axis).abs() <= gamma(16))
        {
            return None;
        }
    }
    let (r, cr) = (*r, *cr);
    // A seam needs two distinct branches. Equators and parallels can be
    // recovered as straight lines in angle space, without fitting.
    let normal = cross(circle.x_axis, circle.y_axis);
    let pole = cross(frame.x_axis, frame.y_axis);
    if matches!(edge.uses.as_slice(), [a,b] if a.face == b.face) {
        return None;
    }
    let offset = sub(circle.origin, frame.origin);
    let axial = dot(offset, normal);
    let radius = det::hypot(cr, axial);
    // Bound the entire circle's mismatch with the ideal section, not just
    // its endpoints. Reserve arithmetic slack for the two local frame
    // transforms, angle evaluation and conversion to Bezier controls.
    let gap = norm(sub(offset, scale(normal, axial))) + (radius - r).abs();
    let rounding = gamma(128) * (norm(frame.origin) + norm(circle.origin) + r + cr);
    // The greatest change in height from the circle centre is cr sin(tilt).
    // After a rigid motion, recovering the two frames from distant points
    // can tilt a parallel by more than unit-vector arithmetic alone predicts.
    if cr * norm(cross(normal, pole)) <= rounding {
        return None;
    }
    let budget = tolerance - gap;
    if !(cr > rounding && r > rounding && budget > rounding) {
        return None;
    }
    let local = |p| [dot(p, frame.x_axis), dot(p, frame.y_axis), dot(p, pole)];
    let arc = SphericalArc {
        centre: local(scale(normal, axial)),
        x: local(scale(circle.x_axis, cr)),
        y: local(scale(circle.y_axis, cr)),
        radius: cr,
        sphere: radius,
        rounding,
    };
    arc.trim(start, stop, budget)
}

/// The STEP items a record became.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// The MANIFOLD_SOLID_BREP or BREP_WITH_VOIDS of each material region, in region order.
    pub solids: Vec<u64>,
    /// The SHELL_BASED_SURFACE_MODEL of the open shells, if there are any.
    pub sheets: Option<u64>,
    /// The SHELL_BASED_SURFACE_MODEL of the standalone closed void shells, if there are any
    /// (kept separate from open shells so readers never split mixed models into solids).
    pub closed_sheets: Option<u64>,
    /// The ADVANCED_FACE of each record face, in the record's face order (0 for a face no shell
    /// lists, which a valid record has none of).
    pub faces: Vec<u64>,
    /// The EDGE_CURVE of each record edge, in the record's edge order (0 for an edge no written
    /// face uses, or a whole sphere's seam, which is not written).
    pub edges: Vec<u64>,
    /// The VERTEX_POINT of each record vertex, in the record's vertex order (0 for a vertex no
    /// written edge ends at).
    pub vertices: Vec<u64>,
}

/// A solid of a record: the outer shell of a material region and the shells of the voids inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct SolidShells {
    pub outer: u32,
    pub voids: Vec<u32>,
}

/// How a record's shells make up exchange items: a solid per material region, in region order,
/// the open shells (sheets), and the closed shells whose bounded region is void rather than
/// solid (closed surface bodies, #35269), each in shell order. Wire and vertex shells, and
/// material regions that meet across a shell, have no exchange form here and are refused.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub solids: Vec<SolidShells>,
    pub sheets: Vec<u32>,
    pub closed_sheets: Vec<u32>,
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
    let mut void_used = vec![false; b.shells.len()];
    for region in b.regions.iter().skip(1).filter(|r| !r.void) {
        let (Some(&outer), inner) = (region.shells.first(), region.shells.get(1..).unwrap_or(&[])) else { continue };
        let mut voids = Vec::new();
        for &shell in inner {
            match outer_of.get(shell as usize).copied().flatten() {
                Some(v) if b.regions.get(v).is_some_and(|r| r.void) => {
                    if let Some(used) = void_used.get_mut(shell as usize) {
                        *used = true;
                    }
                    voids.push(shell);
                }
                Some(_) => return Err(unsupported("material regions that meet across a shell")),
                // An open shell inside the material: one of the sheets.
                None => {}
            }
        }
        out.solids.push(SolidShells { outer, voids });
    }
    for (si, shell) in b.shells.iter().enumerate() {
        match shell {
            Shell::Faces { .. } => match outer_of.get(si).copied().flatten() {
                None => out.sheets.push(index(si)?),
                Some(ri) if b.regions.get(ri).is_some_and(|r| r.void) && !void_used.get(si).copied().unwrap_or(false) => {
                    out.closed_sheets.push(index(si)?);
                }
                Some(_) => {}
            },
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
/// the form). A cylinder or cone face that winds round its axis more than a turn (a thread's
/// crest) is on a form that laps over itself, which a reader cannot put its edges on (#17080: it
/// read a helix of two turns back within one, 6 mm off); it is labelled too where each of its
/// turns proves the one surface ([`wound_label`]), so STEP has the cylinder its boundary winds
/// round. A form with no proved kind, or a horn or spindle torus whose pole topology must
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
        let proof = |e: solidcore::error::SolidError| format!("a round's analytic surface: {e}");
        let label = match analytic_label(&k, &net, face.domain).map_err(proof)? {
            Some(label) => Some(label),
            // a face that winds round its axis more than a turn, on the form that laps over itself
            None if face.nurbs.is_none() => wound_label(&k, &net, face.domain).map_err(proof)?,
            None => None,
        };
        if let Some(label) = label {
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
    named_brep(g, b, name, None, use_form, &|_| String::new(), &|_| false)
}

/// Write the supplied name on each record face used by a STEP shell, and as an EDGE_CURVE each
/// record edge `keep_edge` says something in the file refers to, a whole sphere's seam too.
pub(super) fn brep_with_face_names(
    g: &mut GeomWriter<'_>,
    b: &Brep,
    name: &str,
    uncertainty: f64,
    face_name: &dyn Fn(usize) -> String,
    keep_edge: &dyn Fn(usize) -> bool,
) -> R<Written> {
    named_brep(g, b, name, Some(uncertainty), |_| false, face_name, keep_edge)
}

fn named_brep(
    g: &mut GeomWriter<'_>,
    b: &Brep,
    name: &str,
    uncertainty: Option<f64>,
    use_form: fn(&BSurface) -> bool,
    face_name: &dyn Fn(usize) -> String,
    keep_edge: &dyn Fn(usize) -> bool,
) -> R<Written> {
    let mut record = analytic_rounds(b)?;
    if record.faces.iter().any(|face| use_form(&face.surface)) {
        for face in record.to_mut().faces.iter_mut().filter(|face| use_form(&face.surface)) {
            face.surface = face.nurbs.take().ok_or_else(|| unsupported("analytic face without its parameter surface"))?;
        }
    }
    let b = record.as_ref();
    let layout = layout(b)?;
    // Edges can be written from either face first. Classify each loop once.
    let mut untrimmed = BTreeSet::new();
    for (f, face) in b.faces.iter().enumerate() {
        for (l, boundary) in face.loops.iter().enumerate() {
            if ambiguous_spherical_loop(b, face, boundary) {
                untrimmed.insert((f, l));
            }
        }
    }
    let mut w = BrepWriter {
        untrimmed,
        uncertainty,
        face_name,
        keep_edge,
        met: met_vertices(b),
        g,
        b,
        surfaces: vec![None; b.faces.len()],
        surface_ids: vec![None; b.faces.len()],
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
    let mut open_sheets = Vec::new();
    for &si in &layout.sheets {
        open_sheets.push(r(w.shell(si, false)?));
    }
    if !open_sheets.is_empty() {
        out.sheets = Some(w.g.w.add_distinct("SHELL_BASED_SURFACE_MODEL", &[item_name.clone(), list(open_sheets)]));
    }
    let mut closed_sheets = Vec::new();
    for &si in &layout.closed_sheets {
        closed_sheets.push(r(w.shell(si, true)?));
    }
    if !closed_sheets.is_empty() {
        out.closed_sheets = Some(w.g.w.add_distinct("SHELL_BASED_SURFACE_MODEL", &[item_name, list(closed_sheets)]));
    }
    out.faces = w.faces.iter().map(|f| f.map_or(0, |(id, _)| id)).collect();
    out.edges = w.edges.iter().map(|e| e.unwrap_or(0)).collect();
    out.vertices = w.vertices.iter().map(|v| v.unwrap_or(0)).collect();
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

/// How many edges end at each vertex (an edge with both its ends there counts twice) and how many
/// vertex loops are at it.
fn met_vertices(b: &Brep) -> Vec<u32> {
    let mut met = vec![0u32; b.vertices.len()];
    let looped = b.faces.iter().flat_map(|f| &f.loops).filter_map(|l| if let Loop::Vertex { vertex } = l { Some(*vertex) } else { None });
    for v in b.edges.iter().flat_map(|e| e.vertices).chain(looped) {
        if let Some(n) = met.get_mut(v as usize) {
            *n = n.saturating_add(1);
        }
    }
    met
}

struct BrepWriter<'g, 'w, 'b> {
    /// Sphere loops that must keep only their original 3D edges.
    untrimmed: BTreeSet<(usize, usize)>,
    /// This body's representation context, which can be finer than the assembly's.
    uncertainty: Option<f64>,
    face_name: &'b dyn Fn(usize) -> String,
    /// Whether something in the file refers to a record edge, which is then always written.
    keep_edge: &'b dyn Fn(usize) -> bool,
    /// What meets at each record vertex ([`met_vertices`]).
    met: Vec<u32>,
    g: &'g mut GeomWriter<'w>,
    b: &'b Brep,
    /// Each face's STEP surface and parameter map, once worked out.
    surfaces: Vec<Option<(Arc<Surface>, Map)>>,
    /// Each face's STEP surface in the file, once written.
    surface_ids: Vec<Option<u64>>,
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
            let s = (Arc::new(surface(face.parameters(), self.b.tolerance).map_err(|m| format!("face {f}: {m}"))?.0), Map::IDENTITY);
            if let Some(slot) = self.surfaces.get_mut(f as usize) {
                *slot = Some(s.clone());
            }
            return Ok(s);
        }
        let (s, map) = surface(&face.surface, self.b.tolerance).map_err(|m| format!("face {f}: {m}"))?;
        // The form's parameter map only carries the normal's sense. Angular
        // trims on the analytic surface must come from the 3D edge itself.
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

    /// Face `f`'s STEP surface in the file: written once, for the face and for the curve of every
    /// edge on it.
    fn surface_id(&mut self, f: u32) -> R<u64> {
        if let Some(Some(id)) = self.surface_ids.get(f as usize) {
            return Ok(*id);
        }
        let (surface, _) = self.surface(f)?;
        let id = self.g.surface(&surface);
        if let Some(slot) = self.surface_ids.get_mut(f as usize) {
            *slot = Some(id);
        }
        Ok(id)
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
        let curve_3d = curve(&edge.curve, self.b.tolerance)?;
        if !(1..=2).contains(&edge.uses.len()) {
            return Ok(self.g.curve(&curve_3d));
        }
        let b = self.b;
        let mut pcurves = Vec::with_capacity(edge.uses.len());
        for u in &edge.uses {
            let face = face_of(b, u.face)?;
            if face.nurbs.is_some() && !as_form(face, b.tolerance) {
                if !self.untrimmed.contains(&(u.face as usize, u.r#loop as usize))
                    && let Some(trim) = spherical_trim(b, edge, face, self.uncertainty)?
                {
                    pcurves.push((u.face, trim));
                }
                continue;
            }
            let Some(Loop::Edges { edges }) = face.loops.get(u.r#loop as usize) else {
                return Err(format!("face {}: loop {} is no edge loop", u.face, u.r#loop));
            };
            let used = edges.get(u.position as usize).ok_or_else(|| format!("face {}: no use at {}", u.face, u.position))?;
            let (_, map) = self.surface(u.face)?;
            pcurves.push((u.face, pcurve(&used.pcurve, map)?));
        }
        if pcurves.is_empty() {
            return Ok(self.g.curve(&curve_3d));
        }
        let seam = pcurves.len() == 2 && matches!(edge.uses.as_slice(), [a, b] if a.face == b.face);
        let kind = if seam { SurfaceCurveKind::Seam } else { SurfaceCurveKind::Surface };
        let curve_3d = self.g.curve(&curve_3d);
        let mut associated = Vec::new();
        for (f, in_uv) in &pcurves {
            let surface = self.surface_id(*f)?;
            associated.push(r(self.g.pcurve(surface, in_uv)));
        }
        Ok(self.g.surface_curve(kind, curve_3d, associated, PreferredRep::Curve3d))
    }

    /// The vertex at a pole of the sphere `surface` when `loops`, all the loops of a face on it,
    /// are only the seam: one edge from pole to pole along a meridian and back. Such an edge is where the
    /// sphere's angle starts, no edge of the solid: the face has the sphere on both sides of it,
    /// and some readers find no face inside a boundary that encloses nothing. ISO 10303-42 has
    /// the VERTEX_LOOP for it (5.5.14; a face may cover an entire sphere, 5.5.21, and its Euler
    /// equation holds with one vertex and one loop as it does with the seam's two and an edge).
    ///
    /// The pole is the one along the placement's axis (latitude 90°), where other systems write
    /// it. `None`, the seam then written as the edge it is, for a face with any other loop (a
    /// hole's rim beside the seam: readers find that face), and unless the edge is this loop's alone,
    /// nothing else meets its ends (a face's bounds share no vertex; an edge a split left there
    /// is a real one), it is a meridian of the STEP sphere within its tolerance, and nothing in
    /// the file refers to it ([`BrepWriter::keep_edge`]).
    fn sphere_pole(&self, surface: &Surface, loops: &[Loop]) -> Option<u32> {
        let (Surface::Sphere { position, radius }, [Loop::Edges { edges }]) = (surface, loops) else { return None };
        let [first, second] = edges.as_slice() else { return None };
        if first.edge != second.edge || first.forward == second.forward || (self.keep_edge)(first.edge as usize) {
            return None;
        }
        let edge = self.b.edges.get(first.edge as usize)?;
        let alone = |v: u32| self.met.get(v as usize) == Some(&1);
        if edge.uses.len() != 2 || !edge.vertices.iter().all(|v| alone(*v)) {
            return None;
        }
        let at = |v: u32| self.b.vertices.get(v as usize).map(|x| (x.point, x.tolerance.max(self.b.tolerance)));
        let axis = unit(position.axis, "sphere").ok()?;
        let near_pole = |v: u32, side: f64| at(v).is_some_and(|(p, tol)| norm(sub(sub(p, position.origin), scale(axis, side * radius))) <= tol);
        let [a, b] = edge.vertices;
        let pole = if near_pole(a, 1.0) && near_pole(b, -1.0) {
            a
        } else if near_pole(b, 1.0) && near_pole(a, -1.0) {
            b
        } else {
            return None;
        };
        // A meridian: every point of it in one half plane from the axis.
        let curve = CurveEval::new(&edge.curve).ok()?;
        let [t0, t1] = solidcore_ops::label::edge_curve_interval(edge)?;
        let from_axis = |k: usize| {
            let p = curve.point(t0 + (t1 - t0) * k as f64 / MERIDIAN_SAMPLES as f64)?;
            let d = sub([p.x, p.y, p.z], position.origin);
            Some(sub(d, scale(axis, dot(d, axis))))
        };
        let out = unit(from_axis(MERIDIAN_SAMPLES / 2)?, "meridian").ok()?;
        let tol = edge.tolerance.max(self.b.tolerance);
        let along = |k| from_axis(k).is_some_and(|d| dot(d, out) >= -tol && norm(sub(d, scale(out, dot(d, out)))) <= tol);
        (0..=MERIDIAN_SAMPLES).all(along).then_some(pole)
    }

    fn vertex_loop(&mut self, vertex: u32) -> R<u64> {
        let v = self.vertex(vertex)?;
        Ok(self.g.w.add_distinct("VERTEX_LOOP", &[s(), r(v)]))
    }

    /// The face as a shell uses it, `side` true where its normal there is its surface's natural
    /// normal: its ADVANCED_FACE, or an ORIENTED_FACE of the other side of it.
    fn face(&mut self, f: u32, side: bool) -> R<u64> {
        if let Some(Some((id, written))) = self.faces.get(f as usize).copied() {
            return Ok(if written == side { id } else { self.g.w.add_distinct("ORIENTED_FACE", &[s(), Param::Derived, r(id), boolean(false)]) });
        }
        let face = face_of(self.b, f)?;
        let (step_surface, map) = self.surface(f)?;
        let geometry = self.surface_id(f)?;
        let outer = outer_loop(self.b, face);
        let mut bounds = Vec::with_capacity(face.loops.len());
        for (li, l) in face.loops.iter().enumerate() {
            if let Some(pole) = self.sphere_pole(&step_surface, &face.loops) {
                // No outer bound: that one shall separate the face's inside from its outside (ISO
                // 10303-42, 5.5.18), which a point does not.
                let lp = self.vertex_loop(pole)?;
                bounds.push(r(self.g.w.add_distinct("FACE_BOUND", &[s(), r(lp), boolean(true)])));
                continue;
            }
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
                Loop::Vertex { vertex } => self.vertex_loop(*vertex)?,
            };
            let kind = if outer == Some(li) { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            bounds.push(r(self.g.w.add_distinct(kind, &[s(), r(lp), boolean(true)])));
        }
        let same_sense = side == map.keeps_normal();
        let name = Param::Str((self.face_name)(f as usize));
        let id = self.g.w.add_distinct("ADVANCED_FACE", &[name, list(bounds), r(geometry), boolean(same_sense)]);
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
